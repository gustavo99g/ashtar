//! O vídeo da transmissão no Linux: a captura do portal, o encoder da placa (VA-API, pelo
//! GStreamer) e o plano B. O desenho é o do `win32/pipeline.rs`: uma thread, um laço no ritmo do
//! fps, a imagem mais nova a cada volta, e o encoder refeito quando o preset ou a fonte mudam.
//!
//! - **Placa**: a imagem vai como veio do compositor para o `vapostproc` (reduz, com bordas) e
//!   para o `vah264enc`, sem passar pelo processador quando vem em DMA-BUF.
//! - **Plano B**: a imagem reduzida volta para a memória em NV12, e o libwebrtc codifica em VP8.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use super::capture::{Capture, Frame};
use super::gst_util::{self, Converter};
use crate::error::AppError;
use crate::media::capture::{spawn_capture, EndReason};
use crate::media::clips::audio::now_us;
use crate::media::encoded::{EncodedFrame, PacketSink, RawFrame, VideoPacket};
use crate::media::sources::SourceRef;
use crate::media::video::{
    output_size, EncoderKind, ResizeSettle, VideoCommand, VideoConfig, VideoControl, VideoFormat,
    VideoStats, RESEND_AFTER,
};
use crate::media::{CaptureHandle, OnEnd, SinkStatus};

/// Quanto a thread dorme, no máximo, entre uma volta e outra: o que o encoder termina não deve
/// esperar o próximo frame para sair.
const MAX_NAP: Duration = Duration::from_millis(2);
/// Um keyframe a cada 4 s no máximo, como no Windows: é o quanto um clipe pode ganhar no começo.
const GOP_SECONDS: u32 = 4;
/// Quantas imagens cabem no encoder antes de uma nova ser descartada.
const MAX_IN_FLIGHT: usize = 3;
/// Quanto esperar o encoder da placa responder no teste do começo.
const PROBE_WAIT: Duration = Duration::from_secs(3);
/// Mudar o bitrate do `vah264enc` refaz a sequência (sai um keyframe): só vale para uma diferença
/// que se nota, e não a cada estimativa da LiveKit.
const BITRATE_STEP: f64 = 0.10;
const BITRATE_EVERY: Duration = Duration::from_secs(2);

/// Ver o módulo. Os parâmetros são os de [`crate::media::video::spawn_video`], mais
/// `force_software` (o plano B mesmo com encoder de hardware).
///
/// # Bloqueia
///
/// Até a captura e o encoder começarem. Só chamar dentro de `spawn_blocking`.
pub fn spawn_video(
    config: VideoConfig,
    force_software: bool,
    sink: impl PacketSink,
    on_end: OnEnd,
) -> Result<(CaptureHandle, VideoControl, VideoStats), AppError> {
    spawn_with(config, force_software, sink, on_end, Box::new(Capture::new))
}

type OpenCapture = Box<dyn Fn(SourceRef, bool) -> Result<Capture, AppError> + Send>;

fn spawn_with(
    config: VideoConfig,
    force_software: bool,
    mut sink: impl PacketSink,
    on_end: OnEnd,
    open: OpenCapture,
) -> Result<(CaptureHandle, VideoControl, VideoStats), AppError> {
    gst_util::init()?;
    let (control, commands) = VideoControl::new();
    let stats = VideoStats::new(
        EncoderKind::Software,
        super::gpu_name().unwrap_or_default(),
        config.format.bitrate_bps,
    );
    let thread_stats = stats.clone();

    let handle = spawn_capture("ashtar-video", on_end, move |mut ctx| {
        let mut pipeline = match Pipeline::new(config, force_software, thread_stats, open) {
            Ok(pipeline) => pipeline,
            Err(error) => {
                ctx.ready.fail(error);
                return EndReason::Stopped;
            }
        };
        ctx.ready.ok();
        let stopped = || ctx.stop.load(Ordering::Acquire);
        let reason = match pipeline.run(&commands, &mut sink, &stopped) {
            Ok(reason) => reason,
            Err(error) => {
                tracing::error!(target: "media", %error, "o vídeo da transmissão parou com erro");
                EndReason::Error(error.to_string())
            }
        };
        ctx.report(reason.clone());
        drop(pipeline);
        tracing::info!(target: "media", "vídeo da transmissão liberado");
        reason
    })?;
    Ok((handle, control, stats))
}

