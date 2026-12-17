//! As rotas dos clipes (ADR 0040). A regra fica em [`crate::clips`]; aqui ficam os eventos.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use ts_rs::TS;

use super::auth::CurrentUser;
use super::extract::ApiJson;
use crate::AppState;
use crate::clips::{self, Clip, ClipReady, ClipStorage, ClipUpload};
use crate::db::now;
use crate::error::ApiError;
use crate::identity::users;
use crate::realtime::ServerEvent;

#[derive(Debug, Deserialize, TS)]
#[ts(export, export_to = "index.ts")]
pub struct CreateClipRequest {
    /// De quem é a transmissão (o próprio id, para clipar a própria).
    pub streamer_id: String,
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
    let storage = storage(&state)?;
    let upload = clips::start_upload(&state.db, storage, &user, &id, now()).await?;
    notify(&state, &upload.clip);
    Ok(Json(upload))
}

/// `POST /api/clips/{id}/ready`: o MP4 chegou; a mensagem vai para o #clipes.
pub async fn ready(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    ApiJson(ready): ApiJson<ClipReady>,
) -> Result<Json<Clip>, ApiError> {
    let storage = storage(&state)?;
    let result = clips::finish(
        &state.db,
        storage,
        &state.send_limiter,
        &user,
        &id,
        ready,
        now(),
    )
    .await;
    let finished = match result {
        Ok(finished) => finished,
        Err(error) => {
            // A falha que já virou `failed` vai para quem clipou também.
            if let Ok(Some(clip)) = clips::find(&state.db, &id).await
                && clip.streamer_id == user.id
                && clip.status == clips::ClipStatus::Failed
            {
                notify(&state, &clip);
            }
            return Err(error);
        }
    };
    let event = ServerEvent::MessageCreated {
        message: finished.message,
    };
    super::messages::publish(&state, &finished.channel, &event).await?;
    notify(&state, &finished.clip);
    Ok(Json(finished.clip))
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
