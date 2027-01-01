//! A captura de uma fonte escolhida no portal: o `pipewiresrc` do GStreamer recebe as imagens do
//! compositor, e aqui fica guardada só a mais nova, como na captura do Windows (`wgc.rs`).
//!
//! As imagens vêm de preferência na memória da placa (DMA-BUF), que o encoder lê sem copiar. As
//! miniaturas do painel, o print e a capa do clipe leem da mesma captura ([`shared`]): o portal
//! entrega a fonte uma vez só, e abrir outra pediria o diálogo de novo.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use super::{gst_util, portal};
use crate::error::AppError;
use crate::media::sources::SourceRef;

/// Quanto esperar a primeira imagem do compositor.
const FIRST_FRAME: Duration = Duration::from_secs(5);

/// A imagem mais nova da fonte.
#[derive(Clone)]
pub struct Frame {
    pub sample: gst::Sample,
    pub arrived: Instant,
    /// Sobe a cada imagem: quem lê sabe se já viu esta.
    pub number: u64,
}

/// O que a captura divide com quem lê as imagens.
#[derive(Default)]
pub struct Shared {
    latest: Mutex<Option<Frame>>,
    arrived: Condvar,
    count: AtomicU64,
    ended: AtomicBool,
}

impl Shared {
    fn put(&self, sample: gst::Sample) {
        let number = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        let frame = Frame {
            sample,
            arrived: Instant::now(),
            number,
        };
        // A imagem antiga é solta fora do lock: devolvê-la ao PipeWire pode demorar.
        let old = self
            .latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(frame);
        self.arrived.notify_all();
        drop(old);
    }

    pub fn latest(&self) -> Option<Frame> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Espera a primeira imagem, até `limit`.
    fn wait_first(&self, limit: Duration) -> Option<Frame> {
        let guard = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = self
            .arrived
            .wait_timeout_while(guard, limit, |latest| {
                latest.is_none() && !self.ended.load(Ordering::Acquire)
            })
            .unwrap_or_else(PoisonError::into_inner);
        guard.clone()
    }
}

/// As capturas abertas, pelo id da fonte.
static OPEN: Mutex<Option<HashMap<u64, Weak<Shared>>>> = Mutex::new(None);

fn id_of(source: SourceRef) -> u64 {
    match source {
        SourceRef::Window(id) | SourceRef::Monitor(id) => id,
    }
}

/// As imagens da captura aberta de `source`, se ela está no ar.
pub fn shared(source: SourceRef) -> Option<Arc<Shared>> {
    OPEN.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&id_of(source))?
        .upgrade()
}

pub struct Capture {
    id: u64,
    pipeline: gst::Pipeline,
    shared: Arc<Shared>,
    /// A sessão do portal fechou.
    closed: Arc<AtomicBool>,
    /// O `pipewiresrc` usa uma cópia dele; fica aberto enquanto a captura vive.
    _fd: Option<OwnedFd>,
    seen: u64,
    size: (u32, u32),
}

impl Capture {
    /// Abre `source` e espera a primeira imagem. Com `gpu`, aceita as imagens na memória da placa.
    ///
    /// # Bloqueia
    ///
    /// Até a primeira imagem chegar.
    pub fn new(source: SourceRef, gpu: bool) -> Result<Self, AppError> {
        gst_util::init()?;
        let id = id_of(source);
        let opened = match Self::open(id, gpu) {
            // Um DMA-BUF que o driver recusa não derruba a captura: a memória comum sempre
            // funciona, só custa uma cópia.
            Err(error) if gpu && !matches!(error, AppError::SourceNotFound(_)) => {
                tracing::warn!(target: "media", %error, "a captura na placa não abriu; tenta pela memória");
                Self::open(id, false)
            }
            opened => opened,
        };
        if opened.is_err() {
            portal::release(id);
        }
        opened
    }

    fn open(id: u64, gpu: bool) -> Result<Self, AppError> {
        let remote = portal::open(id)?;
        let src = gst_util::make("pipewiresrc")?;
        src.set_property("fd", remote.fd.as_raw_fd());
        src.set_property("path", remote.node.to_string());
        // Uma imagem fica guardada aqui e outra no encoder: sem folga, o compositor fica sem onde
        // desenhar a próxima.
        src.set_property("min-buffers", 4i32);
        Self::start(id, &src, gpu, remote.closed, Some(remote.fd))
    }