/// O elemento que codifica H.264, na ordem de preferência. `ASHTAR_ENCODER=x264` usa o do
/// processador por este mesmo caminho: serve para testar onde não há placa.
fn encoder_element() -> Option<&'static str> {
    if std::env::var("ASHTAR_ENCODER").is_ok_and(|value| value.trim() == "x264") {
        return gst_util::has("x264enc").then_some("x264enc");
    }
    ["vah264enc", "vah264lpenc"]
        .into_iter()
        .find(|element| gst_util::has(element))
}

/// Uma imagem pronta do encoder.
struct Encoded {
    data: Vec<u8>,
    keyframe: bool,
    arrived: Instant,
}

/// `appsrc → redução → encoder → h264parse → appsink`.
struct HardwareEncoder {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    sink: gst_app::AppSink,
    encoder: gst::Element,
    started: Instant,
    last_time: gst::ClockTime,
    /// As imagens que entraram e ainda não saíram: o horário na linha e a chegada da captura.
    in_flight: VecDeque<(gst::ClockTime, Instant)>,
    fps: u32,
    bitrate_bps: u32,
    bitrate_at: Instant,
}

impl HardwareEncoder {
    fn new(
        element: &str,
        size: (u32, u32),
        format: VideoFormat,
        bitrate_bps: u32,
    ) -> Result<Self, AppError> {
        let cpu = element == "x264enc";
        let src = gst_util::app_src();
        let scale = gst_util::make(if cpu {
            "videoconvertscale"
        } else {
            "vapostproc"
        })?;
        scale.set_property("add-borders", true);
        let nv12 = gst::Caps::builder("video/x-raw")
            .field("format", "NV12")
            .field("width", size.0 as i32)
            .field("height", size.1 as i32)
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1));
        let nv12 = if cpu {
            nv12.build()
        } else {
            nv12.features(["memory:VAMemory"]).build()
        };
        let nv12 = gst_util::caps_filter(&nv12)?;
        let encoder = gst_util::make(element)?;
        let gop = format.fps * GOP_SECONDS;
        encoder.set_property("bitrate", (bitrate_bps / 1000).max(1));
        encoder.set_property("key-int-max", gop);
        if cpu {
            encoder.set_property_from_str("tune", "zerolatency");
            encoder.set_property_from_str("speed-preset", "ultrafast");
        } else {
            encoder.set_property_from_str("rate-control", "cbr");
            encoder.set_property("b-frames", 0u32);
            encoder.set_property("ref-frames", 1u32);
        }
        let parse = gst_util::make("h264parse")?;
        // O SPS e o PPS antes de cada keyframe, para quem entra no meio.
        parse.set_property("config-interval", -1i32);
        let annex_b = gst_util::caps_filter(
            &gst::Caps::builder("video/x-h264")
                .field("stream-format", "byte-stream")
                .field("alignment", "au")
                .build(),
        )?;
        let sink = gst_util::app_sink(0, false);
        let pipeline = gst_util::line(&[
            src.upcast_ref(),
            &scale,
            &nv12,
            &encoder,
            &parse,
            &annex_b,
            sink.upcast_ref(),
        ])?;
        gst_util::set_state(&pipeline, gst::State::Playing)?;
        let now = Instant::now();
        Ok(Self {
            pipeline,
            src,
            sink,
            encoder,
            started: now,
            last_time: gst::ClockTime::ZERO,
            in_flight: VecDeque::new(),
            fps: format.fps,
            bitrate_bps,
            bitrate_at: now,
        })
    }

    /// Codifica uma imagem inteira antes de valer: o elemento existir não garante que a placa
    /// aceite este formato e este tamanho.
    fn probe(&mut self, frame: &Frame) -> Result<(), AppError> {
        self.submit(frame)?;
        let deadline = Instant::now() + PROBE_WAIT;
        while Instant::now() < deadline {
            if !self.poll()?.is_empty() {
                return Ok(());
            }
            std::thread::sleep(MAX_NAP);
        }
        Err(AppError::VideoCapture("o encoder não respondeu".into()))
    }

    fn submit(&mut self, frame: &Frame) -> Result<(), AppError> {
        let elapsed = gst::ClockTime::from_nseconds(self.started.elapsed().as_nanos() as u64);
        let time = elapsed.max(self.last_time + gst::ClockTime::from_useconds(1));
        gst_util::push(&self.src, &frame.sample, time, Some(self.fps))?;
        self.last_time = time;
        self.in_flight.push_back((time, frame.arrived));
        Ok(())
    }

    fn poll(&mut self) -> Result<Vec<Encoded>, AppError> {
        if let Some(error) = gst_util::bus_error(&self.pipeline) {
            return Err(AppError::VideoCapture(format!("o encoder parou: {error}")));
        }
        let mut out = Vec::new();
        while let Some(sample) = self.sink.try_pull_sample(gst::ClockTime::ZERO) {
            let Some(buffer) = sample.buffer() else {
                continue;
            };
            let arrived = self.take_arrival(buffer.pts());
            let data = buffer
                .map_readable()
                .map_err(|_| AppError::VideoCapture("o H.264 não abriu".into()))?
                .to_vec();
            out.push(Encoded {
                data,
                keyframe: !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
                arrived,
            });
        }
        Ok(out)
    }

    /// A chegada da imagem com o horário `pts`. As anteriores a ela já não voltam.
    fn take_arrival(&mut self, pts: Option<gst::ClockTime>) -> Instant {
        while let Some((time, arrived)) = self.in_flight.pop_front() {
            if pts.is_none_or(|pts| time >= pts) {
                return arrived;
            }
        }
        Instant::now()
    }

    fn force_keyframe(&self) {
        let event = gst_video::UpstreamForceKeyUnitEvent::builder()
            .all_headers(true)
            .build();
        if let Some(pad) = self.encoder.static_pad("src") {
            pad.send_event(event);
        }
    }

    /// Persegue `target`, sem mexer por qualquer diferença.
    fn follow_bitrate(&mut self, target: u32, now: Instant) {
        let change = (f64::from(target) / f64::from(self.bitrate_bps.max(1)) - 1.0).abs();
        if change < BITRATE_STEP || now.duration_since(self.bitrate_at) < BITRATE_EVERY {
            return;
        }
        self.encoder.set_property("bitrate", (target / 1000).max(1));
        self.bitrate_bps = target;
        self.bitrate_at = now;
    }
}

