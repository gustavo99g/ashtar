//! O que as peças do GStreamer daqui dividem: a inicialização, a criação dos elementos com um erro
//! que diz qual pacote falta, e a conversão de uma imagem para a memória.

use std::sync::OnceLock;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

use crate::error::AppError;

/// Quanto esperar a conversão de uma imagem.
const CONVERT_WAIT: Duration = Duration::from_secs(2);

/// Inicia o GStreamer no processo, uma vez.
pub fn init() -> Result<(), AppError> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    STARTED
        .get_or_init(|| gst::init().map_err(|error| error.to_string()))
        .clone()
        .map_err(|error| AppError::VideoCapture(format!("o GStreamer não abriu: {error}")))
}

/// O pacote do Arch que traz cada elemento usado aqui, para a mensagem de erro.
fn package_of(element: &str) -> &'static str {
    match element {
        "pipewiresrc" => "gst-plugin-pipewire",
        "vapostproc" | "vah264enc" | "vah264lpenc" => "gst-plugin-va",
        "h264parse" => "gst-plugins-bad",
        "avenc_aac" => "gst-libav",
        _ => "gst-plugins-base",
    }
}

pub fn has(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some()
}

pub fn make(element: &str) -> Result<gst::Element, AppError> {
    gst::ElementFactory::make(element).build().map_err(|_| {
        AppError::VideoCapture(format!(
            "falta o elemento {element} do GStreamer (no Arch, o pacote {})",
            package_of(element)
        ))
    })
}

pub fn failed(what: &'static str) -> impl Fn(gst::glib::BoolError) -> AppError {
    move |error| AppError::VideoCapture(format!("{what}: {error}"))
}

pub fn set_state(pipeline: &gst::Pipeline, state: gst::State) -> Result<(), AppError> {
    pipeline
        .set_state(state)
        .map(|_| ())
        .map_err(|error| AppError::VideoCapture(format!("o GStreamer não começou: {error}")))
}

/// O primeiro erro que apareceu na linha, se houve.
pub fn bus_error(pipeline: &gst::Pipeline) -> Option<String> {
    let message = pipeline
        .bus()?
        .pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])?;
    Some(match message.view() {
        gst::MessageView::Error(error) => format!(
            "{} ({})",
            error.error(),
            error
                .debug()
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or("")
        ),
        _ => "a linha acabou".to_owned(),
    })
}

/// Uma linha montada em ordem, dentro de um pipeline novo.
pub fn line(elements: &[&gst::Element]) -> Result<gst::Pipeline, AppError> {
    let pipeline = gst::Pipeline::new();
    pipeline
        .add_many(elements.iter().copied())
        .map_err(failed("montar a linha"))?;
    gst::Element::link_many(elements.iter().copied()).map_err(failed("ligar a linha"))?;
    Ok(pipeline)
}

pub fn caps_filter(caps: &gst::Caps) -> Result<gst::Element, AppError> {
    let filter = make("capsfilter")?;
    filter.set_property("caps", caps);
    Ok(filter)
}

/// A entrada de uma linha: recebe as imagens já com o horário, sem fila (a mais antiga cai).
pub fn app_src() -> gst_app::AppSrc {
    let src = gst_app::AppSrc::builder()
        .format(gst::Format::Time)
        .is_live(true)
        .max_buffers(4)
        .build();
    src.set_property("block", false);
    src
}

/// A saída de uma linha: entrega na hora, sem esperar o relógio.
pub fn app_sink(max_buffers: u32, drop: bool) -> gst_app::AppSink {
    gst_app::AppSink::builder()
        .sync(false)
        .max_buffers(max_buffers)
        .drop(drop)
        .build()
}

/// O tamanho da imagem de uma amostra.
pub fn size_of(sample: &gst::Sample) -> Option<(u32, u32)> {
    let structure = sample.caps()?.structure(0)?;
    let width = structure.get::<i32>("width").ok()?;
    let height = structure.get::<i32>("height").ok()?;
    Some((width.max(0) as u32, height.max(0) as u32))
}

/// Se a amostra está na memória da placa (DMA-BUF), e não na do processador.
pub fn on_gpu(caps: &gst::CapsRef) -> bool {
    caps.features(0)
        .is_some_and(|features| features.contains("memory:DMABuf"))
}

/// Converte e redimensiona uma imagem para a memória, com bordas pretas quando a proporção muda.
/// Uma imagem que está na placa passa pelo VA-API; a que está na memória, pelo processador.
pub struct Converter {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    sink: gst_app::AppSink,
    gpu: bool,
    size: (u32, u32),
    pushed: u64,
}

