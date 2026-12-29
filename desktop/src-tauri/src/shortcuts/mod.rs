//! Os atalhos globais (ADR 0029, decisões 5 a 8): funcionam com qualquer janela em foco, também
//! um jogo em tela cheia.
//!
//! Três partes:
//! - o gancho do Windows (`hook.rs`), numa thread própria com o laço de mensagens: só olha cada
//!   tecla e cada botão do mouse, manda para o canal e devolve a vez (nunca segura a tecla, e o jogo
//!   recebe tudo);
//! - a thread dos atalhos ([`worker`]), dona do [`Matcher`]: recebe do canal os eventos do gancho e
//!   os pedidos do app (a lista de atalhos, gravar ou não) e avisa o app;
//! - os comandos (`commands/shortcuts.rs`), que só põem o pedido no canal. Com o Ashtar em foco, o
//!   gancho não recebe as teclas (o WebView2 fica com elas), e a janela manda as que ela vê pelo
//!   `shortcuts_input`, no mesmo canal: o [`Matcher`] ignora o "apertou" repetido e o "soltou" de
//!   uma tecla que já soltou, então a mesma tecla vinda dos dois lados conta uma vez.
//!
//! No Linux (ADR 0042) não há gancho. Se a pessoa deu ao app acesso ao teclado e ao mouse, o
//! `evdev.rs` faz o papel dele; senão, quem avisa é o compositor (`portal.rs`), já com o nome do
//! atalho, e o [`Merge`] junta esses avisos com as teclas que a janela em foco vê.
//!
//! O Rust só diz "apertou" e "soltou" com o nome do atalho; quem decide o que fazer é o app.

mod combo;
#[cfg(target_os = "linux")]
mod evdev;
#[cfg(windows)]
mod hook;
#[cfg(target_os = "linux")]
mod keys;
mod merge;
#[cfg(target_os = "linux")]
mod portal;

use serde::Serialize;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

pub use combo::{Binding, Input, MouseButton};
use combo::{Combo, Event, Matcher};
use merge::{Merge, Source};

/// Evento para o app: um atalho apertado ou solto (`{ id, pressed }`).
pub const SHORTCUT: &str = "shortcut";
/// Evento para o app, gravando: a combinação apertada e o nome dela (`{ combo, label }`).
pub const SHORTCUT_RECORDED: &str = "shortcut-recorded";
/// Evento para o app: quem entrega os atalhos mudou, ou quais ele aceitou ([`Status`]).
pub const SHORTCUTS_STATUS: &str = "shortcuts-status";

/// Quem entrega os atalhos com outra janela em foco.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// O próprio app vê o teclado e o mouse (o gancho do Windows, ou o `evdev`): vale tudo.
    Direct,
    /// O compositor do Linux, que só aceita alguns.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Portal,
}

/// O que a tela de Atalhos mostra sobre quem entrega.
#[derive(Serialize, Clone, Debug)]
pub struct Status {
    pub backend: Backend,
    /// Com o portal: os atalhos que o compositor aceitou. `None` enquanto ele não respondeu.
    pub accepted: Option<Vec<String>>,
}

/// O que chega à thread dos atalhos.
pub enum Message {
    Input(Input, bool),
    /// A tecla que a janela viu, em foco. Sem a conferência do `GetAsyncKeyState`: em foco, o
    /// Windows pode não contar a tecla para o gancho.
    WindowInput(Input, bool),
    Set(Vec<Binding>),
    Record(bool),
    /// O compositor avisou que um atalho foi apertado ou solto.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Portal(String, bool),
    /// Os atalhos que o compositor aceitou.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    PortalBound(Vec<String>),
    /// A sessão do portal acabou: o que ela segurava é solto.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    PortalLost,
}

/// O estado gerenciado: o canal da thread dos atalhos.
pub struct Shortcuts {
    sender: Sender<Message>,
    status: Arc<Mutex<Status>>,
}

impl Shortcuts {
    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn send(&self, message: Message) {
        // A thread só termina com o app.
        let _ = self.sender.send(message);
    }
}

/// Quem recebe a lista de atalhos fora do app: no Linux, o portal.
#[cfg(target_os = "linux")]
type Outside = Option<tokio::sync::watch::Sender<portal::Wanted>>;
#[cfg(not(target_os = "linux"))]
type Outside = ();

/// Liga a thread dos atalhos e quem vê as teclas: o gancho no Windows; no Linux, o teclado direto
/// ou o portal.
pub fn start(app: &AppHandle) -> Shortcuts {
    let (sender, receiver) = mpsc::channel();
    #[cfg(windows)]
    hook::install(sender.clone());
    #[cfg(target_os = "linux")]
    let outside: Outside = if evdev::start(sender.clone()) {
        tracing::info!("atalhos lidos direto do teclado");
        None
    } else {
        Some(portal::start(sender.clone()))
    };
    #[cfg(not(target_os = "linux"))]
    let outside: Outside = ();
    #[cfg(target_os = "linux")]
    let backend = match outside {
        Some(_) => Backend::Portal,
        None => Backend::Direct,
    };
    #[cfg(not(target_os = "linux"))]
    let backend = Backend::Direct;
    let status = Arc::new(Mutex::new(Status {
        backend,
        accepted: None,
    }));

    let (handle, shared) = (app.clone(), status.clone());
    if let Err(error) = std::thread::Builder::new()
        .name("ashtar-atalhos".into())
        .spawn(move || worker(&handle, receiver, &shared, &outside))
    {
        tracing::error!(%error, "não foi possível ligar a thread dos atalhos");
    }
    Shortcuts { sender, status }
}