impl Drop for HardwareEncoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Para onde vai a imagem.
enum Output {
    Hardware(Box<HardwareEncoder>),
    /// Plano B: reduzida para a memória, o libwebrtc codifica.
    Software(Converter),
}

struct Pipeline {
    open: OpenCapture,
    capture: Capture,
    output: Output,
    /// O tamanho do vídeo que sai.
    size: (u32, u32),
    /// O tamanho da fonte na última volta.
    input: (u32, u32),
    stats: VideoStats,
    format: VideoFormat,
    network_bps: u32,
    /// A trilha foi publicada para o plano B: o tipo dela não muda no meio da transmissão.
    software_track: bool,
    paused: bool,
    keyframe_pending: bool,
    last_sent: Option<Instant>,
    resize: ResizeSettle,
}

impl Pipeline {
    fn new(
        config: VideoConfig,
        force_software: bool,
        stats: VideoStats,
        open: OpenCapture,
    ) -> Result<Self, AppError> {
        let element = encoder_element().filter(|_| !force_software);
        let gpu = element.is_some_and(|element| element != "x264enc");
        let capture = open(config.source, gpu)?;
        let input = capture.size();
        let (output, size) = build_output(
            &capture,
            config.format,
            config.format.bitrate_bps,
            element,
            &stats,
        )?;
        let software_track = matches!(output, Output::Software(_));
        Ok(Self {
            open,
            capture,
            output,
            size,
            input,
            stats,
            format: config.format,
            network_bps: u32::MAX,
            software_track,
            paused: false,
            keyframe_pending: true,
            last_sent: None,
            resize: ResizeSettle::default(),
        })
    }

