//! As rotas dos clipes (ADR 0040). A regra fica em [`crate::clips`]; aqui ficam os eventos.

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;
use ts_rs::TS;

use super::auth::{CurrentStreamDevice, CurrentUser};
use super::extract::ApiJson;
use crate::AppState;
use crate::clips::{self, Clip, ClipReady, ClipStorage, ClipUpload};
use crate::db::now;
use crate::error::ApiError;
use crate::files::{self, FileKind, FileView, NewFile};
use crate::identity::users;
use crate::realtime::ServerEvent;

#[derive(Debug, Deserialize, TS)]
#[ts(export, export_to = "index.ts")]
pub struct CreateClipRequest {
    /// De quem é a transmissão (o próprio id, para clipar a própria).
    pub streamer_id: String,
    /// A tela de um aparelho dessa pessoa (ADR 0038), em vez da do computador.
    #[serde(default)]
    #[ts(optional)]
    pub device_id: Option<String>,
    #[ts(type = "number")]
    pub seconds: i64,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export, export_to = "index.ts")]
pub struct FailClipRequest {
    /// O que deu errado, para o aviso de quem clipou.
    pub reason: String,
}

fn storage(state: &AppState) -> Result<&ClipStorage, ApiError> {
    state.clips.as_deref().ok_or(ApiError::ClipsOff)
}

/// A pasta dos rascunhos (no servidor, nunca no R2). Sem ela, os clipes ficam desligados.
fn drafts(state: &AppState) -> Result<&ClipStorage, ApiError> {
    storage(state)?;
    state.clip_drafts.as_deref().ok_or(ApiError::ClipsOff)
}

/// Manda o `clip.updated` para quem clipou e para quem transmite.
pub fn notify(state: &AppState, clip: &Clip) {
    let mut to = vec![clip.clipper_id.clone()];
    if clip.streamer_id != clip.clipper_id {
        to.push(clip.streamer_id.clone());
    }
    state
        .hub
        .publish_to(&to, &ServerEvent::ClipUpdated { clip: clip.clone() });
}

/// Avisa o dono do espaço cheio, no máximo uma vez por dia.
async fn alert_full(state: &AppState) {
    let now = now();
    let last = state
        .clips_alerted_at
        .load(std::sync::atomic::Ordering::Relaxed);
    if now - last < 24 * 3600 {
        return;
    }
    let Ok(used) = clips::used_bytes(&state.db).await else {
        return;
    };
    if let Ok(Some(owner)) = users::find_owner(&state.db).await {
        state
            .clips_alerted_at
            .store(now, std::sync::atomic::Ordering::Relaxed);
        state.hub.publish_to(
            &[owner.id],
            &ServerEvent::ClipsFull {
                used_bytes: used,
                max_bytes: state.clips_space,
            },
        );
    }
}

/// `POST /api/clips`: 201 com o clipe `requested`, e o `clip.requested` para quem transmite.
pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    ApiJson(request): ApiJson<CreateClipRequest>,
) -> Result<(StatusCode, Json<Clip>), ApiError> {
    storage(&state)?;
    let result = clips::request(
        &state.db,
        &state.hub,
        clips::Request {
            actor: &user,
            streamer_id: &request.streamer_id,
            device_id: request.device_id.as_deref(),
            seconds: request.seconds,
            space: state.clips_space,
            now: now(),
        },
    )
    .await;
    let clip = match result {
        Ok(clip) => clip,
        Err(ApiError::ClipsFull) => {
            alert_full(&state).await;
            return Err(ApiError::ClipsFull);
        }
        Err(error) => return Err(error),
    };
    state.hub.publish_to(
        std::slice::from_ref(&clip.streamer_id),
        &ServerEvent::ClipRequested { clip: clip.clone() },
    );
    Ok((StatusCode::CREATED, Json(clip)))
}

