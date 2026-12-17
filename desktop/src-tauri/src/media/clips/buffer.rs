//! Os últimos minutos do vídeo da transmissão, em disco (decisão 4 do plano da v1.1).
//!
//! O H.264 que já sai do encoder para a LiveKit é guardado em pedaços: cada pedaço começa num
//! keyframe e vai até o próximo, num arquivo próprio. Os pedaços mais velhos que [`KEEP`] saem
//! da frente, e o arquivo é apagado quando ninguém mais o usa: um corte em andamento segura os
//! pedaços que está lendo (o [`Arc`] do [`SegmentFile`]) e o apagar fica para quando ele acaba.
//!
//! Na memória fica só o índice de cada frame (onde está no arquivo, o horário e se é keyframe).
//! Mudar o tamanho da imagem (outro preset) recomeça o buffer: um MP4 só tem um tamanho.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::media::encoded::EncodedFrame;

/// Quanto do vídeo fica guardado: o maior clipe (2 min) e uma folga para o pedaço do começo.
pub const KEEP: Duration = Duration::from_secs(120);

/// Um arquivo de pedaço, apagado quando o último dono o solta.
#[derive(Debug)]
pub struct SegmentFile {
    path: PathBuf,
}

impl SegmentFile {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SegmentFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Onde um frame está no arquivo do pedaço.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameIndex {
    pub offset: u64,
    pub len: u32,
    pub timestamp_us: i64,
    pub keyframe: bool,
}

struct Segment {
    file: Arc<SegmentFile>,
    /// Aberto só no pedaço atual; os de trás já foram fechados.
    writer: Option<BufWriter<File>>,
    written: u64,
    frames: Vec<FrameIndex>,
}

impl Segment {
    fn start_us(&self) -> i64 {
        self.frames
            .first()
            .map_or(i64::MAX, |frame| frame.timestamp_us)
    }
}

/// Um pedaço pronto para o corte: o arquivo (seguro enquanto o corte vive) e os frames dele.
#[derive(Debug, Clone)]
pub struct SegmentView {
    pub file: Arc<SegmentFile>,
    pub frames: Vec<FrameIndex>,
}

/// O que o corte leva do buffer: os pedaços e o tamanho da imagem.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub segments: Vec<SegmentView>,
    pub width: u32,
    pub height: u32,
}

impl Snapshot {
    /// O horário do último frame guardado.
    pub fn end_us(&self) -> Option<i64> {
        self.segments
            .iter()
            .rev()
            .find_map(|segment| segment.frames.last())
            .map(|frame| frame.timestamp_us)
    }

    /// Os frames dos últimos `seconds`, a partir do keyframe de antes do começo pedido (ou do
    /// primeiro guardado, se o buffer ainda não tem tudo).
    pub fn last(&self, seconds: u32) -> Vec<(Arc<SegmentFile>, FrameIndex)> {
        let Some(end) = self.end_us() else {
            return Vec::new();
        };
        let wanted = end - i64::from(seconds) * 1_000_000;
        let first = self
            .segments
            .iter()
            .rposition(|segment| {
                segment
                    .frames
                    .first()
                    .is_some_and(|frame| frame.timestamp_us <= wanted)
            })
            .unwrap_or(0);
        self.segments[first..]
            .iter()
            .flat_map(|segment| {
                segment
                    .frames
                    .iter()
                    .map(|frame| (segment.file.clone(), *frame))
            })
            .collect()
    }
}

/// Lê os bytes de cada frame, na ordem, abrindo cada arquivo uma vez.
pub fn read_frames(frames: &[(Arc<SegmentFile>, FrameIndex)]) -> std::io::Result<Vec<Vec<u8>>> {
    let mut out = Vec::with_capacity(frames.len());
    let mut open: Option<(*const SegmentFile, File)> = None;
    for (file, frame) in frames {
        let key = Arc::as_ptr(file);
        if open.as_ref().is_none_or(|(current, _)| *current != key) {
            open = Some((key, File::open(file.path())?));
        }
        let (_, reader) = open.as_mut().expect("aberto logo acima");
        reader.seek(SeekFrom::Start(frame.offset))?;
        let mut data = vec![0; frame.len as usize];
        reader.read_exact(&mut data)?;
        out.push(data);
    }
    Ok(out)
}

