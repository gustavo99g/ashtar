//! O que o overlay pergunta e pede ao compositor do Linux (ADR 0042). A janela em primeiro plano vem
//! do `wayland.rs`; mostrar, pôr no monitor do jogo e trocar o mouse e o teclado é do `layer.rs`.
//!
//! Aberto, o overlay pede o teclado só para ele, e o compositor devolve o foco ao jogo sozinho
//! quando ele fecha.

use super::decide::{Foreground, Rect};

/// O tamanho do monitor não importa aqui (a superfície ocupa o inteiro); serve só para o `decide.rs`
/// saber se a janela cobre a tela.
const SIDE: i32 = 1000;

/// A janela em primeiro plano, se não for do Ashtar.
pub fn foreground(own_id: &str) -> Option<Foreground> {
    let window = crate::wayland::active_toplevel()?;
    if window.app_id == own_id {
        return None;
    }
    let pid = crate::activity::window_pid(&window)?;
    let exe = crate::activity::window_exe(u64::from(pid))?;
    let (x, y) = window.output.unwrap_or_default();
    let monitor = Rect {
        left: x,
        top: y,
        right: x + SIDE,
        bottom: y + SIDE,
    };
    let rect = if window.fullscreen {
        monitor
    } else {
        Rect {
            bottom: monitor.bottom - 1,
            ..monitor
        }
    };
    Some(Foreground {
        hwnd: window.id as isize,
        pid,
        exe,
        class: window.app_id,
        rect,
        monitor,
    })
}

/// Com o overlay aberto, o teclado é dele e nenhuma janela fica em primeiro plano: enquanto a do
/// jogo existir, ele continua.
pub fn keeps_open(target: isize) -> bool {
    crate::wayland::active_toplevel().is_none() && crate::wayland::is_open(target as u64)
}
