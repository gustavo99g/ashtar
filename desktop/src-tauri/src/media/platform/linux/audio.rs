//! O som da transmissão, pelo PipeWire.
//!
//! O app cria uma entrada de áudio dele (o `pipewiresrc` do GStreamer, sem ligar em nada) e liga
//! nela, uma a uma, as saídas dos programas que devem ir para a transmissão ([`wanted`]): só as do
//! programa escolhido, ou as de todos menos as do próprio Ashtar (senão quem assiste ouviria a
//! própria voz de volta). Um programa que começa a tocar no meio entra sozinho, e o que cada um
//! ouve no computador não muda. Quem mistura é o PipeWire.
//!
//! O que está tocando vem do `pw-dump`, e as ligações são do `pw-link`, os dois do próprio pacote
//! do PipeWire. A biblioteca dele não serve aqui: o libwebrtc traz funções com os mesmos nomes
//! (`pw_init` e outras), e as chamadas do app cairiam nelas, que não fazem nada.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use serde::Deserialize;

use super::gst_util;
use crate::error::AppError;
use crate::media::audio::{AudioApp, AudioTarget};
use crate::media::capture::{spawn_capture, EndReason};
use crate::media::{
    AudioSink, CaptureHandle, OnEnd, SinkStatus, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE,
};

/// De quanto em quanto tempo a captura confere se é para parar, sem som chegando.
const STOP_CHECK: gst::ClockTime = gst::ClockTime::from_mseconds(50);
/// Quanto esperar o primeiro som ao acordar a entrada.
const WAKE_WAIT: Duration = Duration::from_secs(1);
/// Pedaços de som que esperam o destino antes de o mais antigo cair (uns 0,5 s).
const QUEUE: u32 = 24;

/// Um objeto do `pw-dump`. Sem `info`, ele saiu.
#[derive(Debug, Deserialize)]
struct Object {
    id: u32,
    #[serde(rename = "type", default)]
    kind: String,
    info: Option<Info>,
}

#[derive(Debug, Deserialize)]
struct Info {
    #[serde(default)]
    props: HashMap<String, serde_json::Value>,
}

impl Info {
    fn text(&self, key: &str) -> Option<&str> {
        self.props
            .get(key)?
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// Um número, que o `pw-dump` escreve ora como número, ora como texto.
    fn number(&self, key: &str) -> Option<u32> {
        let value = self.props.get(key)?;
        value
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .or_else(|| value.as_str()?.trim().parse().ok())
    }
}

/// Um programa tocando som. Quem fala pela compatibilidade com o PulseAudio diz o processo e o nome
/// na própria saída; quem fala direto com o PipeWire (o SDL dos jogos, o mpv, o ALSA) só no
/// cliente dono dela.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Player {
    pid: Option<u32>,
    name: Option<String>,
    client: Option<u32>,
    /// O nome da saída, para quem não diz outro.
    node: Option<String>,
}

/// Um programa ligado ao PipeWire.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Client {
    pid: Option<u32>,
    name: Option<String>,
}

const NAME_KEYS: [&str; 2] = ["application.name", "application.process.binary"];

fn name_in(info: &Info, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| info.text(key))
        .map(str::to_owned)
}

impl Client {
    fn new(info: &Info) -> Self {
        // O `sec.pid` quem diz é o sistema, e vale até de dentro de um Flatpak. Pela
        // compatibilidade com o PulseAudio ele é o do servidor, não o do programa.
        let pulse = info.text("client.api") == Some("pipewire-pulse");
        let seen = if pulse {
            None
        } else {
            info.number("pipewire.sec.pid")
        };
        Self {
            pid: seen.or_else(|| info.number("application.process.id")),
            name: name_in(info, &NAME_KEYS),
        }
    }
}

impl Player {
    fn new(info: &Info) -> Self {
        Self {
            pid: info.number("application.process.id"),
            name: name_in(info, &NAME_KEYS),
            client: info.number("client.id"),
            node: name_in(info, &["node.description", "node.name"]),
        }
    }
}

/// O processo pai de `pid`, pelo `/proc`.
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // O nome do programa vem entre parênteses e pode ter espaços: conta a partir do último.
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// Se `pid` é `ancestor` ou descende dele.
fn descends_from(pid: u32, ancestor: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let mut current = pid;
    // O limite só protege de um laço num `/proc` mudando no meio da leitura.
    for _ in 0..64 {
        if current == ancestor {
            return true;
        }
        match parent(current) {
            Some(next) if next > 1 => current = next,
            _ => return false,
        }
    }
    false
}

