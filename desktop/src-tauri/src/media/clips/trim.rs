//! O corte do rascunho no editor de clipes (emenda da ADR 0040): o trecho que quem clipou escolheu,
//! sem recodificar.
//!
//! Sem recodificar, o vídeo só pode começar num keyframe (a cada 4 s). Por isso o corte copia os
//! frames desde o keyframe de antes do início e põe uma lista de edição (`edts/elst`) em cada
//! trilha: o player decodifica os frames de antes e começa a mostrar no milissegundo escolhido.
//!
//! O rascunho pode ser do app (o MP4 do [`super::mux`]) ou do Transmissor (o do `MediaMuxer` do
//! Android, que às vezes já traz uma lista de edição; ela é respeitada).

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use mp4::{
    AacConfig, AvcConfig, MediaConfig, MediaType, MoovBox, Mp4Config, Mp4Reader, Mp4Track,
    Mp4Writer, TrackConfig, TrackType, WriteBox,
};

use crate::error::AppError;

/// O menor trecho que dá para publicar.
pub const MIN_MS: u64 = 1_000;
/// A escala de tempo do filme (a mesma do [`super::mux`]).
const MOVIE_TIMESCALE: u32 = 1000;

/// O que o corte gravou, para o `POST /api/clips/{id}/publish`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trimmed {
    pub width: u32,
    pub height: u32,
    pub duration_ms: i64,
}

fn trim_error(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(format!("não deu para cortar o clipe: {error}"))
}

/// Uma trilha do rascunho: o início de cada amostra (na escala da trilha), quais são keyframes e
/// quanto somar para chegar ao tempo do filme (a lista de edição de origem).
struct Timeline {
    id: u32,
    timescale: u64,
    times: Vec<u64>,
    /// O fim da última amostra.
    end: u64,
    sync: Vec<bool>,
    /// Somado ao tempo da amostra dá o tempo de apresentação, na escala da trilha.
    shift: i64,
}

impl Timeline {
    fn of(track: &Mp4Track, movie_timescale: u32) -> Self {
        let stbl = &track.trak.mdia.minf.stbl;
        let count = track.sample_count() as usize;
        let mut times = Vec::with_capacity(count);
        let mut at = 0u64;
        for entry in &stbl.stts.entries {
            for _ in 0..entry.sample_count {
                times.push(at);
                at += u64::from(entry.sample_delta);
            }
        }
        if times.len() > count {
            times.truncate(count);
            at = times.last().map_or(0, |last| last + 1);
        }
        let sync = match &stbl.stss {
            Some(stss) => {
                let mut sync = vec![false; times.len()];
                for &n in &stss.entries {
                    if let Some(slot) = (n as usize).checked_sub(1).and_then(|i| sync.get_mut(i)) {
                        *slot = true;
                    }
                }
                sync
            }
            None => vec![true; times.len()],
        };
        let timescale = u64::from(track.timescale().max(1));
        Self {
            id: track.track_id(),
            timescale,
            times,
            end: at,
            sync,
            shift: source_shift(track, movie_timescale, timescale),
        }
    }

    /// `ms` do filme na escala da trilha.
    fn at(&self, ms: u64) -> i64 {
        (ms * self.timescale / 1000) as i64
    }

    /// Até onde a trilha vai, em ms do filme.
    fn end_ms(&self) -> u64 {
        ((self.end as i64 + self.shift).max(0) as u64) * 1000 / self.timescale
    }

    fn presented(&self, sample: usize) -> i64 {
        self.times[sample] as i64 + self.shift
    }
}

/// A lista de edição de origem, se houver: um trecho vazio no começo atrasa a trilha, e o
/// `media_time` do trecho seguinte diz de onde ela começa a tocar.
fn source_shift(track: &Mp4Track, movie_timescale: u32, timescale: u64) -> i64 {
    let Some(elst) = track.trak.edts.as_ref().and_then(|edts| edts.elst.as_ref()) else {
        return 0;
    };
    let movie_timescale = u64::from(movie_timescale.max(1));
    let mut delay = 0i64;
    for entry in &elst.entries {
        let media_time = if elst.version == 1 {
            entry.media_time as i64
        } else {
            i64::from(entry.media_time as u32 as i32)
        };
        if media_time < 0 {
            delay += (entry.segment_duration * timescale / movie_timescale) as i64;
        } else {
            return delay - media_time;
        }
    }
    delay
}

