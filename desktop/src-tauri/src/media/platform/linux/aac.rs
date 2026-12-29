//! O AAC do áudio dos clipes, pelo GStreamer: o da Fraunhofer quando há, senão o do FFmpeg.

use gstreamer as gst;
use gstreamer::prelude::*;

use super::gst_util;
use crate::error::AppError;
use crate::media::clips::mux::{AAC_BITRATE, AAC_FRAME};
use crate::media::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};

/// Codifica `pcm` (estéreo intercalado a 48 kHz) em frames AAC crus, de 1024 amostras cada.
///
/// # Bloqueia
///
/// Uns décimos de segundo para 2 min de áudio. Só chamar fora da thread da interface.
pub fn encode_aac(pcm: &[i16]) -> Result<Vec<Vec<u8>>, AppError> {
    gst_util::init()?;
    let element = ["fdkaacenc", "avenc_aac"]
        .into_iter()
        .find(|element| gst_util::has(element))
        .unwrap_or("avenc_aac");
    let src = gst_util::app_src();
    src.set_is_live(false);
    src.set_max_buffers(0);
    src.set_caps(Some(
        &gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("layout", "interleaved")
            .field("rate", AUDIO_SAMPLE_RATE as i32)
            .field("channels", AUDIO_CHANNELS as i32)
            .field("channel-mask", gst::Bitmask::new(3))
            .build(),
    ));
    let convert = gst_util::make("audioconvert")?;
    let encoder = gst_util::make(element)?;
    encoder.set_property("bitrate", AAC_BITRATE as i32);
    let raw = gst_util::caps_filter(
        &gst::Caps::builder("audio/mpeg")
            .field("mpegversion", 4i32)
            .field("stream-format", "raw")
            .build(),
    )?;
    let sink = gst_util::app_sink(0, false);
    let pipeline = gst_util::line(&[
        src.upcast_ref(),
        &convert,
        &encoder,
        &raw,
        sink.upcast_ref(),
    ])?;
    let out = run(&pipeline, &src, &sink, pcm);
    let _ = pipeline.set_state(gst::State::Null);
    out
}

fn run(
    pipeline: &gst::Pipeline,
    src: &gstreamer_app::AppSrc,
    sink: &gstreamer_app::AppSink,
    pcm: &[i16],
) -> Result<Vec<Vec<u8>>, AppError> {
    gst_util::set_state(pipeline, gst::State::Playing)?;
    let refused = |error| AppError::AudioCapture(format!("o AAC não aceitou o áudio: {error}"));
    for (n, chunk) in pcm.chunks(AAC_FRAME * AUDIO_CHANNELS).enumerate() {
        let bytes: Vec<u8> = chunk
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(gst::ClockTime::from_nseconds(
                (n * AAC_FRAME) as u64 * 1_000_000_000 / u64::from(AUDIO_SAMPLE_RATE),
            ));
        }
        src.push_buffer(buffer).map_err(refused)?;
    }
    src.end_of_stream().map_err(refused)?;
    let mut out = Vec::with_capacity(pcm.len() / (AAC_FRAME * AUDIO_CHANNELS) + 2);
    while let Ok(sample) = sink.pull_sample() {
        let Some(buffer) = sample.buffer() else {
            continue;
        };
        let data = buffer
            .map_readable()
            .map_err(|_| AppError::AudioCapture("o AAC não abriu".into()))?;
        if !data.is_empty() {
            out.push(data.to_vec());
        }
    }
    match gst_util::bus_error(pipeline) {
        Some(error) if out.is_empty() => Err(AppError::AudioCapture(format!("AAC: {error}"))),
        _ => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn um_segundo_de_som_vira_uns_47_frames() {
        let pcm: Vec<i16> = (0..AUDIO_SAMPLE_RATE as usize)
            .flat_map(|n| {
                let value = ((n as f32 * 0.0576).sin() * 8000.0) as i16;
                [value, value]
            })
            .collect();
        let frames = encode_aac(&pcm).expect("o AAC existe onde os testes rodam");
        assert!((46..=50).contains(&frames.len()), "{}", frames.len());
        // Cru, sem o cabeçalho ADTS (0xFFF).
        assert!(frames.iter().all(|frame| frame[..2] != [0xff, 0xf1]));
    }
}
