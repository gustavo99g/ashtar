//! O Linux (ADR 0042): a fonte pelo portal do sistema ([`portal`]), as imagens pelo PipeWire
//! ([`capture`]), o encoder da placa pelo VA-API ([`pipeline`]) e o som pelo PipeWire ([`audio`]).
//!
//! No Wayland o app não enxerga as janelas dos outros: não há lista de fontes, nem como trazer uma
//! janela para a frente. Quem escolhe a fonte é o diálogo do compositor ([`pick_source`]).

mod aac;
mod audio;
mod capture;
mod clipboard;
mod gpu;
mod gst_util;
mod pipeline;
mod portal;
mod thumbnails;

use std::collections::HashSet;

use crate::media::sources::{MonitorEntry, WindowEntry};

pub use aac::encode_aac;
pub use audio::{list_audio_apps, spawn_audio_capture};
pub use clipboard::copy_image;
pub use gpu::gpu_name;
pub use pipeline::spawn_video;
pub use portal::pick as pick_source;
pub use thumbnails::{capture_still, spawn_thumbnails};

/// Sempre vazia: a lista é a do portal.
pub fn list_windows() -> Vec<WindowEntry> {
    Vec::new()
}

/// Sempre vazio: o app não enxerga as janelas.
pub fn shareable_window_pids() -> HashSet<u32> {
    HashSet::new()
}

/// Sempre vazia: a lista é a do portal.
pub fn list_monitors() -> Vec<MonitorEntry> {
    Vec::new()
}

/// Não faz nada: no Wayland um app não traz a janela de outro para a frente.
pub fn bring_to_front(_id: u64) -> bool {
    false
}

/// Não há ícone de `.exe`: os jogos do Linux trazem o ícone deles de outro lugar.
pub fn exe_icon_png(_path: &str, _size: u32) -> Option<Vec<u8>> {
    None
}