/// Uma lista de edição do corte: `empty` de silêncio (na escala do filme), e depois a trilha a
/// partir de `media_time` por `duration`.
struct Edit {
    empty: u64,
    media_time: u64,
    duration: u64,
}

/// O trecho de uma trilha: as amostras `first..=last` e a lista de edição para começar em
/// `start_ms` e durar `length_ms`.
fn plan(
    timeline: &Timeline,
    first: usize,
    start_ms: u64,
    length_ms: u64,
    end_ms: u64,
) -> Option<(usize, usize, Edit)> {
    let start = timeline.at(start_ms);
    let end = timeline.at(end_ms);
    let last = (first..timeline.times.len())
        .take_while(|&n| timeline.presented(n) < end)
        .last()?;
    let begins = timeline.presented(first);
    // Quanto do começo da trilha fica de fora; negativo é a trilha começando depois do início.
    let skip = start - begins;
    let edit = if skip >= 0 {
        Edit {
            empty: 0,
            media_time: skip as u64,
            duration: length_ms,
        }
    } else {
        let empty =
            ((-skip) as u64 * u64::from(MOVIE_TIMESCALE) / timeline.timescale).min(length_ms);
        Edit {
            empty,
            media_time: 0,
            duration: length_ms - empty,
        }
    };
    Some((first, last, edit))
}

/// O keyframe de vídeo de antes de `start_ms` (ou o primeiro).
fn video_first(video: &Timeline, start_ms: u64) -> usize {
    let start = video.at(start_ms);
    (0..video.times.len())
        .rev()
        .find(|&n| video.sync[n] && video.presented(n) <= start)
        .or_else(|| video.sync.iter().position(|&sync| sync))
        .unwrap_or(0)
}

/// A amostra de áudio mais perto do começo do vídeo, para os dois continuarem juntos.
fn audio_first(audio: &Timeline, video: &Timeline, video_first: usize) -> usize {
    let at = video.presented(video_first) * audio.timescale as i64 / video.timescale as i64;
    (0..audio.times.len())
        .min_by_key(|&n| (audio.presented(n) - at).abs())
        .unwrap_or(0)
}

