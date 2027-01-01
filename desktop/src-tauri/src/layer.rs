//! O overlay e os avisos por cima de tudo no Linux (ADR 0042): no Wayland, uma janela comum não
//! escolhe onde fica nem passa na frente da tela cheia. Quem pode é uma superfície do `layer-shell`,
//! a mesma da barra do sistema.
//!
//! O Tauri só cria janelas comuns, e uma delas não vira `layer-shell` depois de nascer. Por isso a
//! página é criada por ele e o conteúdo muda para uma janela do GTK feita aqui ([`adopt`]); a
//! original fica escondida, e continua valendo para os comandos e os eventos.
//!
//! Os nomes [`OVERLAY`] e [`NOTIFICATIONS`] chegam ao compositor como o `namespace` da superfície:
//! é por eles que a pessoa tira as duas das capturas (no Umbriel, `block_capture`).

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::prelude::*;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use tauri::{AppHandle, WebviewWindow};

pub const OVERLAY: &str = "ashtar-overlay";
pub const NOTIFICATIONS: &str = "ashtar-notifications";

thread_local! {
    /// Só a thread principal mexe no GTK.
    static SURFACES: RefCell<HashMap<&'static str, gtk::ApplicationWindow>> =
        RefCell::new(HashMap::new());
}

/// Passa o conteúdo de `window` para uma superfície `name`. `false`: o compositor não tem o
/// `layer-shell` (ou a sessão é X11), e a janela fica como era. Só na thread principal.
pub fn adopt(window: &WebviewWindow, name: &'static str) -> bool {
    if !gtk_layer_shell::is_supported() {
        return false;
    }
    match build(window, name) {
        Ok(surface) => {
            SURFACES.with_borrow_mut(|surfaces| surfaces.insert(name, surface));
            true
        }
        Err(error) => {
            tracing::warn!(%error, name, "não foi possível pôr a janela no layer-shell");
            false
        }
    }
}

fn build(
    window: &WebviewWindow,
    name: &str,
) -> Result<gtk::ApplicationWindow, Box<dyn std::error::Error>> {
    let original = window.gtk_window()?;
    let content = window.default_vbox()?;
    let application = original.application().ok_or("janela sem aplicação")?;
    let surface = gtk::ApplicationWindow::new(&application);
    surface.set_app_paintable(true);
    surface.set_decorated(false);
    // Sem o visual com transparência, o fundo sai preto.
    if let Some(visual) = WidgetExt::screen(&surface).and_then(|screen| screen.rgba_visual()) {
        surface.set_visual(Some(&visual));
    }
    surface.init_layer_shell();
    surface.set_namespace(name);
    surface.set_layer(Layer::Overlay);
    surface.set_keyboard_mode(KeyboardMode::None);
    original.remove(&content);
    surface.add(&content);
    content.show_all();
    Ok(surface)
}

/// Roda `change` na superfície `name`, na thread principal.
fn with(
    app: &AppHandle,
    name: &'static str,
    change: impl FnOnce(&gtk::ApplicationWindow) + Send + 'static,
) {
    let queued = app.run_on_main_thread(move || {
        SURFACES.with_borrow(|surfaces| {
            if let Some(surface) = surfaces.get(name) {
                change(surface);
            }
        });
    });
    if let Err(error) = queued {
        tracing::warn!(%error, name, "não foi possível mexer na janela");
    }
}

/// Põe os avisos no canto de baixo à direita, com `width` × `height`; altura zero esconde.
pub fn place_notifications(app: &AppHandle, width: i32, height: i32, margin: i32) {
    with(app, NOTIFICATIONS, move |surface| {
        if height <= 0 {
            surface.hide();
            return;
        }
        for edge in [Edge::Right, Edge::Bottom] {
            surface.set_anchor(edge, true);
            surface.set_layer_shell_margin(edge, margin);
        }
        surface.set_size_request(width, height);
        // O tamanho pedido só cresce sozinho; para encolher, a janela tem de ser redimensionada.
        surface.resize(width, height);
        surface.show();
    });
}

/// Mostra ou esconde o overlay, no monitor que tem o canto em `corner`. Aberto (`open`), ele recebe
/// o mouse e o teclado; senão, o jogo recebe tudo.
pub fn place_overlay(app: &AppHandle, shown: bool, open: bool, corner: (i32, i32)) {
    with(app, OVERLAY, move |surface| {
        if !shown {
            surface.set_keyboard_mode(KeyboardMode::None);
            surface.hide();
            return;
        }
        for edge in [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom] {
            surface.set_anchor(edge, true);
        }
        // Por baixo da barra do sistema também: o overlay ocupa o monitor inteiro.
        surface.set_exclusive_zone(-1);
        if let Some(monitor) = monitor_at(corner) {
            surface.set_monitor(&monitor);
        }
        surface.set_keyboard_mode(if open {
            KeyboardMode::Exclusive
        } else {
            KeyboardMode::None
        });
        surface.show();
        // Uma região de entrada vazia deixa o mouse passar.
        let empty = (!open).then(gtk::cairo::Region::create);
        surface.input_shape_combine_region(empty.as_ref());
    });
}

fn monitor_at(corner: (i32, i32)) -> Option<gtk::gdk::Monitor> {
    let display = gtk::gdk::Display::default()?;
    (0..display.n_monitors())
        .filter_map(|index| display.monitor(index))
        .find(|monitor| {
            let area = monitor.geometry();
            (area.x(), area.y()) == corner
        })
}
