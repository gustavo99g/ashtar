//! Os clipes das transmissões (ADR 0040, plano da v1.1).
//!
//! Enquanto alguém transmite, o [`ClipRecorder`] guarda os últimos 2 minutos no PC de quem
//! transmite: o vídeo como já sai do encoder (em disco, [`buffer`]) e o áudio da transmissão (na
//! memória, [`audio`]). Quando alguém clipa, a API avisa quem transmite, e o app corta o trecho
//! ([`ClipRecorder::cut`]) num MP4 ([`mux`]) e o manda para o R2.
//!
//! Só a transmissão com o encoder de hardware tem clipe: no plano B (software) não há H.264 no
//! app para guardar, e o corte diz isso.

pub mod audio;
pub mod buffer;
pub mod mux;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use audio::{AudioRing, AudioTee, SharedRing};
use buffer::{read_frames, VideoBuffer, KEEP};
use mux::{VideoFrame, Written};

use crate::error::AppError;
use crate::media::encoded::{PacketSink, VideoPacket};
use crate::media::sources::SourceRef;
use crate::media::{platform, AudioSink, SinkStatus};

/// As durações que dá para pedir, em segundos (decisão 8).
pub const CHOICES: [u32; 3] = [30, 60, 120];

/// A pasta de todos os buffers: `%TEMP%\ashtar-clipes`.
fn root() -> PathBuf {
    std::env::temp_dir().join("ashtar-clipes")
}

/// Apaga o que sobrou de transmissões anteriores (um app fechado à força não limpa).
pub fn clean_old_dirs() {
    let Ok(entries) = std::fs::read_dir(root()) else {
        return;
    };
    let mine = format!("{}-", std::process::id());
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(&mine) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// O gravador da transmissão atual. Clonar dá outra referência para o mesmo buffer.
#[derive(Clone)]
pub struct ClipRecorder {
    video: Arc<Mutex<VideoBuffer>>,
    audio: SharedRing,
    source: SourceRef,
}

/// O vídeo da transmissão entrando no buffer. Nunca para a transmissão.
pub struct RecorderSink(Arc<Mutex<VideoBuffer>>);

impl PacketSink for RecorderSink {
    fn push(&mut self, packet: &VideoPacket) -> SinkStatus {
        if let VideoPacket::Encoded(frame) = packet {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(frame);
        }
        SinkStatus::Continue
    }
}

/// O clipe cortado, num arquivo temporário.
#[derive(Debug)]
pub struct Cut {
    pub path: PathBuf,
    pub size: u64,
    pub written: Written,
}

impl ClipRecorder {
    pub fn start(source: SourceRef) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        clean_old_dirs();
        let name = format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        Ok(Self {
            video: Arc::new(Mutex::new(VideoBuffer::new(root().join(name), KEEP)?)),
            audio: Arc::new(Mutex::new(AudioRing::new(KEEP))),
            source,
        })
    }

    pub fn video_sink(&self) -> RecorderSink {
        RecorderSink(self.video.clone())
    }

    pub fn audio_tee<S: AudioSink>(&self, inner: S) -> AudioTee<S> {
        AudioTee::new(inner, self.audio.clone())
    }

    /// A fonte da transmissão, para a capa do clipe.
    pub fn source(&self) -> SourceRef {
        self.source
    }

    /// Corta os últimos `seconds` em `out`.
    ///
    /// # Bloqueia
    ///
    /// Lê até 2 min de vídeo do disco e codifica o áudio: só chamar dentro de `spawn_blocking`.
    pub fn cut(&self, seconds: u32, out: &Path) -> Result<Cut, AppError> {
        let snapshot = self
            .video
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot();
        let (width, height) = (snapshot.width, snapshot.height);
        let picked = snapshot.last(seconds);
        if picked.is_empty() {
            return Err(AppError::Internal(
                "ainda não há vídeo guardado desta transmissão".into(),
            ));
        }
        let data = read_frames(&picked)
            .map_err(|error| AppError::Internal(format!("não deu para ler o buffer: {error}")))?;
        let frames: Vec<VideoFrame> = picked
            .iter()
            .zip(data)
            .map(|((_, index), data)| VideoFrame {
                data,
                timestamp_us: index.timestamp_us,
                keyframe: index.keyframe,
            })
            .collect();
        drop(picked);
        drop(snapshot);

        let from = frames.first().map_or(0, |frame| frame.timestamp_us);
        let to = frames.last().map_or(0, |frame| frame.timestamp_us) + 16_667;
        let pcm = self
            .audio
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .range(from, to);
        let aac = pcm.and_then(|pcm| match platform::encode_aac(&pcm) {
            Ok(frames) => Some(frames),
            Err(error) => {
                tracing::warn!(target: "media", %error, "o clipe vai sem som");
                None
            }
        });

        let written = mux::write_mp4(out, &frames, width, height, aac.as_deref())?;
        let size = std::fs::metadata(out)
            .map_err(|error| AppError::Internal(format!("o clipe sumiu: {error}")))?
            .len();
        tracing::info!(
            target: "media",
            segundos = seconds,
            bytes = size,
            frames = frames.len(),
            som = written.has_audio,
            "clipe cortado"
        );
        Ok(Cut {
            path: out.to_path_buf(),
            size,
            written,
        })
    }
}

/// O gravador da transmissão no ar, se houver.
static ACTIVE: Mutex<Option<ClipRecorder>> = Mutex::new(None);

pub fn set_active(recorder: Option<ClipRecorder>) {
    *ACTIVE.lock().unwrap_or_else(PoisonError::into_inner) = recorder;
}

pub fn active() -> Option<ClipRecorder> {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::encoded::EncodedFrame;

    fn keyframe_data() -> Vec<u8> {
        [
            &[0, 0, 0, 1, 0x67, 0x64, 0, 0x1F][..],
            &[0, 0, 0, 1, 0x68, 0xEE, 0x3C, 0x80],
            &[0, 0, 0, 1, 0x65, 1, 2, 3],
        ]
        .concat()
    }

    #[test]
    fn a_recorder_cuts_what_it_saw() {
        let recorder = ClipRecorder::start(SourceRef::Monitor(1)).unwrap();
        let mut sink = recorder.video_sink();
        let start = audio::now_us() - 10_000_000;
        for n in 0..600 {
            let keyframe = n % 240 == 0;
            let packet = VideoPacket::Encoded(EncodedFrame {
                data: if keyframe {
                    keyframe_data()
                } else {
                    vec![0, 0, 0, 1, 0x41, n as u8]
                },
                keyframe,
                timestamp_us: start + n * 16_667,
                width: 1280,
                height: 720,
            });
            sink.push(&packet);
        }
        let out = std::env::temp_dir().join(format!("ashtar-cut-{}.mp4", std::process::id()));
        let cut = recorder.cut(5, &out).unwrap();
        // 600 frames; fim em 599, 5 s pedidos começam no 299, e o keyframe de antes é o 240.
        assert_eq!(cut.written.width, 1280);
        assert!(cut.written.duration_ms > 5_000 && cut.written.duration_ms < 6_100);
        assert!(cut.size > 0);
        std::fs::remove_file(out).unwrap();
    }

    #[test]
    fn an_empty_recorder_says_so() {
        let recorder = ClipRecorder::start(SourceRef::Monitor(1)).unwrap();
        let out = std::env::temp_dir().join("ashtar-cut-vazio.mp4");
        assert!(recorder.cut(30, &out).is_err());
    }
}