/// `GET /api/clips/{id}`: o clipe, para quem clipou e para quem transmite.
pub async fn get(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Clip>, ApiError> {
    clips::find(&state.db, &id)
        .await?
        .filter(|clip| clip.clipper_id == user.id || clip.streamer_id == user.id)
        .map(Json)
        .ok_or_else(|| ApiError::NotFound("Esse clipe não existe.".into()))
}

/// `POST /api/clips/{id}/upload`: quem transmite pede o link do R2.
pub async fn upload(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<ClipUpload>, ApiError> {
    let drafts = drafts(&state)?;
    let upload = clips::start_upload(&state.db, drafts, &user, &id, now()).await?;
    notify(&state, &upload.clip);
    Ok(Json(upload))
}

/// `POST /api/clips/{id}/ready`: o rascunho chegou à pasta do servidor; quem clipou recebe o
/// `clip.updated` com o `draft` e abre o editor.
pub async fn ready(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    ApiJson(ready): ApiJson<ClipReady>,
) -> Result<Json<Clip>, ApiError> {
    draft_arrived(&state, &user, &id, ready).await
}

/// O fim do envio do rascunho, do app e do aparelho.
async fn draft_arrived(
    state: &AppState,
    user: &crate::identity::User,
    id: &str,
    ready: ClipReady,
) -> Result<Json<Clip>, ApiError> {
    let drafts = drafts(state)?;
    match clips::draft_ready(&state.db, drafts, user, id, ready, now()).await {
        Ok(clip) => {
            notify(state, &clip);
            Ok(Json(clip))
        }
        Err(error) => {
            // A falha que já virou `failed` vai para quem clipou também.
            if let Ok(Some(clip)) = clips::find(&state.db, id).await
                && clip.streamer_id == user.id
                && clip.status == clips::ClipStatus::Failed
            {
                notify(state, &clip);
            }
            Err(error)
        }
    }
}

/// `GET /api/clips/drafts`: os clipes de quem pede que ainda estão chegando ou esperam o editor.
pub async fn my_drafts(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Clip>>, ApiError> {
    drafts(&state)?;
    Ok(Json(clips::drafts_of(&state.db, &user).await?))
}

/// O link do rascunho, para o editor.
#[derive(Debug, Serialize, TS)]
#[ts(export, export_to = "index.ts")]
pub struct ClipDraftLink {
    pub url: String,
}

/// `GET /api/clips/{id}/draft`: o link do rascunho (vale 1 hora), só para quem clipou.
pub async fn draft(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<ClipDraftLink>, ApiError> {
    let drafts = drafts(&state)?;
    let url = clips::draft_link(&state.db, drafts, &user, &id).await?;
    Ok(Json(ClipDraftLink { url }))
}

/// `POST /api/clips/{id}/publish-upload`: quem clipou cortou o trecho e pede o link do R2.
pub async fn publish_upload(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<ClipUpload>, ApiError> {
    let storage = storage(&state)?;
    let result =
        clips::publish_upload(&state.db, storage, &user, &id, state.clips_space, now()).await;
    if matches!(result, Err(ApiError::ClipsFull)) {
        alert_full(&state).await;
    }
    let upload = result?;
    notify(&state, &upload.clip);
    Ok(Json(upload))
}

/// `POST /api/clips/{id}/publish`: o trecho chegou ao R2; a mensagem vai para o #clipes.
pub async fn publish(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<clips::PublishClipRequest>,
) -> Result<Json<Clip>, ApiError> {
    let storage = storage(&state)?;
    let drafts = drafts(&state)?;
    let finished = clips::publish(
        &state.db,
        storage,
        drafts,
        &state.send_limiter,
        &user,
        &id,
        request,
        now(),
    )
    .await?;
    let event = ServerEvent::MessageCreated {
        message: finished.message,
    };
    super::messages::publish(&state, &finished.channel, &event).await?;
    notify(&state, &finished.clip);
    Ok(Json(finished.clip))
}

/// `POST /api/clips/{id}/discard`: quem clipou descarta o rascunho.
pub async fn discard(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Clip>, ApiError> {
    let drafts = drafts(&state)?;
    let clip = clips::discard(&state.db, drafts, &user, &id, now()).await?;
    notify(&state, &clip);
    Ok(Json(clip))
}

/// `POST /api/clips/{id}/fail`: quem transmite não conseguiu; quem clipou recebe o motivo.
pub async fn fail(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<FailClipRequest>,
) -> Result<Json<Clip>, ApiError> {
    let clip = clips::fail(&state.db, &user, &id, &request.reason, now()).await?;
    notify(&state, &clip);
    Ok(Json(clip))
}

// ============================================================================
// O aparelho de transmissão (ADR 0038): o Transmissor grava os últimos minutos como o PC
// ============================================================================

/// `GET /api/stream-devices/self/clips`: os pedidos que esperam o aparelho. O Transmissor pergunta
/// a cada poucos segundos enquanto está no ar.
pub async fn device_pending(
    State(state): State<AppState>,
    current: CurrentStreamDevice,
) -> Result<Json<Vec<Clip>>, ApiError> {
    storage(&state)?;
    Ok(Json(
        clips::pending_for_device(&state.db, &current.owner, &current.device.id).await?,
    ))
}

/// `POST /api/stream-devices/self/clips/{id}/upload`: o link de envio, como o do app.
pub async fn device_upload(
    State(state): State<AppState>,
    current: CurrentStreamDevice,
    Path(id): Path<String>,
) -> Result<Json<ClipUpload>, ApiError> {
    let drafts = drafts(&state)?;
    clips::device_clip(&state.db, &current.owner, &current.device.id, &id).await?;
    let upload = clips::start_upload(&state.db, drafts, &current.owner, &id, now()).await?;
    notify(&state, &upload.clip);
    Ok(Json(upload))
}

/// A maior capa que o aparelho manda.
const COVER_MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct CoverQuery {
    pub width: Option<i64>,
    pub height: Option<i64>,
}

/// `POST /api/stream-devices/self/clips/{id}/cover`: a capa do clipe (um JPEG no corpo), que o app
/// envia como um anexo comum e o aparelho não tem como. Vira um anexo do dono, para o `ready`.
pub async fn device_cover(
    State(state): State<AppState>,
    current: CurrentStreamDevice,
    Path(id): Path<String>,
    query: Result<axum::extract::Query<CoverQuery>, axum::extract::rejection::QueryRejection>,
    body: Body,
) -> Result<(StatusCode, Json<FileView>), ApiError> {
    use futures_util::StreamExt;

    storage(&state)?;
    let clip = clips::device_clip(&state.db, &current.owner, &current.device.id, &id).await?;
    if clip.status != clips::ClipStatus::Uploading {
        return Err(ApiError::Conflict(
            "Esse clipe não espera mais o envio.".into(),
        ));
    }
    let dimension = |value: Option<i64>| value.filter(|v| (1..=8192).contains(v));
    let (width, height) = match query {
        Ok(axum::extract::Query(q)) => (dimension(q.width), dimension(q.height)),
        Err(_) => (None, None),
    };

    let file_id = uuid::Uuid::now_v7().to_string();
    let mut upload = state.files.put(&file_id).await?;
    let mut head: Vec<u8> = Vec::with_capacity(16);
    let mut size = 0u64;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| ApiError::InvalidRequest("O envio parou no meio.".into()))?;
        size += chunk.len() as u64;
        if size > COVER_MAX_BYTES {
            return Err(ApiError::FileTooLarge("2 MB"));
        }
        if head.len() < 16 {
            let take = (16 - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        upload.write(&chunk).await?;
    }
    if size == 0 || !files::signature_matches("image/jpeg", &head) {
        return Err(ApiError::InvalidRequest(
            "A capa precisa ser um JPEG.".into(),
        ));
    }
    upload.finish().await?;
    let record = NewFile {
        id: file_id.clone(),
        uploader_id: current.owner.id.clone(),
        kind: FileKind::Attachment,
        name: "capa-do-clipe.jpg".into(),
        mime: "image/jpeg".into(),
        size: size as i64,
        width,
        height,
        duration_ms: None,
        thumbnail_id: None,
        created_at: now(),
    };
    if let Err(error) = files::insert(&state.db, &record).await {
        let _ = state.files.delete(&file_id).await;
        return Err(error);
    }
    let saved = files::find(&state.db, &file_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Esse arquivo não existe.".into()))?;
    Ok((StatusCode::CREATED, Json(saved.view())))
}

/// `POST /api/stream-devices/self/clips/{id}/ready`: o MP4 do aparelho chegou.
pub async fn device_ready(
    State(state): State<AppState>,
    current: CurrentStreamDevice,
    Path(id): Path<String>,
    ApiJson(ready): ApiJson<ClipReady>,
) -> Result<Json<Clip>, ApiError> {
    clips::device_clip(&state.db, &current.owner, &current.device.id, &id).await?;
    draft_arrived(&state, &current.owner, &id, ready).await
}

/// `POST /api/stream-devices/self/clips/{id}/fail`: o aparelho não conseguiu.
pub async fn device_fail(
    State(state): State<AppState>,
    current: CurrentStreamDevice,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<FailClipRequest>,
) -> Result<Json<Clip>, ApiError> {
    clips::device_clip(&state.db, &current.owner, &current.device.id, &id).await?;
    let clip = clips::fail(&state.db, &current.owner, &id, &request.reason, now()).await?;
    notify(&state, &clip);
    Ok(Json(clip))
}

// ============================================================================
// Os clipes numa pasta, em desenvolvimento (`ClipStorage::Local`)
// ============================================================================

/// De quanto em quanto tempo o progresso do rascunho vai para quem clipou.
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

fn local_grant(
    state: &AppState,
    token: &str,
    upload: bool,
) -> Result<(clips::storage::Grant, std::path::PathBuf), ApiError> {
    let not_found = || ApiError::NotFound("Esse link não vale.".into());
    // O rascunho (sempre na pasta do servidor) e, em desenvolvimento, o clipe publicado.
    for storage in [state.clip_drafts.as_deref(), state.clips.as_deref()] {
        let Some(ClipStorage::Local(local)) = storage else {
            continue;
        };
        if let Some(grant) = local.find(token).filter(|grant| grant.upload == upload) {
            let path = local.path_of(&grant.key).ok_or_else(not_found)?;
            return Ok((grant, path));
        }
    }
    Err(not_found())
}

/// `PUT /api/clips/local/{token}`: o MP4 de quem transmite, no lugar do R2. Até 250 MB.
pub async fn local_put(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let (grant, path) = local_grant(&state, &token, true)?;
    // O rascunho chegando: quem clipou vê o progresso no editor (`clip.progress`).
    let total = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let watcher = match (clips::clip_of_draft(&grant.key), total) {
        (Some(id), Some(total)) => clips::find(&state.db, id)
            .await?
            .map(|clip| (clip.id, clip.clipper_id, total)),
        _ => None,
    };
    let mut last_progress = std::time::Instant::now();
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let partial = path.with_extension("part");
    let mut file = tokio::fs::File::create(&partial).await?;
    let mut size = 0u64;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(ApiError::InvalidRequest("O envio parou no meio.".into()));
        };
        size += chunk.len() as u64;
        if size > clips::MAX_BYTES {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(ApiError::FileTooLarge("250 MB"));
        }
        file.write_all(&chunk).await?;
        // A cada meio segundo e no último pedaço, para a barra chegar ao fim.
        if let Some((id, clipper, total)) = &watcher
            && (last_progress.elapsed() >= PROGRESS_EVERY || size >= *total)
        {
            last_progress = std::time::Instant::now();
            state.hub.publish_to(
                std::slice::from_ref(clipper),
                &ServerEvent::ClipProgress {
                    id: id.clone(),
                    received: size,
                    total: *total,
                },
            );
        }
    }
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&partial, &path).await?;
    Ok(StatusCode::OK)
}

/// `GET /api/clips/local/{token}`: o MP4, com `Range` (o `<video>` pula para o meio).
pub async fn local_get(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let (grant, path) = local_grant(&state, &token, false)?;
    let mut handle = tokio::fs::File::open(&path)
        .await
        .map_err(|_| ApiError::NotFound("Esse clipe não existe.".into()))?;
    let length = handle.metadata().await?.len();
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let range = match super::files::requested_range(range, length) {
        Ok(range) => range,
        Err(_) => return Ok(StatusCode::RANGE_NOT_SATISFIABLE.into_response()),
    };
    let mut response = match range {
        Some((start, end)) => {
            handle.seek(std::io::SeekFrom::Start(start)).await?;
            let part = handle.take(end - start + 1);
            let mut response = Body::from_stream(ReaderStream::new(part)).into_response();
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            let out = response.headers_mut();
            out.insert(header::CONTENT_LENGTH, HeaderValue::from(end - start + 1));
            if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{length}")) {
                out.insert(header::CONTENT_RANGE, value);
            }
            response
        }
        None => {
            let mut response = Body::from_stream(ReaderStream::new(handle)).into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_LENGTH, HeaderValue::from(length));
            response
        }
    };
    let out = response.headers_mut();
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Some(name) = &grant.download {
        out.insert(
            header::CONTENT_DISPOSITION,
            super::files::disposition(false, name),
        );
    }
    Ok(response)
}