    /// Uma captura de mentira, com o padrão de teste do GStreamer: para os testes sem compositor.
    #[cfg(test)]
    pub fn fake(id: u64, size: (u32, u32), images: i32) -> Result<Self, AppError> {
        gst_util::init()?;
        let bin = gst::parse::bin_from_description(
            &format!(
                "videotestsrc is-live=true num-buffers={images} ! \
                 capsfilter caps=video/x-raw,format=BGRx,width={},height={},framerate=30/1",
                size.0, size.1
            ),
            true,
        )
        .map_err(|error| AppError::Internal(error.to_string()))?;
        Self::start(id, bin.upcast_ref(), false, Arc::default(), None)
    }

    fn start(
        id: u64,
        src: &gst::Element,
        gpu: bool,
        closed: Arc<AtomicBool>,
        fd: Option<OwnedFd>,
    ) -> Result<Self, AppError> {
        let sink = gst_util::app_sink(1, true);
        sink.set_caps(Some(&accepted_caps(gpu)));
        let shared = Arc::new(Shared::default());
        let frames = Arc::clone(&shared);
        let end = Arc::clone(&shared);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    frames.put(sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                .eos(move |_| {
                    end.ended.store(true, Ordering::Release);
                    end.arrived.notify_all();
                })
                .build(),
        );
        let pipeline = gst_util::line(&[src, sink.upcast_ref()])?;
        let first = gst_util::set_state(&pipeline, gst::State::Playing).and_then(|()| {
            let first = shared.wait_first(FIRST_FRAME).ok_or_else(|| {
                AppError::VideoCapture(format!(
                    "o compositor não mandou nenhuma imagem: {}",
                    gst_util::bus_error(&pipeline).unwrap_or_else(|| "sem resposta".into())
                ))
            })?;
            gst_util::size_of(&first.sample)
                .map(|size| (first, size))
                .ok_or_else(|| AppError::VideoCapture("a imagem veio sem tamanho".into()))
        });
        let (first, size) = match first {
            Ok(first) => first,
            Err(error) => {
                let _ = pipeline.set_state(gst::State::Null);
                return Err(error);
            }
        };
        let capture = Self {
            id,
            pipeline,
            shared,
            closed,
            _fd: fd,
            seen: 0,
            size,
        };
        tracing::info!(
            target: "media",
            tamanho = %format!("{}x{}", capture.size.0, capture.size.1),
            na_placa = first.sample.caps().is_some_and(gst_util::on_gpu),
            "a captura começou"
        );
        OPEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(id, Arc::downgrade(&capture.shared));
        Ok(capture)
    }

    /// O tamanho da última imagem que chegou.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// A imagem mais nova, se ainda não foi entregue por aqui.
    pub fn next(&mut self) -> Option<Frame> {
        let frame = self
            .shared
            .latest()
            .filter(|frame| frame.number != self.seen)?;
        self.seen = frame.number;
        if let Some(size) = gst_util::size_of(&frame.sample) {
            self.size = size;
        }
        Some(frame)
    }

    /// A última imagem, mesmo já entregue: para reenviar com a tela parada.
    pub fn last(&self) -> Option<Frame> {
        self.shared.latest()
    }

    /// A fonte acabou: a janela fechou, ou a pessoa parou pelo sistema.
    pub fn is_closed(&self) -> bool {
        if self.closed.load(Ordering::Acquire) || self.shared.ended.load(Ordering::Acquire) {
            return true;
        }
        match gst_util::bus_error(&self.pipeline) {
            Some(error) => {
                tracing::warn!(target: "media", %error, "a captura parou");
                true
            }
            None => false,
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(open) = OPEN.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            open.remove(&self.id);
        }
        portal::release(self.id);
    }
}

/// Os formatos pedidos ao compositor: com a placa, os DMA-BUF que o VA-API dela sabe ler; e sempre
/// a memória comum, que todo compositor sabe entregar.
fn accepted_caps(gpu: bool) -> gst::Caps {
    let mut caps = gst::Caps::new_empty();
    if gpu {
        if let Some(factory) = gst::ElementFactory::find("vapostproc") {
            for template in factory.static_pad_templates() {
                if template.direction() != gst::PadDirection::Sink {
                    continue;
                }
                for (structure, features) in template.caps().iter_with_features() {
                    if features.contains("memory:DMABuf") {
                        caps.make_mut()
                            .append_structure_full(structure.to_owned(), Some(features.to_owned()));
                    }
                }
            }
        }
    }
    caps.merge(
        gst::Caps::builder("video/x-raw")
            .field(
                "format",
                gst::List::new(["BGRx", "BGRA", "RGBx", "RGBA", "NV12"]),
            )
            .build(),
    );
    caps
}
