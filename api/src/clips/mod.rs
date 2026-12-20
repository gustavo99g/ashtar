//! Os clipes das transmissões (ADR 0040, v1.1).
//!
//! Quem assiste pede o clipe ([`request`]); quem transmite recebe o `clip.requested`, corta os
//! últimos segundos no próprio PC, pede o link de envio ([`start_upload`]), manda o MP4 direto para
//! o R2 e confirma ([`finish`]), ou conta o que deu errado ([`fail`]). Pronto, o clipe vira uma
//! mensagem de quem clipou no #clipes, com o vídeo anexado como um arquivo do tipo `clip`.
//!
//! Os bytes nunca passam pela API: ela só assina os links do R2 ([`storage`]).

pub mod storage;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;
use uuid::Uuid;

pub use storage::ClipStorage;

use crate::calls;
use crate::chat::access::{self, Readable};
use crate::chat::messages::{self, Message};
use crate::error::ApiError;
use crate::files::{self, FileKind, NewFile};
use crate::identity::User;
use crate::identity::permissions::{self, Permission};
use crate::identity::users;
use crate::limiter::SendLimiter;
use crate::realtime::Hub;

/// O canal dos clipes: criado pela migração `0021`, com o id fixo.
pub const CHANNEL_ID: &str = "clipes";
/// A menor e a maior duração de um clipe, em segundos.
pub const MIN_SECONDS: i64 = 5;
pub const MAX_SECONDS: i64 = 120;
/// O maior clipe, em bytes: 2 min a 10 Mbps (o teto da trilha) dão uns 150 MB.
pub const MAX_BYTES: u64 = 250 * 1024 * 1024;
/// O teto do espaço de todos os clipes, sem o `CLIPS_MAX_BYTES`: 9 GB, para sobrar do plano
/// gratuito do R2 (10 GB) para o backup.
pub const DEFAULT_SPACE: u64 = 9 * 1024 * 1024 * 1024;
/// Quantos clipes uma pessoa pede numa hora.
pub const PER_HOUR: i64 = 20;
/// Quanto quem transmite tem para começar a enviar, depois do pedido.
pub const ANSWER_SECS: i64 = 30;
/// Quanto o envio pode durar, do link ao `ready`.
pub const UPLOAD_SECS: i64 = 10 * 60;
/// Quanto vale o link de envio.
pub const UPLOAD_LINK: Duration = Duration::from_secs(15 * 60);
/// Quanto vale o link de leitura (o mesmo do link curto do vídeo, ADR 0031).
pub const READ_LINK: Duration = Duration::from_secs(10 * 60);
/// De quanto em quanto tempo a API confere os prazos.
pub const WATCH_EVERY: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "TEXT", rename_all = "snake_case")]
#[ts(export, export_to = "index.ts")]
pub enum ClipStatus {
    /// Pedido; esperando quem transmite cortar e começar a enviar.
    Requested,
    /// Quem transmite está enviando para o R2.
    Uploading,
    /// No #clipes.
    Ready,
    /// Não deu: o motivo está no `reason`.
    Failed,
}

/// Um clipe, como o app vê.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, sqlx::FromRow)]
#[ts(export, export_to = "index.ts")]
pub struct Clip {
    pub id: String,
    pub clipper_id: String,
    pub streamer_id: String,
    #[ts(type = "number")]
    pub seconds: i64,
    pub status: ClipStatus,
    pub reason: Option<String>,
    /// A mensagem no #clipes, quando pronto.
    pub message_id: Option<String>,
    /// O aparelho de transmissão (ADR 0038) cuja tela foi clipada; `null` é a tela do computador
    /// de quem transmite. O clipe de um aparelho é ele quem corta e envia, não o app.
    pub device_id: Option<String>,
    #[ts(type = "number")]
    pub requested_at: i64,
}

impl Clip {
    /// O canal em que o clipe aparece.
    pub fn channel_id(&self) -> &'static str {
        CHANNEL_ID
    }
}