impl Converter {
    pub fn new(
        gpu: bool,
        format: gst_video::VideoFormat,
        size: (u32, u32),
    ) -> Result<Self, AppError> {
        let src = app_src();
        let convert = make(if gpu {
            "vapostproc"
        } else {
            "videoconvertscale"
        })?;
        convert.set_property("add-borders", true);
        let filter = caps_filter(
            &gst::Caps::builder("video/x-raw")
                .field("format", format.to_str())
                .field("width", size.0 as i32)
                .field("height", size.1 as i32)
                .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                .build(),
        )?;
        let sink = app_sink(1, false);
        let pipeline = line(&[src.upcast_ref(), &convert, &filter, sink.upcast_ref()])?;
        set_state(&pipeline, gst::State::Playing)?;
        Ok(Self {
            pipeline,
            src,
            sink,
            gpu,
            size,
            pushed: 0,
        })
    }

    /// Se serve para `sample` neste tamanho.
    pub fn fits(&self, sample: &gst::Sample, size: (u32, u32)) -> bool {
        self.size == size && sample.caps().is_some_and(|caps| on_gpu(caps) == self.gpu)
    }

    /// A imagem convertida, sem sobra no fim das linhas, um plano depois do outro.
    ///
    /// # Bloqueia
    ///
    /// Até a conversão acabar.
    pub fn convert(&mut self, sample: &gst::Sample) -> Result<Vec<u8>, AppError> {
        self.pushed += 1;
        let time = gst::ClockTime::from_mseconds(self.pushed);
        push(&self.src, sample, time, None)?;
        let out = self
            .sink
            .try_pull_sample(gst::ClockTime::from_mseconds(
                CONVERT_WAIT.as_millis() as u64
            ))
            .ok_or_else(|| {
                AppError::VideoCapture(format!(
                    "a imagem não foi convertida: {}",
                    bus_error(&self.pipeline).unwrap_or_else(|| "sem resposta".into())
                ))
            })?;
        tight(&out)
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Põe `sample` na linha com o horário `time`. `fps` vai para os caps, para o encoder orçar.
pub fn push(
    src: &gst_app::AppSrc,
    sample: &gst::Sample,
    time: gst::ClockTime,
    fps: Option<u32>,
) -> Result<(), AppError> {
    let (Some(buffer), Some(caps)) = (sample.buffer_owned(), sample.caps_owned()) else {
        return Err(AppError::VideoCapture("a imagem veio vazia".into()));
    };
    let mut caps = caps;
    if let Some(fps) = fps {
        caps.make_mut()
            .set("framerate", gst::Fraction::new(fps as i32, 1));
    }
    if src.caps().as_ref() != Some(&caps) {
        src.set_caps(Some(&caps));
    }
    // Uma cópia rasa: a memória é a mesma, só o horário é outro.
    let mut buffer = buffer.copy();
    {
        let buffer = buffer.make_mut();
        buffer.set_pts(time);
        buffer.set_dts(gst::ClockTime::NONE);
        buffer.set_duration(gst::ClockTime::NONE);
    }
    src.push_buffer(buffer)
        .map(|_| ())
        .map_err(|error| AppError::VideoCapture(format!("a imagem não entrou: {error}")))
}

/// Os planos de uma imagem na memória, sem sobra no fim das linhas.
fn tight(sample: &gst::Sample) -> Result<Vec<u8>, AppError> {
    let bad = || AppError::VideoCapture("a imagem convertida não abriu".into());
    let info =
        gst_video::VideoInfo::from_caps(sample.caps().ok_or_else(bad)?).map_err(|_| bad())?;
    let buffer = sample.buffer().ok_or_else(bad)?;
    let frame =
        gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).map_err(|_| bad())?;
    let mut out = Vec::with_capacity(info.size());
    for plane in 0..frame.n_planes() {
        let data = frame.plane_data(plane).map_err(|_| bad())?;
        let stride = frame.plane_stride()[plane as usize] as usize;
        // No NV12 o plano da cor tem dois componentes: as medidas vêm do primeiro dele.
        let component = (plane as u8).min(info.n_components() as u8 - 1);
        let row = info.comp_width(component) as usize * info.comp_pstride(component) as usize;
        for line in data
            .chunks(stride)
            .take(info.comp_height(component) as usize)
        {
            out.extend_from_slice(line.get(..row).ok_or_else(bad)?);
        }
    }
    Ok(out)
}