    fn run(
        &mut self,
        commands: &Receiver<VideoCommand>,
        sink: &mut impl PacketSink,
        stopped: &dyn Fn() -> bool,
    ) -> Result<EndReason, AppError> {
        let mut next_frame = Instant::now();
        loop {
            if stopped() {
                return Ok(EndReason::Stopped);
            }
            while let Ok(command) = commands.try_recv() {
                self.handle(command)?;
            }
            if self.capture.is_closed() {
                tracing::info!(target: "media", "a fonte da transmissão fechou");
                return Ok(EndReason::SourceClosed);
            }
            if let SinkStatus::Stop = self.collect(sink)? {
                return Ok(EndReason::Stopped);
            }
            let now = Instant::now();
            if now >= next_frame {
                if let SinkStatus::Stop = self.produce(sink, now)? {
                    return Ok(EndReason::Stopped);
                }
                next_frame += self.format.frame_interval();
                if next_frame < now {
                    next_frame = now + self.format.frame_interval();
                }
            }
            std::thread::sleep(
                next_frame
                    .saturating_duration_since(Instant::now())
                    .min(MAX_NAP),
            );
        }
    }

    fn handle(&mut self, command: VideoCommand) -> Result<(), AppError> {
        match command {
            VideoCommand::Keyframe => {
                self.keyframe_pending = true;
                self.stats.keyframe_requested();
            }
            VideoCommand::TargetBitrate(bps) => {
                self.network_bps = bps.max(1);
                self.stats.set_target(self.target_bps());
            }
            VideoCommand::Format(format) => {
                format.validate()?;
                self.format = format;
                self.rebuild()?;
            }
            VideoCommand::Source(source) => {
                let gpu = matches!(&self.output, Output::Hardware(_))
                    && encoder_element() != Some("x264enc");
                match (self.open)(source, gpu) {
                    Ok(capture) => {
                        self.capture = capture;
                        self.rebuild()?;
                    }
                    Err(error) => {
                        tracing::warn!(target: "media", %error, "a fonte nova não abriu; segue a antiga");
                    }
                }
            }
            // O cursor vem desenhado pelo compositor, e é escolhido antes do diálogo do portal.
            VideoCommand::Cursor(_) => {}
            VideoCommand::Paused(paused) => {
                self.paused = paused;
                self.stats.set_paused(paused);
                if !paused {
                    self.keyframe_pending = true;
                }
            }
        }
        Ok(())
    }

    /// O que o encoder persegue: o menor entre a estimativa da LiveKit e o bitrate do preset.
    fn target_bps(&self) -> u32 {
        self.network_bps.min(self.format.bitrate_bps)
    }

    /// Refaz o encoder para o formato e a fonte atuais.
    fn rebuild(&mut self) -> Result<(), AppError> {
        let element = encoder_element().filter(|_| !self.software_track);
        let (output, size) = build_output(
            &self.capture,
            self.format,
            self.target_bps(),
            element,
            &self.stats,
        )?;
        if matches!(output, Output::Software(_)) && !self.software_track {
            return Err(AppError::VideoCapture(
                "o encoder da placa não reabriu no tamanho novo".into(),
            ));
        }
        self.output = output;
        self.size = size;
        self.input = self.capture.size();
        self.stats.set_target(self.target_bps());
        self.keyframe_pending = true;
        self.last_sent = None;
        self.resize.clear();
        Ok(())
    }