/// O buffer em disco. Um erro de escrita só desliga o buffer (a transmissão continua) e o corte
/// diz que não há vídeo guardado.
pub struct VideoBuffer {
    dir: PathBuf,
    keep_us: i64,
    segments: Vec<Segment>,
    size: Option<(u32, u32)>,
    next_name: u64,
    broken: bool,
}

impl VideoBuffer {
    /// `dir` é criada aqui e apagada no `Drop`.
    pub fn new(dir: PathBuf, keep: Duration) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            keep_us: keep.as_micros() as i64,
            segments: Vec::new(),
            size: None,
            next_name: 0,
            broken: false,
        })
    }

    pub fn push(&mut self, frame: &EncodedFrame) {
        if self.broken {
            return;
        }
        if let Err(error) = self.try_push(frame) {
            tracing::warn!(target: "media", %error, "o buffer dos clipes parou");
            self.segments.clear();
            self.broken = true;
        }
    }

    fn try_push(&mut self, frame: &EncodedFrame) -> std::io::Result<()> {
        let size = (frame.width, frame.height);
        if self.size != Some(size) {
            self.segments.clear();
            self.size = Some(size);
        }
        if frame.keyframe {
            self.start_segment()?;
        }
        // Até o primeiro keyframe não há de onde começar a decodificar.
        let Some(segment) = self.segments.last_mut() else {
            return Ok(());
        };
        let writer = segment.writer.as_mut().expect("o pedaço atual fica aberto");
        writer.write_all(&frame.data)?;
        segment.frames.push(FrameIndex {
            offset: segment.written,
            len: frame.data.len() as u32,
            timestamp_us: frame.timestamp_us,
            keyframe: frame.keyframe,
        });
        segment.written += frame.data.len() as u64;
        self.evict(frame.timestamp_us);
        Ok(())
    }

    fn start_segment(&mut self) -> std::io::Result<()> {
        if let Some(previous) = self.segments.last_mut() {
            if let Some(mut writer) = previous.writer.take() {
                writer.flush()?;
            }
        }
        let path = self.dir.join(format!("{:06}.h264", self.next_name));
        self.next_name += 1;
        let writer = BufWriter::new(File::create(&path)?);
        self.segments.push(Segment {
            file: Arc::new(SegmentFile { path }),
            writer: Some(writer),
            written: 0,
            frames: Vec::new(),
        });
        Ok(())
    }

    /// Tira da frente os pedaços que não fazem falta: sai o primeiro quando o segundo já começa
    /// antes do limite (o segundo sozinho cobre o tempo guardado).
    fn evict(&mut self, now_us: i64) {
        let limit = now_us - self.keep_us;
        while self.segments.len() > 1 && self.segments[1].start_us() <= limit {
            self.segments.remove(0);
        }
    }

    /// O que o corte usa. Grava o que está no buffer do arquivo atual antes.
    pub fn snapshot(&mut self) -> Snapshot {
        if let Some(writer) = self
            .segments
            .last_mut()
            .and_then(|segment| segment.writer.as_mut())
        {
            if let Err(error) = writer.flush() {
                tracing::warn!(target: "media", %error, "o buffer dos clipes não gravou");
            }
        }
        let (width, height) = self.size.unwrap_or((0, 0));
        Snapshot {
            segments: self
                .segments
                .iter()
                .map(|segment| SegmentView {
                    file: segment.file.clone(),
                    frames: segment.frames.clone(),
                })
                .collect(),
            width,
            height,
        }
    }

    /// Quantos segundos o buffer cobre hoje (o painel e os testes).
    pub fn covered(&self) -> Duration {
        let first = self.segments.first().map(Segment::start_us);
        let last = self
            .segments
            .iter()
            .rev()
            .find_map(|segment| segment.frames.last())
            .map(|frame| frame.timestamp_us);
        match (first, last) {
            (Some(first), Some(last)) if last >= first => {
                Duration::from_micros((last - first) as u64)
            }
            _ => Duration::ZERO,
        }
    }
}