/// O que só a API usa.
#[derive(Debug, Clone, sqlx::FromRow)]
struct ClipRow {
    #[sqlx(flatten)]
    clip: Clip,
    object_key: Option<String>,
}

/// O `SELECT` de um [`ClipRow`], com o resto da consulta.
macro_rules! select_clip {
    ($tail:literal) => {
        concat!(
            "SELECT id, clipper_id, streamer_id, seconds, status, reason, message_id, ",
            "device_id, requested_at, object_key FROM clips ",
            $tail
        )
    };
}

async fn find_row(db: &SqlitePool, id: &str) -> Result<Option<ClipRow>, ApiError> {
    Ok(sqlx::query_as(select_clip!("WHERE id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await?)
}

pub async fn find(db: &SqlitePool, id: &str) -> Result<Option<Clip>, ApiError> {
    Ok(find_row(db, id).await?.map(|row| row.clip))
}

fn not_found() -> ApiError {
    ApiError::NotFound("Esse clipe não existe.".into())
}

/// O nome do objeto de um clipe no bucket.
pub fn object_key(id: &str) -> String {
    format!("clips/{id}.mp4")
}

/// O nome do arquivo do clipe, para o chat e o "Baixar": `clipe-juju.mp4`.
pub fn file_name(streamer: &User) -> String {
    let nick: String = streamer
        .nick
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if nick.is_empty() {
        "clipe.mp4".into()
    } else {
        format!("clipe-{nick}.mp4")
    }
}

/// Onde `user_id` está agora: a sala de voz ou a ligação atendida.
async fn place_of(db: &SqlitePool, hub: &Hub, user_id: &str) -> Result<Option<String>, ApiError> {
    if let Some(room) = hub.room_of(user_id) {
        return Ok(Some(room));
    }
    Ok(calls::current_for(db, user_id)
        .await?
        .filter(|call| call.answered_at.is_some())
        .map(|call| call.channel_id))
}

/// A pasta dos clipes sem o R2: `CLIPS_DIR`, ou, num build de desenvolvimento, `clips-dev/` na
/// pasta dos dados (fora do git). Num build de produção sem `CLIPS_DIR`, `None`: desligados.
pub fn local_dir(data_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    match std::env::var("CLIPS_DIR") {
        Ok(dir) if !dir.trim().is_empty() => Some(dir.trim().into()),
        _ if cfg!(debug_assertions) => Some(data_dir.join("clips-dev")),
        _ => None,
    }
}

/// O teto do espaço dos clipes: o `CLIPS_MAX_BYTES` ou [`DEFAULT_SPACE`].
pub fn space_from_env() -> u64 {
    std::env::var("CLIPS_MAX_BYTES")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .filter(|&v| v > 0)
        .unwrap_or(DEFAULT_SPACE)
}

/// Quanto os clipes guardados ocupam no R2, em bytes.
pub async fn used_bytes(db: &SqlitePool) -> Result<u64, ApiError> {
    let used: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(size), 0) FROM clips
         WHERE status = 'ready' AND removed_at IS NULL",
    )
    .fetch_one(db)
    .await?;
    Ok(used.max(0) as u64)
}

/// O #clipes aberto, como `user` o lê; arquivado ou sem acesso, o motivo.
async fn clips_channel(db: &SqlitePool, user: &User) -> Result<Readable, ApiError> {
    access::readable(db, user, CHANNEL_ID).await.map_err(|_| {
        ApiError::Conflict("O canal de clipes foi arquivado ou você não tem acesso a ele.".into())
    })
}

/// O pedido de quem clipa (decisão 8 do plano da v1.1).
pub struct Request<'a> {
    pub actor: &'a User,
    pub streamer_id: &'a str,
    /// A tela de um aparelho de `streamer_id`, em vez da do computador.
    pub device_id: Option<&'a str>,
    pub seconds: i64,
    /// O teto do espaço ([`space_from_env`]).
    pub space: u64,
    pub now: i64,
}