    /// Entrega ao destino tudo que o encoder terminou.
    fn collect(&mut self, sink: &mut impl PacketSink) -> Result<SinkStatus, AppError> {
        let target = self.target_bps();
        let Output::Hardware(encoder) = &mut self.output else {
            return Ok(SinkStatus::Continue);
        };
        encoder.follow_bitrate(target, Instant::now());
        for encoded in encoder.poll()? {
            let now = Instant::now();
            let age = now.duration_since(encoded.arrived);
            self.stats.frame(encoded.data.len(), age, now);
            let packet = VideoPacket::Encoded(EncodedFrame {
                data: encoded.data,
                keyframe: encoded.keyframe,
                timestamp_us: unix_us_ago(age),
                width: self.size.0,
                height: self.size.1,
            });
            if let SinkStatus::Stop = sink.push(&packet) {
                return Ok(SinkStatus::Stop);
            }
        }
        Ok(SinkStatus::Continue)
    }

    /// O frame da vez: a imagem mais nova, ou a última de novo se a tela está parada.
    fn produce(
        &mut self,
        sink: &mut impl PacketSink,
        now: Instant,
    ) -> Result<SinkStatus, AppError> {
        if self.paused {
            return Ok(SinkStatus::Continue);
        }
        let mut frame = self.capture.next();
        if self.capture.size() != self.input {
            // A janela mudou de tamanho: por enquanto ela entra com bordas na saída de antes.
            self.input = self.capture.size();
            let wanted = output_size(self.input, self.format, !self.software_track);
            self.resize.changed(wanted, self.size, now);
        }
        if self.resize.due(now) {
            tracing::info!(
                target: "media",
                tamanho = %format!("{}x{}", self.input.0, self.input.1),
                "a janela mudou de tamanho: o encoder acompanha"
            );
            self.rebuild()?;
        }
        if frame.is_none() {
            let stale = self
                .last_sent
                .is_none_or(|at| now.duration_since(at) >= RESEND_AFTER);
            if !(stale || self.keyframe_pending) {
                return Ok(SinkStatus::Continue);
            }
            frame = self.capture.last().map(|frame| Frame {
                arrived: now,
                ..frame
            });
        }
        let Some(frame) = frame else {
            return Ok(SinkStatus::Continue);
        };

        match &mut self.output {
            Output::Hardware(encoder) => {
                if encoder.in_flight.len() >= MAX_IN_FLIGHT {
                    self.stats.dropped();
                    return Ok(SinkStatus::Continue);
                }
                if self.keyframe_pending {
                    encoder.force_keyframe();
                    self.keyframe_pending = false;
                }
                encoder.submit(&frame)?;
            }
            Output::Software(converter) => {
                if !converter.fits(&frame.sample, self.size) {
                    let gpu = frame.sample.caps().is_some_and(gst_util::on_gpu);
                    *converter = Converter::new(gpu, gst_video::VideoFormat::Nv12, self.size)?;
                }
                let nv12 = converter.convert(&frame.sample)?;
                let age = frame.arrived.elapsed();
                self.stats.frame(nv12.len(), age, Instant::now());
                self.keyframe_pending = false;
                let packet = VideoPacket::Raw(RawFrame {
                    nv12,
                    timestamp_us: unix_us_ago(age),
                    width: self.size.0,
                    height: self.size.1,
                });
                if let SinkStatus::Stop = sink.push(&packet) {
                    return Ok(SinkStatus::Stop);
                }
            }
        }
        self.last_sent = Some(now);
        Ok(SinkStatus::Continue)
    }
}

/// O horário de `age` atrás, no relógio dos frames.
fn unix_us_ago(age: Duration) -> i64 {
    now_us() - age.as_micros() as i64
}

