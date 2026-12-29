//! A janela do app no Linux: a interface roda no Electron, e este processo continua sendo o app.
//!
//! O WebKitGTK das distribuições vem sem WebRTC, então a voz e o assistir não funcionam na janela
//! do Tauri. No Linux o app abre o Electron do sistema (o pacote `electron`) com a mesma interface
//! e fala com ele por um socket. No Windows este módulo não existe.
//!
//! **O socket** é um par sem nome: uma ponta fica aqui e a outra é a entrada padrão do Electron.
//! Nenhum outro programa consegue se conectar, e por isso não há senha nem porta.
//!
//! **Os comandos** chegam como o `invoke` do Tauri e passam pelo mesmo caminho de sempre
//! (`WebviewWindow::on_message`), com as permissões da janela `main`. Ela existe escondida, numa
//! página vazia (`public/shell-host.html`), só para o Tauri ter a quem atribuir os comandos.
//!
//! **Os eventos** que a interface escuta são repassados um a um (`listen_any`), e as mensagens dos
//! `Channel` são desviadas para o socket antes de irem à janela escondida ([`forward_channel`]).
//!
//! O lado do Electron está em `desktop/shell/`.

mod frame;

use std::collections::HashSet;
use std::io::BufReader;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tauri::http::{HeaderMap, HeaderName, HeaderValue};
use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponse, InvokeResponseBody};
use tauri::webview::InvokeRequest;
use tauri::{App, AppHandle, Context, Listener, Manager, Webview, WebviewUrl};

/// A página vazia da janela escondida.
const HOST_PAGE: &str = "shell-host.html";
/// Troca o programa do Electron (o padrão é o `electron` do PATH).
const ELECTRON_ENV: &str = "ASHTAR_ELECTRON";
/// Argumentos a mais para o Electron, separados por espaço (testes e diagnóstico).
const ELECTRON_ARGS_ENV: &str = "ASHTAR_ELECTRON_ARGS";

/// O Electron é a janela desta execução. Decidido uma vez, antes de o Tauri montar as janelas.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// O que o Electron manda.
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
enum FromShell {
    Invoke {
        id: u32,
        cmd: String,
        /// Sem ele, os argumentos são o corpo do quadro (bytes crus).
        payload: Option<serde_json::Value>,
        #[serde(default)]
        headers: Vec<(String, String)>,
    },
    /// A interface passou a escutar este evento.
    Listen { event: String },
}

/// O que o Electron recebe. Sem `value`, o valor é o corpo do quadro (bytes crus).
#[derive(Debug, Serialize)]
#[serde(tag = "t", rename_all = "camelCase")]
enum ToShell {
    Response {
        id: u32,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Box<RawValue>>,
    },
    Channel {
        id: u32,
        index: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Box<RawValue>>,
    },
    Event {
        event: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Box<RawValue>>,
    },
    /// Mostra a janela na frente das outras.
    Front,
}

type Frame = (ToShell, Vec<u8>);

/// A conexão com o Electron, no estado do Tauri.
struct Shell {
    out: Mutex<Sender<Frame>>,
    listening: Mutex<HashSet<String>>,
}

impl Shell {
    fn send(&self, message: ToShell, body: Vec<u8>) {
        let out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        // Só falha com o Electron fechado, e aí o app já está encerrando.
        let _ = out.send((message, body));
    }
}

/// Se a interface desta execução está no Electron.
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// Escolhe o Electron, se ele estiver instalado, e esvazia a janela do Tauri. Chamar antes do
/// `build()`: é ele que cria as janelas. Sem o Electron, o app abre como antes, sem a voz.
pub fn prepare(context: &mut Context) {
    if electron().is_none() {
        tracing::warn!("Electron não encontrado: a janela abre no WebKitGTK, sem voz");
        return;
    }
    ACTIVE.store(true, Ordering::Release);
    for window in &mut context.config_mut().app.windows {
        window.url = WebviewUrl::App(HOST_PAGE.into());
        window.visible = false;
    }
}