/// Grava o pedido de clipe e devolve o clipe `requested`. Quem chama manda o `clip.requested`
/// para quem transmite.
pub async fn request(db: &SqlitePool, hub: &Hub, request: Request<'_>) -> Result<Clip, ApiError> {
    let Request {
        actor,
        streamer_id,
        device_id,
        seconds,
        space,
        now,
    } = request;
    permissions::require_permission(db, actor, Permission::CreateClips).await?;
    if !(MIN_SECONDS..=MAX_SECONDS).contains(&seconds) {
        return Err(ApiError::InvalidRequest(format!(
            "Um clipe tem de {MIN_SECONDS} a {MAX_SECONDS} segundos."
        )));
    }
    let streamer = users::find_by_id(db, streamer_id)
        .await?
        .filter(User::is_active)
        .ok_or_else(|| ApiError::NotFound("Essa pessoa não está no grupo.".into()))?;
    if let Some(device_id) = device_id {
        let paired: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM stream_devices WHERE id = ? AND user_id = ?)",
        )
        .bind(device_id)
        .bind(&streamer.id)
        .fetch_one(db)
        .await?;
        if !paired {
            return Err(ApiError::NotFound(
                "Esse aparelho não transmite mais por essa pessoa.".into(),
            ));
        }
    }
    let room = if streamer.id == actor.id {
        place_of(db, hub, &actor.id).await?.unwrap_or_default()
    } else {
        let mine = place_of(db, hub, &actor.id).await?;
        let theirs = place_of(db, hub, &streamer.id).await?;
        match (mine, theirs) {
            (Some(mine), Some(theirs)) if mine == theirs => mine,
            _ => {
                return Err(ApiError::Conflict(
                    "Só dá para clipar a transmissão de quem está na mesma sala que você.".into(),
                ));
            }
        }
    };
    clips_channel(db, actor).await?;

    let open: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM clips
                        WHERE clipper_id = ? AND status IN ('requested', 'uploading'))",
    )
    .bind(&actor.id)
    .fetch_one(db)
    .await?;
    if open {
        return Err(ApiError::Conflict(
            "Seu clipe anterior ainda está sendo enviado. Espere ele chegar no #clipes.".into(),
        ));
    }
    let last_hour: i64 =
        sqlx::query_scalar("SELECT count(*) FROM clips WHERE clipper_id = ? AND requested_at > ?")
            .bind(&actor.id)
            .bind(now - 3600)
            .fetch_one(db)
            .await?;
    if last_hour >= PER_HOUR {
        return Err(ApiError::TooManyClips);
    }
    if used_bytes(db).await? >= space {
        return Err(ApiError::ClipsFull);
    }

    let id = Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO clips (id, clipper_id, streamer_id, device_id, room, seconds, status,
                            requested_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, 'requested', ?, ?)",
    )
    .bind(&id)
    .bind(&actor.id)
    .bind(&streamer.id)
    .bind(device_id)
    .bind(&room)
    .bind(seconds)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    find(db, &id).await?.ok_or_else(not_found)
}

/// O clipe `id` de quem transmite: outro não vê (`NotFound`).
async fn streamer_row(db: &SqlitePool, actor: &User, id: &str) -> Result<ClipRow, ApiError> {
    find_row(db, id)
        .await?
        .filter(|row| row.clip.streamer_id == actor.id)
        .ok_or_else(not_found)
}

/// Os pedidos que esperam o aparelho `device_id` de `owner` começar a enviar, do mais antigo ao
/// mais novo: o Transmissor pergunta enquanto está no ar (ele não tem o tempo real do app).
pub async fn pending_for_device(
    db: &SqlitePool,
    owner: &User,
    device_id: &str,
) -> Result<Vec<Clip>, ApiError> {
    let rows: Vec<ClipRow> = sqlx::query_as(select_clip!(
        "WHERE streamer_id = ? AND device_id = ? AND status = 'requested' ORDER BY requested_at, id"
    ))
    .bind(&owner.id)
    .bind(device_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|row| row.clip).collect())
}