/// Corta `start_ms..end_ms` do rascunho `source` (de `size` bytes) em `out`.
///
/// # Bloqueia
///
/// Lê o trecho inteiro (do disco ou da rede): só chamar dentro de `spawn_blocking`.
pub fn trim<R: Read + Seek>(
    source: R,
    size: u64,
    start_ms: u64,
    end_ms: u64,
    out: &Path,
) -> Result<Trimmed, AppError> {
    let mut reader = Mp4Reader::read_header(source, size).map_err(trim_error)?;
    let movie_timescale = reader.timescale();

    let tracks = reader.tracks();
    let video_track = tracks
        .values()
        .find(|t| matches!(t.track_type(), Ok(TrackType::Video)))
        .ok_or_else(|| trim_error("o rascunho não tem vídeo"))?;
    if !matches!(video_track.media_type(), Ok(MediaType::H264)) {
        return Err(trim_error("o vídeo do rascunho não é H.264"));
    }
    let width = u32::from(video_track.width());
    let height = u32::from(video_track.height());
    let video_config = TrackConfig {
        track_type: TrackType::Video,
        timescale: video_track.timescale(),
        language: "und".into(),
        media_conf: MediaConfig::AvcConfig(AvcConfig {
            width: video_track.width(),
            height: video_track.height(),
            seq_param_set: video_track
                .sequence_parameter_set()
                .map_err(trim_error)?
                .to_vec(),
            pic_param_set: video_track
                .picture_parameter_set()
                .map_err(trim_error)?
                .to_vec(),
        }),
    };
    let video = Timeline::of(video_track, movie_timescale);
    // O `mvhd` arredonda cada frame para baixo; o fim do vídeo é o que vale.
    let end_ms = end_ms.min(video.end_ms());
    if end_ms < start_ms + MIN_MS {
        return Err(trim_error("o trecho tem de ter pelo menos 1 segundo"));
    }
    let length_ms = end_ms - start_ms;

    let audio_track = tracks
        .values()
        .find(|t| matches!(t.media_type(), Ok(MediaType::AAC)));
    let audio = match audio_track {
        Some(track) => {
            let config = TrackConfig {
                track_type: TrackType::Audio,
                timescale: track.timescale(),
                language: "und".into(),
                media_conf: MediaConfig::AacConfig(AacConfig {
                    bitrate: track.bitrate(),
                    profile: track.audio_profile().map_err(trim_error)?,
                    freq_index: track.sample_freq_index().map_err(trim_error)?,
                    chan_conf: track.channel_config().map_err(trim_error)?,
                }),
            };
            Some((config, Timeline::of(track, movie_timescale)))
        }
        None => None,
    };

    let first = video_first(&video, start_ms);
    let (v_first, v_last, v_edit) = plan(&video, first, start_ms, length_ms, end_ms)
        .ok_or_else(|| trim_error("não há vídeo nesse trecho"))?;
    let audio = audio.and_then(|(config, timeline)| {
        let first = audio_first(&timeline, &video, v_first);
        plan(&timeline, first, start_ms, length_ms, end_ms).map(|plan| (config, timeline, plan))
    });

    // O MP4 novo: o vídeo e o áudio do trecho, amostra por amostra, como vieram.
    let file = File::create(out).map_err(trim_error)?;
    let config = Mp4Config {
        major_brand: "isom".parse().map_err(trim_error)?,
        minor_version: 512,
        compatible_brands: ["isom", "iso2", "avc1", "mp41"]
            .iter()
            .map(|brand| brand.parse())
            .collect::<Result<_, _>>()
            .map_err(trim_error)?,
        timescale: MOVIE_TIMESCALE,
    };
    let mut writer = Mp4Writer::write_start(BufWriter::new(file), &config).map_err(trim_error)?;
    writer.add_track(&video_config).map_err(trim_error)?;
    let mut edits = vec![(1u32, v_edit)];
    if let Some((config, _, _)) = &audio {
        writer.add_track(config).map_err(trim_error)?;
    }
    copy_samples(&mut reader, &mut writer, video.id, 1, v_first, v_last)?;
    if let Some((_, timeline, (first, last, edit))) = audio {
        copy_samples(&mut reader, &mut writer, timeline.id, 2, first, last)?;
        edits.push((2, edit));
    }
    writer.write_end().map_err(trim_error)?;
    let mut inner = writer.into_writer();
    inner.flush().map_err(trim_error)?;
    drop(inner);

    add_edits(out, &edits, length_ms)?;
    Ok(Trimmed {
        width,
        height,
        duration_ms: length_ms as i64,
    })
}

fn copy_samples<R: Read + Seek, W: Write + Seek>(
    reader: &mut Mp4Reader<R>,
    writer: &mut Mp4Writer<W>,
    from: u32,
    to: u32,
    first: usize,
    last: usize,
) -> Result<(), AppError> {
    for n in first..=last {
        let sample = reader
            .read_sample(from, n as u32 + 1)
            .map_err(trim_error)?
            .ok_or_else(|| trim_error("faltou uma amostra no rascunho"))?;
        writer.write_sample(to, &sample).map_err(trim_error)?;
    }
    Ok(())
}

