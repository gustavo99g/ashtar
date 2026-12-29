//! O print na área de transferência do Wayland.
//!
//! Pelo protocolo de controle da área de transferência (o do `wl-copy`), que os compositores do
//! wlroots têm: funciona mesmo com o Ashtar sem o foco, como quando o print sai de um atalho no
//! meio do jogo.

use wl_clipboard_rs::copy::{MimeType, Options, Source};

use crate::error::AppError;

/// Copia o PNG. O DIB é só do Windows. Quem responde aos pedidos de colar é uma thread do
/// `wl-clipboard-rs`, até outra cópia tomar o lugar.
pub fn copy_image(_owner: usize, _dib: &[u8], png: &[u8]) -> Result<(), AppError> {
    Options::new()
        .copy(
            Source::Bytes(png.into()),
            MimeType::Specific("image/png".into()),
        )
        .map_err(|error| {
            AppError::Internal(format!(
                "o print não entrou na área de transferência: {error}"
            ))
        })
}