/// O clipe `id`, se for da tela do aparelho `device_id` de `owner`; de outra tela, `NotFound`.
pub async fn device_clip(
    db: &SqlitePool,
    owner: &User,
    device_id: &str,
    id: &str,
) -> Result<Clip, ApiError> {
    find(db, id)
        .await?
        .filter(|clip| clip.streamer_id == owner.id && clip.device_id.as_deref() == Some(device_id))
        .ok_or_else(not_found)
}

/// O link de envio que [`start_upload`] devolve.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export, export_to = "index.ts")]
pub struct ClipUpload {
    pub clip: Clip,
    /// O `PUT` do MP4 vai para este endereço (o R2), sem o token da API.
    pub url: String,
    #[ts(type = "number")]
    pub max_bytes: u64,
}

/// Quem transmite cortou o clipe: o clipe passa a `uploading`, e ele recebe o link do R2. Pedir de
/// novo, no meio do envio, dá outro link (o anterior pode ter vencido).
pub async fn start_upload(
    db: &SqlitePool,
    storage: &ClipStorage,
    actor: &User,
    id: &str,
    now: i64,
) -> Result<ClipUpload, ApiError> {
    let row = streamer_row(db, actor, id).await?;
    if !matches!(
        row.clip.status,
        ClipStatus::Requested | ClipStatus::Uploading
    ) {
        return Err(ApiError::Conflict(
            "Esse clipe não espera mais o envio.".into(),
        ));
    }
    let key = object_key(id);
    sqlx::query(
        "UPDATE clips SET status = 'uploading', object_key = ?, updated_at = ?
         WHERE id = ? AND status IN ('requested', 'uploading')",
    )
    .bind(&key)
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    let clip = find(db, id).await?.ok_or_else(not_found)?;
    Ok(ClipUpload {
        clip,
        url: storage.upload_url(&key, UPLOAD_LINK),
        max_bytes: MAX_BYTES,
    })
}

/// O que quem transmite manda ao terminar o envio: as medidas do vídeo (a API não decodifica) e a
/// capa, enviada antes como um anexo comum.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export, export_to = "index.ts")]
pub struct ClipReady {
    #[ts(type = "number")]
    pub width: i64,
    #[ts(type = "number")]
    pub height: i64,
    #[ts(type = "number")]
    pub duration_ms: i64,
    #[serde(default)]
    #[ts(optional)]
    pub thumbnail: Option<String>,
}

/// O que [`finish`] devolve: o clipe pronto e a mensagem nova, que quem chama publica.
pub struct Finished {
    pub clip: Clip,
    pub channel: Readable,
    pub message: Message,
}