impl Drop for VideoBuffer {
    fn drop(&mut self) {
        self.segments.clear();
        // Um corte em andamento ainda segura arquivos: a pasta só sai se estiver vazia, e o que
        // sobrar é limpo pela próxima transmissão ([`super::clean_old_dirs`]).
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ts_ms: i64, keyframe: bool, byte: u8) -> EncodedFrame {
        EncodedFrame {
            data: vec![byte; 10],
            keyframe,
            timestamp_us: ts_ms * 1000,
            width: 1280,
            height: 720,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ashtar-test-{name}-{}", std::process::id()))
    }

    #[test]
    fn nothing_is_kept_before_the_first_keyframe() {
        let mut buffer = VideoBuffer::new(temp_dir("nokey"), KEEP).unwrap();
        buffer.push(&frame(0, false, 1));
        buffer.push(&frame(16, false, 2));
        assert!(buffer.snapshot().segments.is_empty());
    }

    #[test]
    fn old_segments_leave_and_their_files_are_deleted() {
        let dir = temp_dir("evict");
        let mut buffer = VideoBuffer::new(dir.clone(), Duration::from_secs(10)).unwrap();
        // Um keyframe a cada 4 s, um frame por segundo.
        for second in 0..30 {
            buffer.push(&frame(second * 1000, second % 4 == 0, second as u8));
        }
        let snapshot = buffer.snapshot();
        // Ficou o pedaço que começa antes de 29 - 10 = 19 s (o de 16 s) e os seguintes.
        let starts: Vec<i64> = snapshot
            .segments
            .iter()
            .map(|segment| segment.frames[0].timestamp_us / 1_000_000)
            .collect();
        assert_eq!(starts, vec![16, 20, 24, 28]);
        let files = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, 4);
        assert!(buffer.covered() >= Duration::from_secs(10));
    }

    #[test]
    fn a_cut_holds_its_files_until_it_is_done() {
        let dir = temp_dir("pin");
        let mut buffer = VideoBuffer::new(dir.clone(), Duration::from_secs(4)).unwrap();
        for second in 0..4 {
            buffer.push(&frame(second * 1000, second % 2 == 0, 0));
        }
        let snapshot = buffer.snapshot();
        let held = snapshot.segments[0].file.path().to_path_buf();
        for second in 4..20 {
            buffer.push(&frame(second * 1000, second % 2 == 0, 0));
        }
        assert!(held.exists(), "o corte ainda usa o pedaço");
        drop(snapshot);
        assert!(!held.exists());
    }

    #[test]
    fn last_starts_at_the_keyframe_before_the_wanted_start() {
        let mut buffer = VideoBuffer::new(temp_dir("last"), KEEP).unwrap();
        for second in 0..20 {
            buffer.push(&frame(second * 1000, second % 4 == 0, second as u8));
        }
        let snapshot = buffer.snapshot();
        // Fim em 19 s; 5 s pedidos começam em 14 s, e o keyframe de antes é o de 12 s.
        let frames = snapshot.last(5);
        assert_eq!(frames[0].1.timestamp_us, 12_000_000);
        assert!(frames[0].1.keyframe);
        assert_eq!(frames.len(), 8);
        let data = read_frames(&frames).unwrap();
        assert_eq!(data[0], vec![12u8; 10]);
        assert_eq!(data[7], vec![19u8; 10]);
        // Pedir mais do que há devolve tudo desde o primeiro keyframe.
        assert_eq!(snapshot.last(120)[0].1.timestamp_us, 0);
    }

    #[test]
    fn a_new_size_starts_over() {
        let mut buffer = VideoBuffer::new(temp_dir("size"), KEEP).unwrap();
        buffer.push(&frame(0, true, 0));
        buffer.push(&frame(16, false, 0));
        let mut bigger = frame(33, false, 0);
        bigger.width = 1920;
        bigger.height = 1080;
        buffer.push(&bigger);
        assert!(buffer.snapshot().segments.is_empty());
        bigger.keyframe = true;
        buffer.push(&bigger);
        let snapshot = buffer.snapshot();
        assert_eq!((snapshot.width, snapshot.height), (1920, 1080));
        assert_eq!(snapshot.segments.len(), 1);
    }
}
