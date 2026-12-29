//! As miniaturas da própria transmissão no painel, tiradas da captura que já está no ar. O seletor
//! do Linux não tem miniaturas: quem as mostra é o diálogo do compositor.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gstreamer_video::VideoFormat;

use super::capture;
use super::gst_util::{self, Converter};
use crate::error::AppError;
use crate::media::capture::{spawn_capture, EndReason};
use crate::media::sources::SourceRef;
use crate::media::thumbnails::{encode_jpeg, OnThumbnail, THUMB_FPS, THUMB_SIZE};
use crate::media::{CaptureHandle, SinkStatus};

struct Reader {
    converter: Converter,
    seen: u64,
}

/// Ver [`crate::media::thumbnails::spawn_thumbnails`]. Uma fonte que não está sendo transmitida é
/// ignorada até entrar no ar.
///
/// # Bloqueia
///
/// Até a thread começar. Só chamar dentro de `spawn_blocking`.
pub fn spawn_thumbnails(
    mut sources: Vec<SourceRef>,
    updates: Receiver<Vec<SourceRef>>,
    mut on_thumbnail: OnThumbnail,
) -> Result<CaptureHandle, AppError> {
    gst_util::init()?;
    spawn_capture("ashtar-thumbs", Box::new(|_| {}), move |mut ctx| {
        ctx.ready.ok();
        let mut readers: HashMap<SourceRef, Reader> = HashMap::new();
        while !ctx.stop.load(Ordering::Acquire) {
            while let Ok(wanted) = updates.try_recv() {
                sources = wanted;
                readers.retain(|source, _| sources.contains(source));
            }
            for &source in &sources {
                match read(source, &mut readers) {
                    Ok(Some(jpeg)) => {
                        if let SinkStatus::Stop = on_thumbnail(source, &jpeg) {
                            return EndReason::Stopped;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(target: "media", %error, "miniatura perdida");
                        readers.remove(&source);
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(1) / THUMB_FPS);
        }
        EndReason::Stopped
    })
}

/// O JPEG da imagem nova de `source`, se há uma.
fn read(
    source: SourceRef,
    readers: &mut HashMap<SourceRef, Reader>,
) -> Result<Option<Vec<u8>>, AppError> {
    let Some(frame) = capture::shared(source).and_then(|shared| shared.latest()) else {
        readers.remove(&source);
        return Ok(None);
    };
    if !readers
        .get(&source)
        .is_some_and(|reader| reader.converter.fits(&frame.sample, THUMB_SIZE))
    {
        let gpu = frame.sample.caps().is_some_and(gst_util::on_gpu);
        let converter = Converter::new(gpu, VideoFormat::Bgra, THUMB_SIZE)?;
        readers.insert(source, Reader { converter, seen: 0 });
    }
    let Some(reader) = readers.get_mut(&source) else {
        return Ok(None);
    };
    if reader.seen == frame.number {
        return Ok(None);
    }
    let bgra = reader.converter.convert(&frame.sample)?;
    reader.seen = frame.number;
    encode_jpeg(&bgra, THUMB_SIZE.0, THUMB_SIZE.1).map(Some)
}

/// A imagem atual de `source` em BGRA, no tamanho cheio: o print da própria transmissão.
///
/// # Bloqueia
///
/// Até a conversão acabar. Só chamar dentro de `spawn_blocking`.
pub fn capture_still(source: SourceRef) -> Result<(Vec<u8>, u32, u32), AppError> {
    let missing = || AppError::VideoCapture("a transmissão não está no ar".into());
    let frame = capture::shared(source)
        .and_then(|shared| shared.latest())
        .ok_or_else(missing)?;
    let (width, height) = gst_util::size_of(&frame.sample).ok_or_else(missing)?;
    let gpu = frame.sample.caps().is_some_and(gst_util::on_gpu);
    let bgra = Converter::new(gpu, VideoFormat::Bgra, (width, height))?.convert(&frame.sample)?;
    Ok((bgra, width, height))
}
