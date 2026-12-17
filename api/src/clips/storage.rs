//! Onde ficam os bytes dos clipes (ADR 0040): um bucket do R2 só deles. A API nunca recebe nem
//! serve o vídeo: ela assina os links (o envio de quem transmite e a leitura de quem assiste vão
//! direto ao R2) e só confere o tamanho e apaga.
//!
//! Nos testes, o [`ClipStorage::Memory`] faz o papel do R2: o teste diz quais objetos "chegaram".

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use url::Url;

use crate::error::ApiError;

/// Quanto tempo o pedido ao R2 (o `HEAD` e o `DELETE`) pode levar.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

pub enum ClipStorage {
    R2(R2),
    /// Para os testes: os objetos e os tamanhos, em memória.
    Memory(Mutex<HashMap<String, u64>>),
}

pub struct R2 {
    bucket: Bucket,
    credentials: Credentials,
    http: reqwest::Client,
}

/// A conta do R2 como o `backup.sh` aceita: o id puro, ou o endpoint inteiro
/// (`https://<id>.r2.cloudflarestorage.com/...`). Devolve só o id.
pub fn account_id(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .unwrap_or(value);
    let value = value.split('/').next().unwrap_or_default();
    let value = value
        .strip_suffix(".r2.cloudflarestorage.com")
        .unwrap_or(value);
    let ok = !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric());
    ok.then(|| value.to_owned())
}

impl ClipStorage {
    /// O R2 pelas variáveis `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` e
    /// `R2_CLIPS_BUCKET`. Sem uma delas, `None`: os clipes ficam desligados.
    pub fn from_env() -> Option<Self> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let account = account_id(&var("R2_ACCOUNT_ID")?)?;
        let key = var("R2_ACCESS_KEY_ID")?;
        let secret = var("R2_SECRET_ACCESS_KEY")?;
        let bucket = var("R2_CLIPS_BUCKET")?;
        let endpoint = Url::parse(&format!("https://{account}.r2.cloudflarestorage.com")).ok()?;
        let bucket = Bucket::new(endpoint, UrlStyle::Path, bucket, "auto").ok()?;
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .ok()?;
        Some(Self::R2(R2 {
            bucket,
            credentials: Credentials::new(key, secret),
            http,
        }))
    }

    pub fn memory() -> Self {
        Self::Memory(Mutex::new(HashMap::new()))
    }

    /// Nos testes: o objeto `key` chegou, com `size` bytes.
    pub fn put_for_test(&self, key: &str, size: u64) {
        if let Self::Memory(objects) = self {
            objects.lock().unwrap().insert(key.to_owned(), size);
        }
    }

    /// Nos testes: se o objeto `key` ainda existe.
    pub fn contains_for_test(&self, key: &str) -> bool {
        match self {
            Self::Memory(objects) => objects.lock().unwrap().contains_key(key),
            Self::R2(_) => false,
        }
    }

    /// O link para enviar `key` com um `PUT`, válido por `ttl`.
    pub fn upload_url(&self, key: &str, ttl: Duration) -> String {
        match self {
            Self::R2(r2) => r2
                .bucket
                .put_object(Some(&r2.credentials), key)
                .sign(ttl)
                .to_string(),
            Self::Memory(_) => format!("memory://put/{key}"),
        }
    }

    /// O link para ler `key` com um `GET`, válido por `ttl`. Com `download`, o R2 manda o
    /// `Content-Disposition` de anexo com esse nome (o "Baixar").
    pub fn read_url(&self, key: &str, ttl: Duration, download: Option<&str>) -> String {
        match self {
            Self::R2(r2) => {
                let mut action = r2.bucket.get_object(Some(&r2.credentials), key);
                if let Some(name) = download {
                    action
                        .query_mut()
                        .insert("response-content-disposition", content_disposition(name));
                }
                action.sign(ttl).to_string()
            }
            Self::Memory(_) => format!("memory://get/{key}"),
        }
    }

    /// O tamanho do objeto `key`, ou `None` se ele não existe.
    pub async fn size(&self, key: &str) -> Result<Option<u64>, ApiError> {
        match self {
            Self::R2(r2) => {
                let url = r2
                    .bucket
                    .head_object(Some(&r2.credentials), key)
                    .sign(Duration::from_secs(60));
                let response = r2
                    .http
                    .head(url)
                    .send()
                    .await
                    .map_err(|e| ApiError::Storage(format!("HEAD {key}: {e}")))?;
                match response.status() {
                    reqwest::StatusCode::NOT_FOUND => Ok(None),
                    status if status.is_success() => Ok(response
                        .headers()
                        .get(reqwest::header::CONTENT_LENGTH)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse().ok())),
                    status => Err(ApiError::Storage(format!("HEAD {key}: {status}"))),
                }
            }
            Self::Memory(objects) => Ok(objects.lock().unwrap().get(key).copied()),
        }
    }

    /// Apaga o objeto `key`. Se ele já não existe, não é erro.
    pub async fn delete(&self, key: &str) -> Result<(), ApiError> {
        match self {
            Self::R2(r2) => {
                let url = r2
                    .bucket
                    .delete_object(Some(&r2.credentials), key)
                    .sign(Duration::from_secs(60));
                let response = r2
                    .http
                    .delete(url)
                    .send()
                    .await
                    .map_err(|e| ApiError::Storage(format!("DELETE {key}: {e}")))?;
                let status = response.status();
                if status.is_success() || status == reqwest::StatusCode::NOT_FOUND {
                    Ok(())
                } else {
                    Err(ApiError::Storage(format!("DELETE {key}: {status}")))
                }
            }
            Self::Memory(objects) => {
                objects.lock().unwrap().remove(key);
                Ok(())
            }
        }
    }
}

/// `attachment; filename*=UTF-8''<nome>`: o nome em UTF-8, com o que não é seguro em `%XX`.
fn content_disposition(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("attachment; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conta_aceita_o_id_ou_o_endpoint() {
        assert_eq!(account_id("abc123").as_deref(), Some("abc123"));
        assert_eq!(
            account_id("https://abc123.r2.cloudflarestorage.com").as_deref(),
            Some("abc123")
        );
        assert_eq!(
            account_id("https://abc123.r2.cloudflarestorage.com/bucket").as_deref(),
            Some("abc123")
        );
        assert_eq!(account_id(""), None);
        assert_eq!(account_id("evil.example.com"), None);
    }

    #[test]
    fn o_nome_do_download_vai_codificado() {
        assert_eq!(
            content_disposition("Clipe de juju.mp4"),
            "attachment; filename*=UTF-8''Clipe%20de%20juju.mp4"
        );
    }
}
