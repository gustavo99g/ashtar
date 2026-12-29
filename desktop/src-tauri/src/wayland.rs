//! O que o Ashtar pergunta ao compositor do Linux (ADR 0042): há quanto tempo ninguém mexe no
//! computador (`ext-idle-notify`) e qual janela está na frente (`wlr-foreign-toplevel-management`).
//!
//! Uma thread com uma conexão própria, só de leitura: os avisos chegam e viram o [`State`], que o
//! resto do app consulta. Um compositor sem um dos protocolos só deixa aquela resposta vazia.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use wayland_client::backend::ObjectId;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_output, wl_registry, wl_seat};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

/// A partir de quanto sem mexer o compositor avisa. A conta desconta isto.
const IDLE_AFTER: Duration = Duration::from_secs(5);

/// Uma janela aberta.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Toplevel {
    /// Um número só dela, enquanto o app roda.
    pub id: u64,
    /// O `app_id` no Wayland, ou a classe da janela no XWayland (`steam_app_1145360`).
    pub app_id: String,
    pub title: String,
    pub active: bool,
    pub fullscreen: bool,
    /// O canto do monitor onde ela está, nas coordenadas do compositor.
    pub output: Option<(i32, i32)>,
}

#[derive(Default)]
struct State {
    /// Quando a pessoa parou de mexer. `None`: está mexendo.
    idle_since: Option<Instant>,
    toplevels: Vec<Toplevel>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> MutexGuard<'static, State> {
    STATE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Há quantos segundos ninguém mexe no teclado nem no mouse. Zero quando o compositor não diz.
pub fn idle_seconds() -> u64 {
    state()
        .idle_since
        .map_or(0, |since| since.elapsed().as_secs())
}

/// A janela em primeiro plano.
pub fn active_toplevel() -> Option<Toplevel> {
    state()
        .toplevels
        .iter()
        .find(|window| window.active)
        .cloned()
}

/// Se a janela `id` ainda está aberta.
pub fn is_open(id: u64) -> bool {
    state().toplevels.iter().any(|window| window.id == id)
}

/// Começa a ouvir o compositor. Fora do Wayland, não faz nada.
pub fn start() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        tracing::info!("fora do Wayland: sem o tempo parado e sem a janela da frente");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("ashtar-wayland".into())
        .spawn(|| {
            if let Err(error) = listen() {
                tracing::warn!(%error, "o compositor não respondeu");
            }
            *state() = State::default();
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "não foi possível ouvir o compositor");
    }
}

fn listen() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Listener>(&connection)?;
    let handle = queue.handle();
    let mut listener = Listener::default();

    for global in globals.contents().clone_list() {
        if global.interface == wl_output::WlOutput::interface().name {
            globals.registry().bind::<wl_output::WlOutput, _, _>(
                global.name,
                global.version.min(4),
                &handle,
                (),
            );
        }
    }
    let seat = globals.bind::<wl_seat::WlSeat, _, _>(&handle, 1..=1, ());
    let notifier = globals.bind::<ExtIdleNotifierV1, _, _>(&handle, 1..=2, ());
    let timeout = IDLE_AFTER.as_millis() as u32;
    // Um vídeo aberto segura o protetor de tela, mas a pessoa continua sem mexer: a versão 2 do
    // protocolo sabe separar as duas coisas.
    let _notification = match (&seat, &notifier) {
        (Ok(seat), Ok(notifier)) if notifier.version() >= 2 => {
            Some(notifier.get_input_idle_notification(timeout, seat, &handle, ()))
        }
        (Ok(seat), Ok(notifier)) => {
            Some(notifier.get_idle_notification(timeout, seat, &handle, ()))
        }
        _ => {
            tracing::warn!("o compositor não diz quando ninguém mexe: sem o Ausente automático");
            None
        }
    };
    let manager = globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(&handle, 1..=3, ());
    if manager.is_err() {
        tracing::warn!("o compositor não diz a janela da frente: sem overlay");
    }
    loop {
        queue.blocking_dispatch(&mut listener)?;
    }
}

#[derive(Default)]
struct Listener {
    next: u64,
    outputs: HashMap<ObjectId, (i32, i32)>,
    /// O que chegou de cada janela desde o último `done`, e o monitor dela.
    windows: HashMap<ObjectId, (Toplevel, Option<ObjectId>)>,
}

impl Listener {
    fn publish(&self) {
        let mut list: Vec<Toplevel> = self
            .windows
            .values()
            .filter(|(window, _)| window.id != 0)
            .map(|(window, output)| Toplevel {
                output: output
                    .as_ref()
                    .and_then(|output| self.outputs.get(output))
                    .copied(),
                ..window.clone()
            })
            .collect();
        list.sort_by_key(|window| window.id);
        state().toplevels = list;
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Listener {
    fn event(
        _: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        // Um monitor ligado depois.
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == wl_output::WlOutput::interface().name {
                registry.bind::<wl_output::WlOutput, _, _>(name, version.min(4), handle, ());
            }
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for Listener {
    fn event(
        listener: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Geometry { x, y, .. } = event {
            listener.outputs.insert(output.id(), (x, y));
            listener.publish();
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Listener {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for Listener {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: <ExtIdleNotifierV1 as Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Listener {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state().idle_since = match event {
            ext_idle_notification_v1::Event::Idled => Instant::now().checked_sub(IDLE_AFTER),
            _ => None,
        };
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Listener {
    fn event(
        listener: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            listener
                .windows
                .insert(toplevel.id(), (Toplevel::default(), None));
        }
    }

    event_created_child!(Listener, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Listener {
    fn event(
        listener: &mut Self,
        toplevel: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let id = toplevel.id();
        if matches!(event, Event::Closed) {
            listener.windows.remove(&id);
            toplevel.destroy();
            listener.publish();
            return;
        }
        let Some((window, output)) = listener.windows.get_mut(&id) else {
            return;
        };
        match event {
            Event::Title { title } => window.title = title,
            Event::AppId { app_id } => window.app_id = app_id,
            Event::OutputEnter { output: entered } => *output = Some(entered.id()),
            Event::OutputLeave { output: left } if *output == Some(left.id()) => *output = None,
            Event::State { state } => {
                (window.active, window.fullscreen) = read_state(&state);
            }
            Event::Done => {
                if window.id == 0 {
                    listener.next += 1;
                    window.id = listener.next;
                }
                listener.publish();
            }
            _ => {}
        }
    }
}

/// `(ativa, tela cheia)` da lista de estados, números de 32 bits na ordem do processador.
fn read_state(state: &[u8]) -> (bool, bool) {
    use zwlr_foreign_toplevel_handle_v1::State;
    let has = |wanted: State| {
        state
            .as_chunks::<4>()
            .0
            .iter()
            .any(|chunk| u32::from_ne_bytes(*chunk) == wanted as u32)
    };
    (has(State::Activated), has(State::Fullscreen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_os_estados_da_janela() {
        let state: Vec<u8> = [2u32, 3]
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        assert_eq!(read_state(&state), (true, true));
        assert_eq!(read_state(&0u32.to_ne_bytes()), (false, false));
        assert_eq!(read_state(&[]), (false, false));
    }
}