/// O MP4 chegou ao R2: confere o tamanho, grava o arquivo e cria a mensagem de quem clipou no
/// #clipes. Se algo da regra falhar aqui, o clipe vira `failed` com o motivo, e o erro volta.
pub async fn finish(
    db: &SqlitePool,
    storage: &ClipStorage,
    limiter: &SendLimiter,
    actor: &User,
    id: &str,
    ready: ClipReady,
    now: i64,
) -> Result<Finished, ApiError> {
    let row = streamer_row(db, actor, id).await?;
    if row.clip.status != ClipStatus::Uploading {
        return Err(ApiError::Conflict(
            "Esse clipe não espera mais o envio.".into(),
        ));
    }
    let key = row.object_key.clone().unwrap_or_else(|| object_key(id));
    let in_range = |v: i64, max: i64| (1..=max).contains(&v);
    if !in_range(ready.width, 8192)
        || !in_range(ready.height, 8192)
        || !in_range(ready.duration_ms, (MAX_SECONDS + 10) * 1000)
    {
        return Err(ApiError::InvalidRequest(
            "As medidas do clipe não estão no formato esperado.".into(),
        ));
    }
    let Some(size) = storage.size(&key).await? else {
        return Err(ApiError::InvalidRequest(
            "O clipe não chegou ao servidor. Tente de novo.".into(),
        ));
    };
    if size == 0 || size > MAX_BYTES {
        let reason = "O clipe ficou grande demais.";
        let _ = storage.delete(&key).await;
        mark_failed(db, id, reason, now).await?;
        return Err(ApiError::FileTooLarge("250 MB"));
    }
    if let Some(thumbnail) = &ready.thumbnail {
        let found = files::find(db, thumbnail).await?;
        let ok = found.is_some_and(|t| {
            t.uploader_id == actor.id
                && t.kind == FileKind::Attachment
                && t.mime.starts_with("image/")
                && t.used_at.is_none()
        });
        if !ok {
            return Err(ApiError::InvalidRequest("A capa do clipe não vale.".into()));
        }
    }

    let clipper = users::get_by_id(db, &row.clip.clipper_id).await?;
    let channel = match clips_channel(db, &clipper).await {
        Ok(channel) => channel,
        Err(error) => {
            mark_failed(db, id, &error.to_string(), now).await?;
            return Err(error);
        }
    };

    let file_id = Uuid::now_v7().to_string();
    files::insert(
        db,
        &NewFile {
            id: file_id.clone(),
            // O arquivo é de quem clipou: é ele quem aparece como autor da mensagem.
            uploader_id: clipper.id.clone(),
            kind: FileKind::Clip,
            name: file_name(actor),
            mime: "video/mp4".into(),
            size: size as i64,
            width: Some(ready.width),
            height: Some(ready.height),
            duration_ms: Some(ready.duration_ms),
            thumbnail_id: ready.thumbnail.clone(),
            created_at: now,
        },
    )
    .await?;
    sqlx::query("UPDATE clips SET file_id = ?, size = ?, updated_at = ? WHERE id = ?")
        .bind(&file_id)
        .bind(size as i64)
        .bind(now)
        .bind(id)
        .execute(db)
        .await?;

    let body = format!("Clipe da transmissão de @{}", actor.nick);
    let created = messages::create(
        db,
        limiter,
        &channel,
        &clipper,
        &format!("clip-{id}"),
        &body,
        None,
        std::slice::from_ref(&file_id),
        now,
    )
    .await;
    let (message, _) = match created {
        Ok(created) => created,
        Err(error) => {
            // O arquivo sem mensagem sai na limpeza de 24 horas, e o objeto do R2 com ele.
            mark_failed(db, id, &error.to_string(), now).await?;
            return Err(error);
        }
    };
    sqlx::query(
        "UPDATE clips SET status = 'ready', message_id = ?, reason = NULL, updated_at = ?
         WHERE id = ?",
    )
    .bind(&message.id)
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    let clip = find(db, id).await?.ok_or_else(not_found)?;
    Ok(Finished {
        clip,
        channel,
        message,
    })
}