/// O encoder `element`, testado com a imagem de agora, ou o plano B; e o tamanho de saída.
fn build_output(
    capture: &Capture,
    format: VideoFormat,
    target_bps: u32,
    element: Option<&'static str>,
    stats: &VideoStats,
) -> Result<(Output, (u32, u32)), AppError> {
    if let Some(element) = element {
        let size = output_size(capture.size(), format, true);
        let tried =
            HardwareEncoder::new(element, size, format, target_bps).and_then(|mut encoder| {
                let frame = capture
                    .last()
                    .ok_or_else(|| AppError::VideoCapture("sem imagem para o teste".into()))?;
                encoder.probe(&frame)?;
                Ok(encoder)
            });
        match tried {
            Ok(encoder) => {
                tracing::info!(
                    target: "media",
                    encoder = element,
                    tamanho = %format!("{}x{}", size.0, size.1),
                    kbps = target_bps / 1000,
                    "encoder da placa pronto"
                );
                stats.set_encoder(EncoderKind::Hardware(element.to_owned()));
                stats.set_size(size.0, size.1);
                return Ok((Output::Hardware(Box::new(encoder)), size));
            }
            Err(error) => {
                tracing::warn!(target: "media", %error, encoder = element, "o encoder da placa não abriu; entra o plano B");
            }
        }
    }
    let size = output_size(capture.size(), format, false);
    let gpu = capture
        .last()
        .and_then(|frame| frame.sample.caps().map(gst_util::on_gpu))
        .unwrap_or(false);
    stats.set_encoder(EncoderKind::Software);
    stats.set_size(size.0, size.1);
    let converter = Converter::new(gpu, gst_video::VideoFormat::Nv12, size)?;
    Ok((Output::Software(converter), size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct Collect(mpsc::Sender<VideoPacket>);

    impl PacketSink for Collect {
        fn push(&mut self, packet: &VideoPacket) -> SinkStatus {
            match self.0.send(packet.clone()) {
                Ok(()) => SinkStatus::Continue,
                Err(_) => SinkStatus::Stop,
            }
        }
    }

    fn config() -> VideoConfig {
        VideoConfig {
            source: SourceRef::Monitor(9_000),
            format: VideoFormat {
                max_width: 640,
                max_height: 360,
                fps: 30,
                bitrate_bps: 1_000_000,
            },
            cursor: true,
            software_encoder: true,
        }
    }

    fn run(
        id: u64,
        images: i32,
    ) -> (
        CaptureHandle,
        VideoControl,
        VideoStats,
        mpsc::Receiver<VideoPacket>,
        mpsc::Receiver<EndReason>,
    ) {
        let (tx, packets) = mpsc::channel();
        let (end_tx, ends) = mpsc::channel();
        let (handle, control, stats) = spawn_with(
            config(),
            true,
            Collect(tx),
            Box::new(move |reason| {
                let _ = end_tx.send(reason);
            }),
            Box::new(move |_, _| Capture::fake(id, (1280, 800), images)),
        )
        .expect("a captura de mentira começa");
        (handle, control, stats, packets, ends)
    }

    #[test]
    fn o_plano_b_entrega_nv12_reduzido_e_justo() {
        let (handle, _control, stats, packets, _ends) = run(9_001, -1);
        let packet = packets.recv_timeout(Duration::from_secs(5)).unwrap();
        let VideoPacket::Raw(frame) = packet else {
            panic!("esperava a imagem crua");
        };
        // 1280×800 (8:5) numa caixa 640×360.
        assert_eq!((frame.width, frame.height), (576, 360));
        assert_eq!(frame.nv12.len(), 576 * 360 * 3 / 2);
        assert!(frame.nv12.iter().any(|&byte| byte != frame.nv12[0]));
        assert_eq!(
            stats.snapshot(Instant::now()).encoder,
            EncoderKind::Software
        );
        handle.stop_and_join();
    }

    #[test]
    fn a_fonte_que_acaba_encerra_como_fonte_fechada() {
        let (handle, _control, _stats, _packets, ends) = run(9_002, 5);
        assert!(matches!(
            ends.recv_timeout(Duration::from_secs(5)),
            Ok(EndReason::SourceClosed)
        ));
        handle.stop_and_join();
    }

    #[test]
    fn pausada_nao_manda_imagem() {
        let (handle, control, _stats, packets, _ends) = run(9_003, -1);
        packets.recv_timeout(Duration::from_secs(5)).unwrap();
        control.send(VideoCommand::Paused(true));
        std::thread::sleep(Duration::from_millis(200));
        while packets.try_recv().is_ok() {}
        assert!(packets.recv_timeout(Duration::from_millis(400)).is_err());
        control.send(VideoCommand::Paused(false));
        assert!(packets.recv_timeout(Duration::from_secs(2)).is_ok());
        handle.stop_and_join();
    }
}
