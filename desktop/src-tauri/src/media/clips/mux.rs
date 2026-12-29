//! Monta o MP4 do clipe (decisão 6 do plano da v1.1): o H.264 como saiu do encoder, sem
//! recodificar, e o áudio em AAC.
//!
//! O MP4 guarda o H.264 com o tamanho na frente de cada NAL (AVCC), e o SPS e o PPS vão uma vez
//! só, no cabeçalho da trilha: cada frame em Annex B perde os start codes, o SPS, o PPS e o
//! delimitador (AUD).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use bytes::Bytes;
use mp4::{
    AacConfig, AudioObjectType, AvcConfig, ChannelConfig, MediaConfig, Mp4Config, Mp4Sample,
    Mp4Writer, SampleFreqIndex, TrackConfig, TrackType,
};

use crate::error::AppError;
use crate::media::h264::nal_units;
use crate::media::AUDIO_SAMPLE_RATE;

const NAL_SPS: u8 = 7;
const NAL_PPS: u8 = 8;
const NAL_AUD: u8 = 9;

/// A escala de tempo do vídeo (a de sempre do MPEG).
const VIDEO_TIMESCALE: u32 = 90_000;
/// Cada frame AAC tem 1024 amostras por canal.
pub const AAC_FRAME: usize = 1024;
/// O bitrate do AAC: 160 kbps em estéreo.
pub const AAC_BITRATE: u32 = 160_000;

/// Um frame de vídeo do trecho, em Annex B.
pub struct VideoFrame {
    pub data: Vec<u8>,
    pub timestamp_us: i64,
    pub keyframe: bool,
}

/// O que o clipe tem, para o `POST /api/clips/{id}/ready`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub width: u32,
    pub height: u32,
    pub duration_ms: i64,
    pub has_audio: bool,
}

fn mux_error(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(format!("não deu para montar o MP4 do clipe: {error}"))
}

/// O SPS e o PPS do primeiro keyframe.
fn param_sets(frame: &VideoFrame) -> Option<(Vec<u8>, Vec<u8>)> {
    let nals = nal_units(&frame.data);
    let sps = nals.iter().find(|nal| nal[0] & 0x1F == NAL_SPS)?;
    let pps = nals.iter().find(|nal| nal[0] & 0x1F == NAL_PPS)?;
    Some((sps.to_vec(), pps.to_vec()))
}