/// Se o som de `pid` entra na transmissão. Um programa que não diz o processo só entra no som do
/// computador inteiro.
fn wanted(target: AudioTarget, pid: Option<u32>, parent: impl Fn(u32) -> Option<u32>) -> bool {
    match (target, pid) {
        (AudioTarget::Process(process), Some(pid)) => descends_from(pid, process, parent),
        (AudioTarget::Process(_), None) => false,
        (AudioTarget::SystemExcept(own), Some(pid)) => !descends_from(pid, own, parent),
        (AudioTarget::SystemExcept(_), None) => true,
    }
}

/// Em quais lados da nossa entrada um canal de saída toca.
fn sides(channel: &str) -> &'static [&'static str] {
    match channel {
        "FL" | "SL" | "RL" | "AUX0" => &["FL"],
        "FR" | "SR" | "RR" | "AUX1" => &["FR"],
        _ => &["FL", "FR"],
    }
}

/// Uma saída de som de um programa.
#[derive(Debug)]
struct Output {
    node: u32,
    channel: String,
}

/// O que existe no PipeWire agora, montado pelo `pw-dump`.
#[derive(Debug, Default)]
struct Graph {
    players: HashMap<u32, Player>,
    clients: HashMap<u32, Client>,
    outputs: HashMap<u32, Output>,
    /// O nome da nossa entrada, o nó dela e as portas, pelo canal.
    own_name: String,
    own_node: Option<u32>,
    inputs: HashMap<String, u32>,
    /// As placas de som: a saída delas serve para acordar a nossa entrada ([`wake`]).
    sinks: HashSet<u32>,
    /// As portas de saída já ligadas.
    linked: HashSet<u32>,
}

impl Graph {
    fn update(&mut self, objects: Vec<Object>) {
        for object in objects {
            let Some(info) = object.info else {
                self.players.remove(&object.id);
                self.clients.remove(&object.id);
                self.outputs.remove(&object.id);
                self.sinks.remove(&object.id);
                self.linked.remove(&object.id);
                continue;
            };
            if object.kind.ends_with(":Node") {
                if info.text("node.name") == Some(self.own_name.as_str()) {
                    self.own_node = Some(object.id);
                    continue;
                }
                match info.text("media.class") {
                    Some("Stream/Output/Audio") => {
                        self.players.insert(object.id, Player::new(&info));
                    }
                    Some("Audio/Sink") => {
                        self.sinks.insert(object.id);
                    }
                    _ => {}
                }
            } else if object.kind.ends_with(":Client") {
                self.clients.insert(object.id, Client::new(&info));
            } else if object.kind.ends_with(":Port") {
                self.add_port(object.id, &info);
            }
        }
    }

    fn client_of(&self, player: &Player) -> Option<&Client> {
        self.clients.get(&player.client?)
    }

    fn pid_of(&self, player: &Player) -> Option<u32> {
        player.pid.or_else(|| self.client_of(player)?.pid)
    }

    fn name_of<'a>(&'a self, player: &'a Player) -> &'a str {
        player
            .name
            .as_deref()
            .or_else(|| self.client_of(player)?.name.as_deref())
            .or(player.node.as_deref())
            .unwrap_or("Programa")
    }

    fn add_port(&mut self, id: u32, info: &Info) {
        let Some(node) = info.number("node.id") else {
            return;
        };
        let channel = info.text("audio.channel").unwrap_or("MONO").to_owned();
        match info.text("port.direction") {
            Some("out") => {
                self.outputs.insert(id, Output { node, channel });
            }
            Some("in") if self.own_node == Some(node) => {
                self.inputs.insert(channel, id);
            }
            _ => {}
        }
    }

    /// Uma ligação de uma placa de som com a nossa entrada, para [`wake`].
    fn wake_link(&self) -> Option<(u32, u32)> {
        let input = *self.inputs.get("FL")?;
        let (&port, _) = self
            .outputs
            .iter()
            .find(|(_, output)| self.sinks.contains(&output.node))?;
        Some((port, input))
    }

