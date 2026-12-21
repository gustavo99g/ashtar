//! Os clipes da transmissão (ADR 0040): o app de quem transmite corta o trecho e manda para o R2.
//!
//! O fluxo é do frontend (`features/clips/`): ele recebe o `clip.requested`, chama o
//! [`clip_cut`], pede o link de envio à API e chama o [`clip_upload`]; o rascunho vai para a
//! pasta do servidor. No editor, o app de quem clipou chama o [`clip_trim`] com o trecho
//! escolhido e o [`clip_upload`] com o link do R2. O arquivo cortado fica numa pasta temporária e
//! sai depois do envio, dê certo ou não.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use tokio::io::AsyncReadExt;

use super::run_blocking;
use crate::error::AppError;
use crate::media::clips;
use crate::media::platform;
use crate::media::screenshot::Shot;

/// O envio vai a no máximo 2 MB/s, para não derrubar a transmissão (decisão 12).
const UPLOAD_RATE: u64 = 2 * 1024 * 1024;
/// O pedaço de cada leitura do arquivo no envio.
const CHUNK: usize = 64 * 1024;
/// O envio inteiro pode levar até 10 min (o limite da API, decisão 14).
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// A largura da capa do clipe.
const COVER_WIDTH: u32 = 640;

/// O clipe cortado, para o `POST /api/clips/{id}/ready`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipCutDone {
    /// O MP4, para o [`clip_upload`].
    pub path: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub duration_ms: i64,
    /// A capa (a imagem atual da fonte), um JPEG em base64. `None` se a fonte não mandou imagem.
    pub cover: Option<String>,
}

/// Onde ficam os clipes cortados deste processo.
fn out_dir() -> PathBuf {
    std::env::temp_dir()
        .join("ashtar-clipes")
        .join(format!("{}-saida", std::process::id()))
}

/// Corta os últimos `seconds` da transmissão no ar.
#[tauri::command]
pub async fn clip_cut(seconds: u32) -> Result<ClipCutDone, AppError> {
    if !(5..=120).contains(&seconds) {
        return Err(AppError::Internal(format!(
            "duração de clipe inválida: {seconds}"
        )));
    }
    let recorder = clips::active().ok_or_else(|| {
        AppError::Internal("não há transmissão com o encoder da placa para clipar".into())
    })?;
    run_blocking(move || {
        let path = next_out()?;
        let cut = recorder.cut(seconds, &path)?;
        let cover = match platform::capture_still(recorder.source())
            .and_then(|(bgra, w, h)| Shot::from_bgra(&bgra, w, h)?.jpeg(COVER_WIDTH))
        {
            Ok(jpeg) => Some(STANDARD.encode(jpeg)),
            Err(error) => {
                tracing::warn!(target: "media", %error, "o clipe vai sem capa");
                None
            }
        };
        Ok(ClipCutDone {
            path: cut.path.to_string_lossy().into_owned(),
            size: cut.size,
            width: cut.written.width,
            height: cut.written.height,
            duration_ms: cut.written.duration_ms,
            cover,
        })
    })
    .await
}

/// O trecho que quem clipou escolheu, para o `POST /api/clips/{id}/publish`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipTrimDone {
    /// O MP4, para o [`clip_upload`].
    pub path: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub duration_ms: i64,
}

/// Um arquivo novo na pasta dos clipes cortados.
fn next_out() -> Result<PathBuf, AppError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = out_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| AppError::Internal(format!("pasta dos clipes: {error}")))?;
    Ok(dir.join(format!("{}.mp4", NEXT.fetch_add(1, Ordering::Relaxed))))
}

/// O link do rascunho só pode ser da API (a pasta do servidor) ou https.
fn clip_link_ok(url: &str) -> bool {
    url.starts_with("https://") || crate::api::is_local_clip_link(url)
}

/// Corta `start_ms..end_ms` do rascunho em `url` (o link do `GET /api/clips/{id}/draft`), sem
/// recodificar: baixa só o trecho e o índice do MP4.
#[tauri::command]
pub async fn clip_trim(url: String, start_ms: u64, end_ms: u64) -> Result<ClipTrimDone, AppError> {
    if !clip_link_ok(&url) {
        return Err(AppError::Internal("link do rascunho inválido".into()));
    }
    if end_ms > 10 * 60 * 1000 || end_ms < start_ms + clips::trim::MIN_MS {
        return Err(AppError::Internal(format!(
            "trecho inválido: {start_ms}..{end_ms} ms"
        )));
    }
    let client = upload_client()?.clone();
    run_blocking(move || {
        let path = next_out()?;
        let remote = clips::remote::RemoteFile::open(client, url)
            .map_err(|error| AppError::Internal(error.to_string()))?;
        let size = remote.size();
        let mut source = std::io::BufReader::with_capacity(64 * 1024, remote);
        let result = clips::trim::trim(&mut source, size, start_ms, end_ms, &path);
        let fetched = source.get_ref().fetched;
        let trimmed = match result {
            Ok(trimmed) => trimmed,
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
        };
        let out = std::fs::metadata(&path)
            .map_err(|error| AppError::Internal(format!("o clipe sumiu: {error}")))?
            .len();
        tracing::info!(
            target: "media",
            inicio_ms = start_ms,
            fim_ms = end_ms,
            baixado = fetched,
            bytes = out,
            "rascunho cortado"
        );
        Ok(ClipTrimDone {
            path: path.to_string_lossy().into_owned(),
            size: out,
            width: trimmed.width,
            height: trimmed.height,
            duration_ms: trimmed.duration_ms,
        })
    })
    .await
}