/// Annex B para AVCC, sem o SPS, o PPS e o AUD.
pub fn to_avcc(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for nal in nal_units(data) {
        if matches!(nal[0] & 0x1F, NAL_SPS | NAL_PPS | NAL_AUD) {
            continue;
        }
        out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

/// O início de cada frame na escala do vídeo, contado do primeiro.
fn video_times(frames: &[VideoFrame]) -> Vec<u64> {
    let first = frames.first().map_or(0, |frame| frame.timestamp_us);
    let mut last = 0u64;
    frames
        .iter()
        .enumerate()
        .map(|(n, frame)| {
            let at = ((frame.timestamp_us - first).max(0) as u64) * u64::from(VIDEO_TIMESCALE)
                / 1_000_000;
            // Sempre para a frente: dois frames no mesmo horário ganham 1 de diferença.
            let at = if n == 0 { 0 } else { at.max(last + 1) };
            last = at;
            at
        })
        .collect()
}

/// Grava o MP4 em `path`. `frames` começa num keyframe; `aac` são os frames AAC crus (sem ADTS)
/// do mesmo trecho, ou `None` para um clipe sem som.
pub fn write_mp4(
    path: &Path,
    frames: &[VideoFrame],
    width: u32,
    height: u32,
    aac: Option<&[Vec<u8>]>,
) -> Result<Written, AppError> {
    let first = frames
        .first()
        .filter(|frame| frame.keyframe)
        .ok_or_else(|| mux_error("o trecho não começa num keyframe"))?;
    let (sps, pps) = param_sets(first).ok_or_else(|| mux_error("o keyframe veio sem SPS/PPS"))?;
    let (Ok(w16), Ok(h16)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(mux_error("imagem grande demais"));
    };

    let file = File::create(path).map_err(mux_error)?;
    let config = Mp4Config {
        major_brand: "isom".parse().map_err(mux_error)?,
        minor_version: 512,
        compatible_brands: ["isom", "iso2", "avc1", "mp41"]
            .iter()
            .map(|brand| brand.parse())
            .collect::<Result<_, _>>()
            .map_err(mux_error)?,
        timescale: 1000,
    };
    let mut writer = Mp4Writer::write_start(BufWriter::new(file), &config).map_err(mux_error)?;

    writer
        .add_track(&TrackConfig {
            track_type: TrackType::Video,
            timescale: VIDEO_TIMESCALE,
            language: "und".into(),
            media_conf: MediaConfig::AvcConfig(AvcConfig {
                width: w16,
                height: h16,
                seq_param_set: sps,
                pic_param_set: pps,
            }),
        })
        .map_err(mux_error)?;
    let aac = aac.filter(|frames| !frames.is_empty());
    if aac.is_some() {
        writer
            .add_track(&TrackConfig {
                track_type: TrackType::Audio,
                timescale: AUDIO_SAMPLE_RATE,
                language: "und".into(),
                media_conf: MediaConfig::AacConfig(AacConfig {
                    bitrate: AAC_BITRATE,
                    profile: AudioObjectType::AacLowComplexity,
                    freq_index: SampleFreqIndex::Freq48000,
                    chan_conf: ChannelConfig::Stereo,
                }),
            })
            .map_err(mux_error)?;
    }

    let times = video_times(frames);
    // O último frame dura o mesmo que o anterior (ou 1/60 s, se o clipe tiver um frame só).
    let last_duration = match times.as_slice() {
        [.., before, last] => (last - before).max(1),
        _ => u64::from(VIDEO_TIMESCALE / 60),
    };
    for (n, frame) in frames.iter().enumerate() {
        let duration = times
            .get(n + 1)
            .map_or(last_duration, |next| next - times[n]);
        writer
            .write_sample(
                1,
                &Mp4Sample {
                    start_time: times[n],
                    duration: duration as u32,
                    rendering_offset: 0,
                    is_sync: frame.keyframe,
                    bytes: Bytes::from(to_avcc(&frame.data)),
                },
            )
            .map_err(mux_error)?;
    }
    let video_end = times.last().copied().unwrap_or(0) + last_duration;

    if let Some(aac) = aac {
        for (n, frame) in aac.iter().enumerate() {
            writer
                .write_sample(
                    2,
                    &Mp4Sample {
                        start_time: (n * AAC_FRAME) as u64,
                        duration: AAC_FRAME as u32,
                        rendering_offset: 0,
                        is_sync: true,
                        bytes: Bytes::from(frame.clone()),
                    },
                )
                .map_err(mux_error)?;
        }
    }
    writer.write_end().map_err(mux_error)?;
    let mut inner = writer.into_writer();
    std::io::Write::flush(&mut inner).map_err(mux_error)?;

    Ok(Written {
        width,
        height,
        duration_ms: (video_end * 1000 / u64::from(VIDEO_TIMESCALE)) as i64,
        has_audio: aac.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPS: [u8; 5] = [0x67, 0x64, 0x00, 0x1F, 0xAC];
    const PPS: [u8; 4] = [0x68, 0xEE, 0x3C, 0x80];

    fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter()
            .flat_map(|nal| [&[0, 0, 0, 1][..], nal].concat())
            .collect()
    }

    fn frames(count: usize) -> Vec<VideoFrame> {
        (0..count)
            .map(|n| {
                let keyframe = n == 0;
                let data = if keyframe {
                    annex_b(&[&[0x09, 0xF0], &SPS, &PPS, &[0x65, 1, 2, 3]])
                } else {
                    annex_b(&[&[0x41, n as u8, 9]])
                };
                VideoFrame {
                    data,
                    timestamp_us: 1_700_000_000_000_000 + n as i64 * 16_667,
                    keyframe,
                }
            })
            .collect()
    }

    #[test]
    fn avcc_keeps_only_the_picture() {
        let data = annex_b(&[&[0x09, 0xF0], &SPS, &PPS, &[0x65, 1, 2, 3]]);
        assert_eq!(to_avcc(&data), vec![0, 0, 0, 4, 0x65, 1, 2, 3]);
    }

    #[test]
    fn times_always_move_forward() {
        let mut list = frames(3);
        list[2].timestamp_us = list[1].timestamp_us;
        assert_eq!(video_times(&list), vec![0, 1500, 1501]);
    }

    #[test]
    fn a_clip_is_a_readable_mp4() {
        let path = std::env::temp_dir().join(format!("ashtar-mux-{}.mp4", std::process::id()));
        let aac = vec![vec![0x21, 0x10, 0x05]; 10];
        let written = write_mp4(&path, &frames(60), 1280, 720, Some(&aac)).unwrap();
        assert_eq!(written.duration_ms, 1000);
        assert!(written.has_audio);

        let file = File::open(&path).unwrap();
        let size = file.metadata().unwrap().len();
        let reader = mp4::Mp4Reader::read_header(std::io::BufReader::new(file), size).unwrap();
        let video = reader.tracks().get(&1).unwrap();
        assert_eq!(video.width(), 1280);
        assert_eq!(video.height(), 720);
        assert_eq!(video.sample_count(), 60);
        assert_eq!(video.sequence_parameter_set().unwrap(), SPS);
        let audio = reader.tracks().get(&2).unwrap();
        assert_eq!(audio.sample_count(), 10);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_clip_without_a_keyframe_fails() {
        let path = std::env::temp_dir().join("ashtar-mux-sem-keyframe.mp4");
        let list = frames(3);
        assert!(write_mp4(&path, &list[1..], 1280, 720, None).is_err());
    }
}