async fn mark_failed(db: &SqlitePool, id: &str, reason: &str, now: i64) -> Result<(), ApiError> {
    let reason: String = reason.chars().take(200).collect();
    sqlx::query(
        "UPDATE clips SET status = 'failed', reason = ?, updated_at = ?
         WHERE id = ? AND status IN ('requested', 'uploading')",
    )
    .bind(reason)
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Quem transmite não conseguiu: sem buffer (a transmissão não guarda clipes), o corte falhou ou o
/// envio parou. O objeto que tiver chegado sai na limpeza.
pub async fn fail(
    db: &SqlitePool,
    actor: &User,
    id: &str,
    reason: &str,
    now: i64,
) -> Result<Clip, ApiError> {
    let row = streamer_row(db, actor, id).await?;
    if !matches!(
        row.clip.status,
        ClipStatus::Requested | ClipStatus::Uploading
    ) {
        return Ok(row.clip);
    }
    let reason = reason.trim();
    let reason = if reason.is_empty() {
        "Não deu para clipar a transmissão."
    } else {
        reason
    };
    mark_failed(db, id, reason, now).await?;
    find(db, id).await?.ok_or_else(not_found)
}

/// Os clipes que passaram do prazo (decisão 12): quem transmite não respondeu em
/// [`ANSWER_SECS`], ou o envio passou de [`UPLOAD_SECS`]. Viram `failed`; quem chama avisa.
pub async fn expire(db: &SqlitePool, now: i64) -> Result<Vec<Clip>, ApiError> {
    let late: Vec<ClipRow> = sqlx::query_as(select_clip!(
        "WHERE (status = 'requested' AND updated_at <= ?)
            OR (status = 'uploading' AND updated_at <= ?)"
    ))
    .bind(now - ANSWER_SECS)
    .bind(now - UPLOAD_SECS)
    .fetch_all(db)
    .await?;
    let mut expired = Vec::new();
    for row in late {
        let reason = match row.clip.status {
            ClipStatus::Requested if row.clip.device_id.is_some() => {
                "O aparelho não respondeu. O Transmissor precisa estar numa versão que clipa."
            }
            ClipStatus::Requested => {
                "A transmissão não respondeu. Quem transmite precisa estar numa versão que clipa \
                 e com a placa de vídeo codificando."
            }
            _ => "O envio do clipe demorou demais.",
        };
        mark_failed(db, &row.clip.id, reason, now).await?;
        if let Some(clip) = find(db, &row.clip.id).await? {
            expired.push(clip);
        }
    }
    Ok(expired)
}

/// A limpeza do R2 (decisão 15): o objeto do clipe que falhou e o do clipe cuja mensagem foi
/// apagada (o arquivo saiu do banco) saem do bucket. Devolve quantos saíram.
pub async fn sweep(db: &SqlitePool, storage: &ClipStorage, now: i64) -> Result<usize, ApiError> {
    let gone: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.id, c.object_key FROM clips c
         WHERE c.object_key IS NOT NULL AND c.removed_at IS NULL
           AND ((c.status = 'failed' AND c.updated_at <= ?)
             OR (c.status = 'ready' AND NOT EXISTS (SELECT 1 FROM files f WHERE f.id = c.file_id)))",
    )
    // O que falhou espera um pouco: o envio pode estar terminando.
    .bind(now - UPLOAD_SECS)
    .fetch_all(db)
    .await?;
    let mut removed = 0;
    for (id, key) in gone {
        if let Err(error) = storage.delete(&key).await {
            eprintln!("clipe {id}: não deu para apagar do R2: {error}");
            continue;
        }
        sqlx::query("UPDATE clips SET removed_at = ? WHERE id = ?")
            .bind(now)
            .bind(&id)
            .execute(db)
            .await?;
        removed += 1;
    }
    Ok(removed)
}

/// O nome do objeto do arquivo de clipe `file_id`, para o link de leitura.
pub async fn key_of_file(db: &SqlitePool, file_id: &str) -> Result<Option<String>, ApiError> {
    Ok(
        sqlx::query_scalar("SELECT object_key FROM clips WHERE file_id = ? AND removed_at IS NULL")
            .bind(file_id)
            .fetch_optional(db)
            .await?
            .flatten(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(nick: &str) -> User {
        User {
            id: "u".into(),
            nick: nick.into(),
            display_name: None,
            is_owner: false,
            created_at: 0,
            removed_at: None,
            avatar_id: None,
        }
    }

    #[test]
    fn o_nome_do_arquivo_usa_o_nick() {
        assert_eq!(file_name(&user("juju")), "clipe-juju.mp4");
        assert_eq!(file_name(&user("a/b")), "clipe-ab.mp4");
        assert_eq!(file_name(&user("///")), "clipe.mp4");
    }

    #[test]
    fn o_objeto_fica_na_pasta_dos_clipes() {
        assert_eq!(object_key("abc"), "clips/abc.mp4");
    }
}