/// Abre o Electron e liga o socket. `hidden` é o app que subiu com o sistema: fica na bandeja.
pub fn start(app: &App, hidden: bool) -> Result<(), Box<dyn std::error::Error>> {
    if !is_active() {
        return Ok(());
    }
    let (ours, theirs) = UnixStream::pair()?;
    let child = spawn(app, theirs, hidden)?;
    tracing::info!(pid = child.id(), "janela aberta no Electron");

    let (sender, receiver) = mpsc::channel::<Frame>();
    app.manage(Shell {
        out: Mutex::new(sender),
        listening: Mutex::default(),
    });

    let mut writer = ours.try_clone()?;
    std::thread::Builder::new()
        .name("shell-out".into())
        .spawn(move || {
            for (message, body) in receiver {
                if let Err(error) = frame::write(&mut writer, &message, &body) {
                    tracing::warn!(%error, "não foi possível falar com o Electron");
                    break;
                }
            }
        })?;

    let handle = app.handle().clone();
    std::thread::Builder::new()
        .name("shell-in".into())
        .spawn(move || read_loop(&handle, ours, child))?;
    Ok(())
}

/// Mostra a janela. Devolve se ela é a do Electron; se não for, quem chama usa a do Tauri.
pub fn bring_to_front(app: &AppHandle) -> bool {
    let Some(shell) = app.try_state::<Shell>() else {
        return false;
    };
    shell.send(ToShell::Front, Vec::new());
    true
}

/// O desvio dos `Channel` (`Builder::channel_interceptor`): `true` se a mensagem foi pelo socket.
/// Só os da janela principal; as outras janelas do app continuam no WebKitGTK.
pub fn forward_channel(
    webview: &Webview,
    callback: CallbackFn,
    index: usize,
    body: &InvokeResponseBody,
) -> bool {
    if webview.label() != "main" {
        return false;
    }
    let Some(shell) = webview.try_state::<Shell>() else {
        return false;
    };
    let (value, bytes) = split(body.clone());
    shell.send(
        ToShell::Channel {
            id: callback.0,
            index,
            value,
        },
        bytes,
    );
    true
}

/// O programa do Electron: o da variável de ambiente ou o primeiro `electron` do PATH.
fn electron() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(ELECTRON_ENV) {
        return Some(PathBuf::from(path));
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join("electron"))
        .find(|path| path.is_file())
}

fn spawn(app: &App, socket: UnixStream, hidden: bool) -> Result<Child, Box<dyn std::error::Error>> {
    let program = electron().ok_or("Electron não encontrado")?;
    let config = app.config();
    let mut command = Command::new(program);
    if let Ok(args) = std::env::var(ELECTRON_ARGS_ENV) {
        command.args(args.split_whitespace());
    }

    // Sem aceleração de hardware (Configurações › Aplicativo), como no WebView2.
    if crate::gpu::flag_path(&app.path().app_config_dir()?).exists() {
        command.arg("--disable-gpu");
    }

    // Em desenvolvimento, o código do Electron vem do repositório e a interface, do Vite.
    if cfg!(debug_assertions) {
        command.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../shell"));
        if let Some(url) = &config.build.dev_url {
            command.env("ASHTAR_SHELL_URL", url.as_str());
        }
    } else {
        let resources = app.path().resource_dir()?;
        command.arg(resources.join("shell"));
        command.env("ASHTAR_SHELL_DIST", resources.join("dist"));
    }
    command
        .env(
            "ASHTAR_SHELL_DATA",
            app.path().app_data_dir()?.join("shell"),
        )
        .env("ASHTAR_SHELL_ID", &config.identifier)
        .env("ASHTAR_SHELL_HIDDEN", if hidden { "1" } else { "" })
        .stdin(Stdio::from(OwnedFd::from(socket)));
    Ok(command.spawn()?)
}

/// Lê os pedidos até o Electron fechar. Sem a janela não há app: ele encerra junto.
fn read_loop(app: &AppHandle, socket: UnixStream, mut child: Child) {
    let mut input = BufReader::new(socket);
    loop {
        match frame::read::<FromShell>(&mut input) {
            Ok(Some((message, body))) => receive(app, message, body),
            Ok(None) => break,
            Err(error) => {
                tracing::error!(%error, "mensagem inválida do Electron");
                break;
            }
        }
    }
    drop(input);
    match child.wait() {
        Ok(status) => tracing::info!(%status, "o Electron fechou"),
        Err(error) => tracing::warn!(%error, "não foi possível esperar o Electron"),
    }
    app.exit(0);
}