#[derive(Serialize, Clone)]
struct ShortcutPayload<'a> {
    id: &'a str,
    pressed: bool,
}

#[derive(Serialize, Clone)]
struct RecordedPayload {
    combo: Combo,
    label: String,
}

fn worker(app: &AppHandle, receiver: Receiver<Message>, status: &Mutex<Status>, outside: &Outside) {
    let mut matcher = Matcher::default();
    let mut merge = Merge::default();
    let mut bindings: Vec<Binding> = Vec::new();
    // Quem vê o teclado inteiro no Linux já vê as teclas da janela em foco.
    let window_repeats = cfg!(target_os = "linux")
        && status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .backend
            == Backend::Direct;
    for message in receiver {
        let mut source = Source::Keys;
        let events = match message {
            Message::Input(input, down) => {
                let mut events = Vec::new();
                if down {
                    // Uma tecla que o Windows não avisou que soltou (a tela de bloqueio, o
                    // Ctrl+Alt+Del) não pode deixar um modificador preso para sempre.
                    let stale: Vec<u16> = matcher
                        .held_keys()
                        .filter(|key| !is_key_down(*key))
                        .collect();
                    for key in stale {
                        events.extend(matcher.forget(Input::Key(key)));
                    }
                }
                events.extend(matcher.event(input, down));
                events
            }
            Message::WindowInput(..) if window_repeats => continue,
            Message::WindowInput(input, down) => matcher.event(input, down),
            Message::Set(wanted) => {
                tracing::info!(atalhos = wanted.len(), "atalhos atualizados");
                bindings.clone_from(&wanted);
                ask_outside(outside, Some(wanted.clone()));
                matcher.set_bindings(wanted)
            }
            Message::Record(recording) => {
                ask_outside(outside, (!recording).then(|| bindings.clone()));
                matcher.set_recording(recording)
            }
            Message::Portal(id, pressed) => {
                source = Source::Portal;
                vec![if pressed {
                    Event::Pressed(id)
                } else {
                    Event::Released(id)
                }]
            }
            Message::PortalLost => {
                source = Source::Portal;
                merge.held_by(Source::Portal)
            }
            Message::PortalBound(accepted) => {
                let current = {
                    let mut status = status.lock().unwrap_or_else(PoisonError::into_inner);
                    status.accepted = Some(accepted);
                    status.clone()
                };
                if let Err(error) = app.emit(SHORTCUTS_STATUS, current) {
                    tracing::warn!(%error, "não foi possível avisar o app dos atalhos aceitos");
                }
                continue;
            }
        };
        for event in events {
            if !merge.passes(&event, source, Instant::now()) {
                continue;
            }
            tracing::info!(?event, "atalho");
            let result = match &event {
                Event::Pressed(id) => app.emit(SHORTCUT, ShortcutPayload { id, pressed: true }),
                Event::Released(id) => app.emit(SHORTCUT, ShortcutPayload { id, pressed: false }),
                Event::Recorded(combo) => app.emit(
                    SHORTCUT_RECORDED,
                    RecordedPayload {
                        combo: *combo,
                        label: label(combo),
                    },
                ),
            };
            if let Err(error) = result {
                tracing::warn!(%error, "não foi possível avisar o app de um atalho");
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn ask_outside(outside: &Outside, wanted: portal::Wanted) {
    if let Some(outside) = outside {
        outside.send_if_modified(|current| {
            let changed = *current != wanted;
            *current = wanted;
            changed
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn ask_outside(_outside: &Outside, _wanted: Option<Vec<Binding>>) {}

/// O nome da combinação, como o app mostra: `Ctrl+Shift+M`, `Mouse 4`.
fn label(combo: &Combo) -> String {
    let mut parts: Vec<String> = Vec::new();
    let modifiers = combo.modifiers;
    for (on, name) in [
        (modifiers.ctrl, "Ctrl"),
        (modifiers.shift, "Shift"),
        (modifiers.alt, "Alt"),
        (modifiers.win, if cfg!(windows) { "Win" } else { "Super" }),
    ] {
        if on {
            parts.push(name.into());
        }
    }
    match (combo.key, combo.mouse) {
        (Some(key), _) => parts.push(key_name(key)),
        (None, Some(MouseButton::Middle)) => parts.push("Botão do meio".into()),
        (None, Some(MouseButton::X1)) => parts.push("Mouse 4".into()),
        (None, Some(MouseButton::X2)) => parts.push("Mouse 5".into()),
        (None, None) => {}
    }
    parts.join("+")
}

#[cfg(windows)]
use hook::{is_key_down, key_name};

#[cfg(not(windows))]
fn is_key_down(_key: u16) -> bool {
    true
}

#[cfg(target_os = "linux")]
use keys::key_name;

#[cfg(not(any(windows, target_os = "linux")))]
fn key_name(key: u16) -> String {
    format!("Tecla {key}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use combo::Modifiers;

    #[test]
    fn o_nome_da_combinacao_poe_os_modificadores_na_ordem_de_sempre() {
        let combo = Combo {
            modifiers: Modifiers {
                shift: true,
                ctrl: true,
                ..Modifiers::default()
            },
            key: Some(0x4D),
            mouse: None,
        };
        assert_eq!(label(&combo), "Ctrl+Shift+M");
        let mouse = Combo {
            modifiers: Modifiers::default(),
            key: None,
            mouse: Some(MouseButton::X1),
        };
        assert_eq!(label(&mouse), "Mouse 4");
    }
}
