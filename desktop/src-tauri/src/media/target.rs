//! Onde a transmissão entra (a sala e a trilha) e o teto do bitrate: o que o resto do app sabe do
//! publicador sem depender da LiveKit, que só existe no Windows (ADR 0041).

use serde::Deserialize;

/// Onde e como entrar: a URL do servidor e o token da `:screen` (o frontend pede à API), e o nome
/// da trilha (`shareTrackName` do frontend, que todo mundo na sala lê).
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareTarget {
    pub url: String,
    pub token: String,
    pub track_name: String,
}

impl std::fmt::Debug for ShareTarget {
    /// Sem o token: ele vai para o log junto com o resto.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareTarget")
            .field("url", &self.url)
            .field("track_name", &self.track_name)
            .finish_non_exhaustive()
    }
}

/// O maior bitrate que a trilha anuncia: o do preset mais caro. A LiveKit nunca pede mais que
/// isso; o pipeline ainda limita ao do preset atual.
pub const MAX_BITRATE_BPS: u32 = 10_000_000;