fn receive(app: &AppHandle, message: FromShell, body: Vec<u8>) {
    match message {
        FromShell::Listen { event } => listen(app, event),
        FromShell::Invoke {
            id,
            cmd,
            payload,
            headers,
        } => {
            static READY: std::sync::Once = std::sync::Once::new();
            READY.call_once(|| tracing::info!("interface pronta"));
            let body = payload.map_or(InvokeBody::Raw(body), InvokeBody::Json);
            let handle = app.clone();
            // Na thread principal, como o Tauri faz: um comando síncrono pode contar com isso.
            let queued =
                app.run_on_main_thread(move || invoke(&handle, id, cmd, body, header_map(headers)));
            if let Err(error) = queued {
                tracing::warn!(%error, "comando perdido: o app está encerrando");
            }
        }
    }
}

fn invoke(app: &AppHandle, id: u32, cmd: String, body: InvokeBody, headers: HeaderMap) {
    let Some(window) = app.get_webview_window("main") else {
        respond(
            app,
            id,
            InvokeResponse::Err("sem a janela principal".into()),
        );
        return;
    };
    let url = match window.url() {
        Ok(url) => url,
        Err(error) => {
            respond(app, id, InvokeResponse::Err(error.to_string().into()));
            return;
        }
    };
    let request = InvokeRequest {
        cmd,
        callback: CallbackFn(id),
        error: CallbackFn(id),
        url,
        body,
        headers,
        invoke_key: app.invoke_key().to_owned(),
    };
    let handle = app.clone();
    window.on_message(
        request,
        Box::new(move |_webview, _cmd, response, _callback, _error| {
            respond(&handle, id, response);
        }),
    );
}

fn respond(app: &AppHandle, id: u32, response: InvokeResponse) {
    let Some(shell) = app.try_state::<Shell>() else {
        return;
    };
    let (ok, (value, body)) = match response {
        InvokeResponse::Ok(body) => (true, split(body)),
        InvokeResponse::Err(error) => (false, (raw(error.0.to_string()), Vec::new())),
    };
    shell.send(ToShell::Response { id, ok, value }, body);
}

/// Passa a repassar o evento, uma vez só por nome.
fn listen(app: &AppHandle, event: String) {
    let Some(shell) = app.try_state::<Shell>() else {
        return;
    };
    let fresh = shell
        .listening
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(event.clone());
    if !fresh {
        return;
    }
    let handle = app.clone();
    app.listen_any(event.clone(), move |received| {
        if let Some(shell) = handle.try_state::<Shell>() {
            shell.send(
                ToShell::Event {
                    event: event.clone(),
                    value: raw(received.payload().to_owned()),
                },
                Vec::new(),
            );
        }
    });
}

/// Separa a resposta no valor em JSON (que já vem serializado) ou nos bytes crus.
fn split(body: InvokeResponseBody) -> (Option<Box<RawValue>>, Vec<u8>) {
    match body {
        InvokeResponseBody::Json(json) => (raw(json), Vec::new()),
        InvokeResponseBody::Raw(bytes) => (None, bytes),
    }
}

fn raw(json: String) -> Option<Box<RawValue>> {
    // Um valor que não é JSON não sai do Tauri; se sair, chega como `null`.
    let json = if json.is_empty() { "null".into() } else { json };
    RawValue::from_string(json)
        .or_else(|_| RawValue::from_string("null".into()))
        .ok()
}

fn header_map(headers: Vec<(String, String)>) -> HeaderMap {
    headers
        .into_iter()
        .filter_map(|(name, value)| {
            Some((
                HeaderName::try_from(name).ok()?,
                HeaderValue::try_from(value).ok()?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_resposta_em_json_nao_e_serializada_de_novo() {
        let (value, body) = split(InvokeResponseBody::Json(r#"{"a":1}"#.into()));
        let message = ToShell::Response {
            id: 3,
            ok: true,
            value,
        };
        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            json!({ "t": "response", "id": 3, "ok": true, "value": { "a": 1 } })
        );
        assert!(body.is_empty());
    }

    #[test]
    fn os_bytes_crus_vao_no_corpo() {
        let (value, body) = split(InvokeResponseBody::Raw(vec![1, 2]));
        assert!(value.is_none());
        assert_eq!(body, [1, 2]);
    }

    #[test]
    fn le_o_invoke_do_electron() {
        let message = r#"{"t":"invoke","id":1,"cmd":"x","payload":{"a":1},"headers":[["k","v"]]}"#;
        match serde_json::from_str(message).unwrap() {
            FromShell::Invoke { cmd, headers, .. } => {
                assert_eq!(cmd, "x");
                assert_eq!(header_map(headers).get("k").unwrap(), "v");
            }
            FromShell::Listen { .. } => panic!("era um invoke"),
        }
    }
}