    /// As ligações que faltam, como (porta de saída, porta nossa). Cada saída sai uma vez.
    fn take_missing(
        &mut self,
        target: AudioTarget,
        parent: impl Fn(u32) -> Option<u32> + Copy,
    ) -> Vec<(u32, u32)> {
        if self.inputs.len() < AUDIO_CHANNELS {
            return Vec::new();
        }
        let mut missing = Vec::new();
        for (&port, output) in &self.outputs {
            let ours = self
                .players
                .get(&output.node)
                .is_some_and(|player| wanted(target, self.pid_of(player), parent));
            if ours && self.linked.insert(port) {
                missing.extend(
                    sides(&output.channel)
                        .iter()
                        .filter_map(|side| Some((port, *self.inputs.get(*side)?))),
                );
            }
        }
        missing
    }
}

fn tool_missing(tool: &str, error: &std::io::Error) -> AppError {
    AppError::AudioCapture(format!(
        "o {tool} não abriu ({error}); ele vem no pacote pipewire"
    ))
}

/// Os programas tocando som agora, sem o próprio Ashtar, em ordem alfabética.
///
/// # Bloqueia
///
/// Até o PipeWire responder. Só chamar dentro de `spawn_blocking`.
pub fn list_audio_apps() -> Result<Vec<AudioApp>, AppError> {
    let output = Command::new("pw-dump")
        .stderr(Stdio::null())
        .output()
        .map_err(|error| tool_missing("pw-dump", &error))?;
    let mut graph = Graph::default();
    // Algo que mudou durante a leitura vem numa lista a mais, depois da primeira.
    for objects in serde_json::Deserializer::from_slice(&output.stdout).into_iter::<Vec<Object>>() {
        graph.update(objects.map_err(|error| {
            AppError::AudioCapture(format!("o pw-dump não respondeu: {error}"))
        })?);
    }
    Ok(apps_of(&graph, std::process::id(), parent_of))
}