/// Quanto esperar antes do próximo pedaço para ficar em `rate` bytes por segundo, depois de
/// mandar `sent` bytes em `elapsed`.
fn pace(sent: u64, elapsed: Duration, rate: u64) -> Duration {
    let due = Duration::from_secs_f64(sent as f64 / rate as f64);
    due.saturating_sub(elapsed)
}

fn upload_client() -> Result<&'static reqwest::Client, AppError> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    // Ver o `api::client`: sem um provedor de criptografia instalado, o `build()` entra em pânico.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .timeout(UPLOAD_TIMEOUT)
        .build()
        .map_err(|error| {
            AppError::Internal(format!("não foi possível preparar o HTTP: {error}"))
        })?;
    Ok(CLIENT.get_or_init(|| client))
}

/// O arquivo em pedaços, no ritmo de [`UPLOAD_RATE`].
fn paced_body(file: tokio::fs::File) -> reqwest::Body {
    let start = tokio::time::Instant::now();
    let stream = futures_util::stream::unfold(Some((file, 0u64)), move |state| async move {
        let (mut file, sent) = state?;
        let wait = pace(sent, start.elapsed(), UPLOAD_RATE);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let mut chunk = vec![0; CHUNK];
        match file.read(&mut chunk).await {
            Ok(0) => None,
            Ok(read) => {
                chunk.truncate(read);
                let sent = sent + read as u64;
                Some((Ok(bytes::Bytes::from(chunk)), Some((file, sent))))
            }
            Err(error) => Some((Err(error), None)),
        }
    });
    reqwest::Body::wrap_stream(stream)
}

async fn put(path: &Path, url: &str) -> Result<(), AppError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|error| AppError::Internal(format!("o clipe sumiu: {error}")))?;
    let size = file
        .metadata()
        .await
        .map_err(|error| AppError::Internal(format!("o clipe sumiu: {error}")))?
        .len();
    let response = upload_client()?
        .put(url)
        .header(reqwest::header::CONTENT_LENGTH, size)
        .header(reqwest::header::CONTENT_TYPE, "video/mp4")
        .body(paced_body(file))
        .send()
        .await
        .map_err(|error| {
            let what = if error.is_timeout() {
                "o envio do clipe passou do tempo"
            } else {
                "o envio do clipe caiu"
            };
            tracing::warn!(target: "media", %error, "{what}");
            AppError::Internal(what.into())
        })?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        tracing::warn!(target: "media", status, "o R2 recusou o clipe");
        return Err(AppError::Internal(format!(
            "o R2 recusou o clipe ({status})"
        )));
    }
    Ok(())
}

/// O caminho de um clipe que o [`clip_cut`] cortou; qualquer outro arquivo é recusado.
fn cut_file(path: String) -> Result<PathBuf, AppError> {
    let path = PathBuf::from(path);
    if path.parent() != Some(out_dir().as_path()) {
        return Err(AppError::Internal("esse arquivo não é um clipe".into()));
    }
    Ok(path)
}

/// Manda o clipe cortado para `url` (o link de envio que a API deu) e apaga o arquivo.
#[tauri::command]
pub async fn clip_upload(path: String, url: String) -> Result<(), AppError> {
    let path = cut_file(path)?;
    if !clip_link_ok(&url) {
        return Err(AppError::Internal("link de envio inválido".into()));
    }
    let result = put(&path, &url).await;
    let _ = tokio::fs::remove_file(&path).await;
    result
}

/// Apaga um clipe cortado que não vai subir.
#[tauri::command]
pub async fn clip_discard(path: String) -> Result<(), AppError> {
    let path = cut_file(path)?;
    let _ = tokio::fs::remove_file(&path).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pace_waits_only_when_ahead() {
        let rate = 1000;
        assert_eq!(pace(0, Duration::ZERO, rate), Duration::ZERO);
        assert_eq!(
            pace(2000, Duration::from_millis(500), rate),
            Duration::from_millis(1500)
        );
        assert_eq!(pace(1000, Duration::from_secs(3), rate), Duration::ZERO);
    }

    #[test]
    fn only_cut_clips_are_uploaded() {
        let result = tauri::async_runtime::block_on(clip_upload(
            "/etc/passwd".into(),
            "https://example.com/x".into(),
        ));
        assert!(result.is_err());
        let inside = out_dir().join("1.mp4").to_string_lossy().into_owned();
        let result =
            tauri::async_runtime::block_on(clip_upload(inside, "http://example.com/x".into()));
        assert!(result.is_err());
        let result = tauri::async_runtime::block_on(clip_discard("/etc/passwd".into()));
        assert!(result.is_err());
        // O corte só lê da API ou de https.
        let result =
            tauri::async_runtime::block_on(clip_trim("file:///etc/passwd".into(), 0, 5_000));
        assert!(result.is_err());
        let result =
            tauri::async_runtime::block_on(clip_trim("https://example.com/x".into(), 4_000, 4_500));
        assert!(result.is_err());
    }
}