/// Onde começa o `moov` (o [`Mp4Writer`] grava ele no fim).
fn moov_offset(file: &mut File) -> Result<u64, AppError> {
    let size = file.metadata().map_err(trim_error)?.len();
    let mut at = 0u64;
    while at + 8 <= size {
        file.seek(SeekFrom::Start(at)).map_err(trim_error)?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8]).map_err(trim_error)?;
        let mut length = u64::from(u32::from_be_bytes(header[..4].try_into().unwrap()));
        if length == 1 {
            file.read_exact(&mut header[8..]).map_err(trim_error)?;
            length = u64::from_be_bytes(header[8..].try_into().unwrap());
        }
        if &header[4..8] == b"moov" {
            return Ok(at);
        }
        if length < 8 {
            break;
        }
        at += length;
    }
    Err(trim_error("o MP4 cortado ficou sem moov"))
}

/// Põe a lista de edição em cada trilha e a duração do trecho no filme. O `moov` está no fim,
/// então reescrevê-lo não mexe nos endereços das amostras.
fn add_edits(path: &Path, edits: &[(u32, Edit)], length_ms: u64) -> Result<(), AppError> {
    let mut moov: MoovBox = {
        let file = File::open(path).map_err(trim_error)?;
        let size = file.metadata().map_err(trim_error)?.len();
        Mp4Reader::read_header(BufReader::new(file), size)
            .map_err(trim_error)?
            .moov
    };
    moov.mvhd.duration = length_ms;
    for trak in &mut moov.traks {
        let Some((_, edit)) = edits.iter().find(|(id, _)| *id == trak.tkhd.track_id) else {
            continue;
        };
        trak.tkhd.duration = length_ms;
        let elst = trak
            .edts
            .get_or_insert_with(Default::default)
            .elst
            .get_or_insert_with(Default::default);
        elst.version = 0;
        elst.entries.clear();
        if edit.empty > 0 {
            elst.entries.push(Default::default());
            let entry = elst.entries.last_mut().unwrap();
            entry.segment_duration = edit.empty;
            entry.media_time = u64::from(u32::MAX);
            entry.media_rate = 1;
        }
        if edit.duration > 0 {
            elst.entries.push(Default::default());
            let entry = elst.entries.last_mut().unwrap();
            entry.segment_duration = edit.duration;
            entry.media_time = edit.media_time;
            entry.media_rate = 1;
        }
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(trim_error)?;
    let at = moov_offset(&mut file)?;
    file.set_len(at).map_err(trim_error)?;
    file.seek(SeekFrom::Start(at)).map_err(trim_error)?;
    let mut writer = BufWriter::new(file);
    moov.write_box(&mut writer).map_err(trim_error)?;
    writer.flush().map_err(trim_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::mux::{write_mp4, VideoFrame};
    use super::*;

    const SPS: [u8; 5] = [0x67, 0x64, 0x00, 0x1F, 0xAC];
    const PPS: [u8; 4] = [0x68, 0xEE, 0x3C, 0x80];

    fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter()
            .flat_map(|nal| [&[0, 0, 0, 1][..], nal].concat())
            .collect()
    }

    /// 20 s a 30 fps, keyframe a cada 4 s, com 20 s de áudio (48 kHz, 1024 por frame).
    fn draft(path: &Path) {
        let frames: Vec<VideoFrame> = (0..600)
            .map(|n: i64| {
                let keyframe = n % 120 == 0;
                let data = if keyframe {
                    annex_b(&[&SPS, &PPS, &[0x65, n as u8, (n >> 8) as u8]])
                } else {
                    annex_b(&[&[0x41, n as u8, (n >> 8) as u8]])
                };
                VideoFrame {
                    data,
                    timestamp_us: n * 100_000 / 3,
                    keyframe,
                }
            })
            .collect();
        let aac: Vec<Vec<u8>> = (0..938).map(|n: usize| vec![0x21, n as u8]).collect();
        write_mp4(path, &frames, 1280, 720, Some(&aac)).unwrap();
    }

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ashtar-trim-{}-{name}.mp4", std::process::id()))
    }

    fn open(path: &Path) -> Mp4Reader<BufReader<File>> {
        let file = File::open(path).unwrap();
        let size = file.metadata().unwrap().len();
        Mp4Reader::read_header(BufReader::new(file), size).unwrap()
    }

    #[test]
    fn the_cut_starts_at_the_keyframe_before_and_edits_to_the_exact_start() {
        let source = temp("fonte");
        draft(&source);
        let out = temp("corte");
        let file = File::open(&source).unwrap();
        let size = file.metadata().unwrap().len();
        let trimmed = trim(BufReader::new(file), size, 5_500, 12_000, &out).unwrap();
        assert_eq!(
            trimmed,
            Trimmed {
                width: 1280,
                height: 720,
                duration_ms: 6_500
            }
        );

        let mut reader = open(&out);
        assert_eq!(reader.duration().as_millis(), 6_500);
        let video = reader.tracks().get(&1).unwrap();
        // O keyframe de antes de 5,5 s é o de 4 s (frame 120); o último antes de 12 s é o 359.
        assert_eq!(video.sample_count(), 240);
        assert_eq!(video.sequence_parameter_set().unwrap(), SPS);
        let elst = video.trak.edts.as_ref().unwrap().elst.as_ref().unwrap();
        assert_eq!(elst.entries.len(), 1);
        assert_eq!(elst.entries[0].segment_duration, 6_500);
        // 1,5 s depois do keyframe, na escala do vídeo (90 kHz), com o arredondamento dos frames.
        let skip = elst.entries[0].media_time as i64;
        assert!((skip - 135_000).abs() < 100, "{skip}");
        let first = reader.read_sample(1, 1).unwrap().unwrap();
        assert!(first.is_sync);
        assert_eq!(&first.bytes[first.bytes.len() - 2..], &[120, 0]);

        let audio = reader.tracks().get(&2).unwrap();
        let elst = audio.trak.edts.as_ref().unwrap().elst.as_ref().unwrap();
        assert_eq!(elst.entries[0].segment_duration, 6_500);
        // O áudio começa perto dos 4 s (a amostra mais perto) e pula ~1,5 s.
        let skip = elst.entries[0].media_time as i64;
        assert!((skip - 72_000).abs() <= 1024, "{skip}");
        assert!(audio.sample_count() > 300);

        std::fs::remove_file(source).unwrap();
        std::fs::remove_file(out).unwrap();
    }

    #[test]
    fn a_cut_from_the_start_needs_no_skip() {
        let source = temp("inicio");
        draft(&source);
        let out = temp("inicio-corte");
        let file = File::open(&source).unwrap();
        let size = file.metadata().unwrap().len();
        let trimmed = trim(BufReader::new(file), size, 0, 60_000, &out).unwrap();
        // O fim passa do rascunho: fica no fim dele.
        assert!((trimmed.duration_ms - 20_000).abs() < 100, "{trimmed:?}");
        let reader = open(&out);
        let video = reader.tracks().get(&1).unwrap();
        assert_eq!(video.sample_count(), 600);
        let elst = video.trak.edts.as_ref().unwrap().elst.as_ref().unwrap();
        assert_eq!(elst.entries[0].media_time, 0);
        std::fs::remove_file(source).unwrap();
        std::fs::remove_file(out).unwrap();
    }

    #[test]
    fn a_cut_shorter_than_a_second_fails() {
        let source = temp("curto");
        draft(&source);
        let out = temp("curto-corte");
        let file = File::open(&source).unwrap();
        let size = file.metadata().unwrap().len();
        assert!(trim(BufReader::new(file), size, 3_000, 3_500, &out).is_err());
        std::fs::remove_file(source).unwrap();
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn a_track_that_starts_late_gets_an_empty_edit() {
        let timeline = Timeline {
            id: 2,
            timescale: 48_000,
            times: (0..100).map(|n| n * 1024).collect(),
            end: 100 * 1024,
            sync: vec![true; 100],
            shift: 48_000,
        };
        let (first, _, edit) = plan(&timeline, 0, 500, 1_000, 1_500).unwrap();
        assert_eq!(first, 0);
        assert_eq!(edit.empty, 500);
        assert_eq!(edit.media_time, 0);
        assert_eq!(edit.duration, 500);
    }
}