fn apps_of(
    graph: &Graph,
    own_pid: u32,
    parent: impl Fn(u32) -> Option<u32> + Copy,
) -> Vec<AudioApp> {
    let own = AudioTarget::SystemExcept(own_pid);
    // Um programa com vários sons ao mesmo tempo (o navegador) aparece uma vez.
    let by_pid: BTreeMap<u32, &str> = graph
        .players
        .values()
        .filter_map(|player| Some((graph.pid_of(player)?, graph.name_of(player))))
        .filter(|(pid, _)| wanted(own, Some(*pid), parent))
        .collect();
    let mut apps: Vec<AudioApp> = by_pid
        .into_iter()
        .map(|(process_id, name)| AudioApp {
            process_id,
            name: name.to_owned(),
        })
        .collect();
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Quem liga os programas na nossa entrada, enquanto viver: o `pw-dump` avisando de cada mudança e
/// a thread que o lê.
struct Linker {
    monitor: Child,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Linker {
    fn start(own_name: String, target: AudioTarget, awake: Awake) -> Result<Self, AppError> {
        let mut monitor = Command::new("pw-dump")
            .arg("--monitor")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| tool_missing("pw-dump", &error))?;
        let Some(out) = monitor.stdout.take() else {
            return Err(AppError::Internal("o pw-dump abriu sem saída".into()));
        };
        let thread = std::thread::Builder::new()
            .name("ashtar-audio-links".into())
            .spawn(move || follow(out, own_name, target, &awake))
            .map_err(|error| AppError::Internal(error.to_string()))?;
        Ok(Self {
            monitor,
            thread: Some(thread),
        })
    }
}

impl Drop for Linker {
    fn drop(&mut self) {
        // Sem o `pw-dump`, a leitura acaba e a thread sai.
        let _ = self.monitor.kill();
        let _ = self.monitor.wait();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// As duas pontas do começo da captura: o som chegou na entrada, e a entrada está pronta.
struct Awake {
    arrived: mpsc::Receiver<()>,
    done: mpsc::Sender<()>,
}

/// Acorda a nossa entrada, ligando nela por um instante a saída de uma placa de som. Uma entrada
/// que nunca foi ligada em nada não combina o formato, e o `pipewiresrc` fica preso nessa espera
/// até na hora de parar. O que chega nesse instante é jogado fora ([`Input::wait_awake`]).
fn wake((output, input): (u32, u32), awake: &Awake) {
    pw_link(&[&output.to_string(), &input.to_string()]);
    let _ = awake.arrived.recv_timeout(WAKE_WAIT);
    pw_link(&["-d", &output.to_string(), &input.to_string()]);
    let _ = awake.done.send(());
}

/// Lê as mudanças do PipeWire (uma lista por vez) e faz as ligações que faltam.
fn follow(changes: impl Read, own_name: String, target: AudioTarget, awake: &Awake) {
    let mut asleep = true;
    let mut graph = Graph {
        own_name,
        ..Graph::default()
    };
    let changes = std::io::BufReader::new(changes);
    for objects in serde_json::Deserializer::from_reader(changes).into_iter::<Vec<Object>>() {
        let Ok(objects) = objects else {
            return;
        };
        graph.update(objects);
        if asleep {
            let Some(link) = graph.wake_link() else {
                continue;
            };
            wake(link, awake);
            asleep = false;
        }
        for (output, input) in graph.take_missing(target, parent_of) {
            pw_link(&[&output.to_string(), &input.to_string()]);
        }
    }
}

fn pw_link(args: &[&str]) {
    let done = Command::new("pw-link")
        .args(args)
        .stdin(Stdio::null())
        .output();
    match done {
        Ok(done) if done.status.success() => {}
        // O programa pode ter saído na hora: a transmissão segue com os outros.
        Ok(done) => tracing::warn!(
            target: "media",
            motivo = %String::from_utf8_lossy(&done.stderr).trim(),
            "o som de um programa não entrou"
        ),
        Err(error) => tracing::warn!(target: "media", %error, "o pw-link não abriu"),
    }
}

/// Ver [`crate::media::audio::spawn_audio_capture`].
///
/// # Bloqueia
///
/// Até a entrada existir no PipeWire. Só chamar dentro de `spawn_blocking`.
pub fn spawn_audio_capture(
    target: AudioTarget,
    mut sink: impl AudioSink,
    on_end: OnEnd,
) -> Result<CaptureHandle, AppError> {
    gst_util::init()?;
    spawn_capture("ashtar-audio", on_end, move |mut ctx| {
        let input = match Input::open(target) {
            Ok(input) => input,
            Err(error) => {
                ctx.ready.fail(error);
                return EndReason::Stopped;
            }
        };
        ctx.ready.ok();
        tracing::info!(target: "media", ?target, "a captura de som começou");
        while !ctx.stop.load(Ordering::Acquire) {
            if let Some(samples) = input.next() {
                if let SinkStatus::Stop = sink.push(&samples) {
                    break;
                }
            } else if let Some(error) = gst_util::bus_error(&input.pipeline) {
                return EndReason::Error(format!("a captura de som parou: {error}"));
            }
        }
        EndReason::Stopped
    })
}

/// A nossa entrada de áudio no PipeWire, com quem a liga nos programas.
struct Input {
    pipeline: gst::Pipeline,
    sink: gstreamer_app::AppSink,
    _linker: Linker,
}

impl Input {
    fn open(target: AudioTarget) -> Result<Self, AppError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "ashtar-transmissao-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let src = gst_util::make("pipewiresrc")?;
        // Sem isto, o gerenciador de sessão ligaria o microfone aqui.
        src.set_property("autoconnect", false);
        src.set_property("client-name", "Ashtar (transmissão)");
        src.set_property(
            "stream-properties",
            gst::Structure::builder("props")
                .field("node.name", &name)
                .field("node.description", "Som da transmissão do Ashtar")
                .field("media.class", "Stream/Input/Audio")
                // Sem ninguém tocando, a entrada continua pronta.
                .field("node.always-process", "true")
                .field("node.want-driver", "true")
                .build(),
        );
        let format = gst_util::caps_filter(
            &gst::Caps::builder("audio/x-raw")
                .field("format", "F32LE")
                .field("layout", "interleaved")
                .field("rate", AUDIO_SAMPLE_RATE as i32)
                .field("channels", AUDIO_CHANNELS as i32)
                .build(),
        )?;
        let sink = gst_util::app_sink(QUEUE, true);
        let pipeline = gst_util::line(&[&src, &format, sink.upcast_ref()])?;
        let (arrived_tx, arrived) = mpsc::channel();
        let (done, done_rx) = mpsc::channel();
        let started = gst_util::set_state(&pipeline, gst::State::Playing)
            .and_then(|()| Linker::start(name, target, Awake { arrived, done }));
        match started {
            Ok(linker) => {
                let input = Self {
                    pipeline,
                    sink,
                    _linker: linker,
                };
                input.wait_awake(&arrived_tx, &done_rx);
                Ok(input)
            }
            Err(error) => {
                let _ = pipeline.set_state(gst::State::Null);
                Err(error)
            }
        }
    }

    /// Espera a entrada acordar ([`wake`]), jogando fora o som que veio só para isso: ele pode ter
    /// as vozes da chamada.
    fn wait_awake(&self, arrived: &mpsc::Sender<()>, done: &mpsc::Receiver<()>) {
        let deadline = Instant::now() + 2 * WAKE_WAIT;
        while done.try_recv().is_err() {
            if Instant::now() > deadline {
                // Sem placa de som nenhuma: a captura segue, e quem tocar depois ainda entra.
                tracing::warn!(target: "media", "a entrada de som não acordou");
                return;
            }
            if self.next().is_some() {
                let _ = arrived.send(());
            }
        }
        while self.sink.try_pull_sample(gst::ClockTime::ZERO).is_some() {}
    }

    /// O próximo pedaço de som, ou `None` se nada chegou em [`STOP_CHECK`].
    fn next(&self) -> Option<Vec<f32>> {
        let sample = self.sink.try_pull_sample(STOP_CHECK)?;
        let data = sample.buffer()?.map_readable().ok()?;
        let (values, _) = data.as_chunks::<4>();
        Some(
            values
                .iter()
                .map(|&value| f32::from_le_bytes(value))
                .collect(),
        )
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"[
        {"id": 30, "type": "PipeWire:Interface:Node", "info": {"props": {
            "node.name": "Firefox", "media.class": "Stream/Output/Audio",
            "application.name": "Firefox", "application.process.id": 10}}},
        {"id": 31, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 30, "port.direction": "out", "audio.channel": "FL"}}},
        {"id": 32, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 30, "port.direction": "out", "audio.channel": "FR"}}},
        {"id": 40, "type": "PipeWire:Interface:Node", "info": {"props": {
            "node.name": "mono", "media.class": "Stream/Output/Audio",
            "application.process.id": "20"}}},
        {"id": 41, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 40, "port.direction": "out", "audio.channel": "MONO"}}},
        {"id": 50, "type": "PipeWire:Interface:Node", "info": {"props": {
            "node.name": "nossa", "media.class": "Stream/Input/Audio"}}},
        {"id": 51, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 50, "port.direction": "in", "audio.channel": "FL"}}},
        {"id": 52, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 50, "port.direction": "in", "audio.channel": "FR"}}},
        {"id": 53, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 50, "port.direction": "out", "audio.channel": "FL"}}},
        {"id": 70, "type": "PipeWire:Interface:Node", "info": {"props": {
            "node.name": "placa", "media.class": "Audio/Sink"}}},
        {"id": 71, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 70, "port.direction": "out", "audio.channel": "FL"}}},
        {"id": 60, "type": "PipeWire:Interface:Metadata", "metadata": []}
    ]"#;

    fn graph() -> Graph {
        let mut graph = Graph {
            own_name: "nossa".into(),
            ..Graph::default()
        };
        graph.update(serde_json::from_str(DUMP).unwrap());
        graph
    }

    #[test]
    fn liga_cada_programa_uma_vez_e_o_mono_nos_dois_lados() {
        let mut graph = graph();
        assert_eq!(graph.wake_link(), Some((71, 51)));
        let mut links = graph.take_missing(AudioTarget::SystemExcept(99), parent);
        links.sort_unstable();
        assert_eq!(links, [(31, 51), (32, 52), (41, 51), (41, 52)]);
        assert!(graph
            .take_missing(AudioTarget::SystemExcept(99), parent)
            .is_empty());
        // Saiu e voltou com o mesmo número: é outra saída, e liga de novo.
        graph.update(serde_json::from_str(r#"[{"id": 41, "info": null}]"#).unwrap());
        graph.update(serde_json::from_str(DUMP).unwrap());
        assert_eq!(
            graph
                .take_missing(AudioTarget::SystemExcept(99), parent)
                .len(),
            2
        );
    }

    #[test]
    fn so_de_um_programa_liga_so_ele() {
        let mut links = graph().take_missing(AudioTarget::Process(20), parent);
        links.sort_unstable();
        assert_eq!(links, [(41, 51), (41, 52)]);
    }

    #[test]
    fn quem_fala_direto_com_o_pipewire_tem_o_processo_no_cliente() {
        let mut graph = graph();
        graph.update(
            serde_json::from_str(
                r#"[
        {"id": 80, "type": "PipeWire:Interface:Client", "info": {"props": {
            "application.name": "Jogo", "application.process.id": 2, "pipewire.sec.pid": 30}}},
        {"id": 81, "type": "PipeWire:Interface:Node", "info": {"props": {
            "node.name": "saida", "media.class": "Stream/Output/Audio", "client.id": 80}}},
        {"id": 82, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": 81, "port.direction": "out", "audio.channel": "FL"}}},
        {"id": 90, "type": "PipeWire:Interface:Client", "info": {"props": {
            "client.api": "pipewire-pulse", "application.name": "Spotify",
            "application.process.id": "40", "pipewire.sec.pid": 7}}},
        {"id": 91, "type": "PipeWire:Interface:Node", "info": {"props": {
            "node.name": "saida", "media.class": "Stream/Output/Audio", "client.id": 90}}}
    ]"#,
            )
            .unwrap(),
        );
        let apps: Vec<_> = apps_of(&graph, 99, parent)
            .into_iter()
            .map(|app| (app.process_id, app.name))
            .collect();
        assert!(apps.contains(&(30, "Jogo".into())), "{apps:?}");
        assert!(apps.contains(&(40, "Spotify".into())), "{apps:?}");
        assert_eq!(
            graph.take_missing(AudioTarget::Process(30), parent),
            [(82, 51)]
        );
    }

    #[test]
    fn a_lista_tem_o_nome_e_deixa_o_ashtar_de_fora() {
        let apps = apps_of(&graph(), 20, parent);
        assert_eq!(
            apps,
            [AudioApp {
                process_id: 10,
                name: "Firefox".into()
            }]
        );
    }

    /// 10 → 5 → 1, e 20 → 1.
    fn parent(pid: u32) -> Option<u32> {
        match pid {
            10 => Some(5),
            5 | 20 => Some(1),
            _ => None,
        }
    }

    #[test]
    fn o_sistema_leva_todos_menos_o_ashtar_e_os_filhos_dele() {
        let target = AudioTarget::SystemExcept(5);
        assert!(!wanted(target, Some(5), parent));
        assert!(!wanted(target, Some(10), parent));
        assert!(wanted(target, Some(20), parent));
        assert!(wanted(target, None, parent));
    }

    #[test]
    fn um_programa_leva_so_ele_e_os_filhos() {
        let target = AudioTarget::Process(5);
        assert!(wanted(target, Some(5), parent));
        assert!(wanted(target, Some(10), parent));
        assert!(!wanted(target, Some(20), parent));
        assert!(!wanted(target, None, parent));
    }

    #[test]
    fn canais_de_som_ambiente_dobram_no_estereo() {
        assert_eq!(sides("FL"), ["FL"]);
        assert_eq!(sides("RR"), ["FR"]);
        assert_eq!(sides("FC"), ["FL", "FR"]);
        assert_eq!(sides("MONO"), ["FL", "FR"]);
    }

    /// Precisa do PipeWire rodando e de um programa tocando: `cargo test -- --ignored pipewire`.
    #[test]
    #[ignore = "precisa do PipeWire e de um programa tocando"]
    fn pipewire_lista_e_captura_quem_esta_tocando() {
        struct Peak(mpsc::Sender<f32>);
        impl AudioSink for Peak {
            fn push(&mut self, samples: &[f32]) -> SinkStatus {
                let peak = samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
                match self.0.send(peak) {
                    Ok(()) => SinkStatus::Continue,
                    Err(_) => SinkStatus::Stop,
                }
            }
        }
        let apps = list_audio_apps().unwrap();
        assert!(!apps.is_empty(), "nenhum programa tocando");
        for target in [
            AudioTarget::Process(apps[0].process_id),
            AudioTarget::SystemExcept(std::process::id()),
        ] {
            let (tx, rx) = mpsc::channel();
            let handle = spawn_audio_capture(target, Peak(tx), Box::new(|_| {})).unwrap();
            let heard = (0..40)
                .filter_map(|_| rx.recv_timeout(Duration::from_millis(500)).ok())
                .any(|peak| peak > 0.01);
            handle.stop_and_join();
            println!("{target:?}: ouviu {heard}");
            assert!(heard, "{target:?} não ouviu nada");
        }
        // Só o processo dos testes, que não toca nada: silêncio.
        let (tx, rx) = mpsc::channel();
        let target = AudioTarget::Process(std::process::id());
        let handle = spawn_audio_capture(target, Peak(tx), Box::new(|_| {})).unwrap();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(1) {
            if let Ok(peak) = rx.recv_timeout(Duration::from_millis(100)) {
                assert_eq!(peak, 0.0);
            }
        }
        handle.stop_and_join();
    }

    #[test]
    fn o_pai_deste_processo_existe() {
        assert!(descends_from(
            std::process::id(),
            parent_of(std::process::id()).unwrap(),
            parent_of
        ));
    }
}
