//! A escolha do que transmitir pelo portal do sistema (`org.freedesktop.portal.ScreenCast`).
//!
//! No Wayland o app não enxerga as janelas dos outros: quem mostra a lista é o compositor, num
//! diálogo dele, e o app só recebe a fonte escolhida, como um nó do PipeWire. Por isso não há
//! lista nem miniaturas no seletor do Linux: [`pick`] abre o diálogo e devolve a fonte.
//!
//! A sessão do portal vive enquanto a fonte é usada: fechá-la para a captura. Ela é fechada quando
//! a captura solta a fonte ([`release`]) ou quando a pessoa escolhe outra sem ter usado esta.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use futures_util::StreamExt;
use tauri::async_runtime;

use crate::error::AppError;
use crate::media::sources::{CaptureSource, SourceRef};

/// Uma fonte escolhida, com a sessão do portal que a mantém aberta.
struct Cast {
    proxy: Arc<Screencast>,
    session: Arc<Session<Screencast>>,
    node: u32,
    /// O compositor encerrou a sessão (a janela fechou, ou a pessoa parou pelo sistema).
    closed: Arc<AtomicBool>,
    in_use: bool,
}

static CASTS: Mutex<Option<HashMap<u64, Cast>>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn casts() -> MutexGuard<'static, Option<HashMap<u64, Cast>>> {
    CASTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn portal_error(error: &ashpd::Error) -> AppError {
    AppError::VideoCapture(format!(
        "o portal de captura do sistema não respondeu ({error}). Confira se o xdg-desktop-portal \
         do seu compositor está instalado e rodando"
    ))
}

/// Abre o diálogo do sistema e devolve a fonte escolhida. `None`: a pessoa cancelou.
pub async fn pick(cursor: bool) -> Result<Option<CaptureSource>, AppError> {
    close_unused();
    match open_dialog(cursor).await {
        Ok(source) => Ok(Some(source)),
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => Ok(None),
        Err(error) => Err(portal_error(&error)),
    }
}

async fn open_dialog(cursor: bool) -> Result<CaptureSource, ashpd::Error> {
    crate::desktop_entry::register_portal().await;
    let proxy = Screencast::new().await?;
    let session = proxy.create_session(Default::default()).await?;
    let wanted = SourceType::MONITOR | SourceType::WINDOW;
    let sources = match proxy.available_source_types().await {
        Ok(available) if !(available & wanted).is_empty() => available & wanted,
        _ => wanted,
    };
    // O cursor já vem desenhado na imagem; quem não o quer escolhe antes de abrir o diálogo.
    let mode = if cursor {
        CursorMode::EMBEDDED
    } else {
        CursorMode::HIDDEN
    };
    let cursor_mode = proxy
        .available_cursor_modes()
        .await
        .is_ok_and(|available| available.contains(mode))
        .then_some(mode);
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_sources(sources)
                .set_multiple(false)
                .set_cursor_mode(cursor_mode)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await?
        .response()?;
    let started = proxy
        .start(&session, None, Default::default())
        .await?
        .response();
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            let _ = session.close().await;
            return Err(error);
        }
    };
    let Some(stream) = started.streams().first() else {
        let _ = session.close().await;
        return Err(ashpd::Error::NoResponse);
    };

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    // Sem o tipo (portais antigos), o melhor palpite é a tela, que não promete "só esta janela".
    let window = stream.source_type() == Some(SourceType::WINDOW);
    let source = CaptureSource {
        source: if window {
            SourceRef::Window(id)
        } else {
            SourceRef::Monitor(id)
        },
        title: if window { "Janela" } else { "Tela" }.to_owned(),
        process_id: None,
        icon: None,
        monitor: None,
        minimized: false,
    };
    let session = Arc::new(session);
    let closed = Arc::new(AtomicBool::new(false));
    watch_closed(&session, &closed);
    casts().get_or_insert_with(HashMap::new).insert(
        id,
        Cast {
            node: stream.pipe_wire_node_id(),
            proxy: Arc::new(proxy),
            session,
            closed,
            in_use: false,
        },
    );
    tracing::info!(target: "media", id, janela = window, "fonte escolhida no portal");
    Ok(source)
}

/// Marca `closed` quando o compositor encerra a sessão.
fn watch_closed(session: &Arc<Session<Screencast>>, closed: &Arc<AtomicBool>) {
    let (session, closed) = (Arc::clone(session), Arc::clone(closed));
    async_runtime::spawn(async move {
        let Ok(events) = session.receive_closed().await else {
            return;
        };
        if Box::pin(events).next().await.is_some() {
            closed.store(true, Ordering::Release);
        }
    });
}

/// O que a captura precisa para ler a fonte.
pub struct Remote {
    /// A conexão com o PipeWire, com acesso só a esta fonte.
    pub fd: OwnedFd,
    pub node: u32,
    pub closed: Arc<AtomicBool>,
}

/// Conecta na fonte `id`.
///
/// # Bloqueia
///
/// Até o portal responder. Só chamar fora do runtime (nas threads de captura).
pub fn open(id: u64) -> Result<Remote, AppError> {
    let (proxy, session, node, closed) = {
        let mut casts = casts();
        let cast = casts
            .as_mut()
            .and_then(|casts| casts.get_mut(&id))
            .filter(|cast| !cast.closed.load(Ordering::Acquire))
            .ok_or(AppError::SourceNotFound(id))?;
        cast.in_use = true;
        (
            Arc::clone(&cast.proxy),
            Arc::clone(&cast.session),
            cast.node,
            Arc::clone(&cast.closed),
        )
    };
    let fd = async_runtime::block_on(proxy.open_pipe_wire_remote(&session, Default::default()))
        .map_err(|error| portal_error(&error))?;
    Ok(Remote { fd, node, closed })
}

/// Solta a fonte `id`: a sessão do portal fecha, e o aviso de captura do sistema some.
pub fn release(id: u64) {
    let cast = casts().as_mut().and_then(|casts| casts.remove(&id));
    if let Some(cast) = cast {
        close(cast);
    }
}

/// Fecha as fontes escolhidas que nenhuma transmissão chegou a usar.
fn close_unused() {
    let unused: Vec<Cast> = casts().as_mut().map_or_else(Vec::new, |casts| {
        let ids: Vec<u64> = casts
            .iter()
            .filter(|(_, cast)| !cast.in_use)
            .map(|(id, _)| *id)
            .collect();
        ids.iter().filter_map(|id| casts.remove(id)).collect()
    });
    unused.into_iter().for_each(close);
}

fn close(cast: Cast) {
    async_runtime::spawn(async move {
        if let Err(error) = cast.session.close().await {
            tracing::debug!(target: "media", %error, "a sessão do portal já tinha fechado");
        }
    });
}
