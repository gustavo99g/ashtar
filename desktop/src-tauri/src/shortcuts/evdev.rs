//! Os atalhos lidos direto do teclado e do mouse (`/dev/input`), o equivalente do gancho do Windows.
//!
//! Só funciona quando a pessoa está no grupo `input`, porque é ela quem decide se um programa pode
//! ver tudo que se digita. Sem isso, quem entrega os atalhos é o compositor (`portal.rs`), que não
//! aceita botão do mouse nem tecla comum sozinha. Como o gancho, aqui só se olha: a tecla segue
//! para o jogo.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::combo::Input;
use super::{keys, Message};

const KEY_A: usize = 30;
const BTN_LEFT: usize = 0x110;
const EV_KEY: u16 = 1;
/// `struct input_event` em 64 bits: o tempo (16 bytes), o tipo, o código e o valor.
const EVENT_SIZE: usize = 24;
/// De quanto em quanto tempo procurar um teclado ou mouse ligado depois.
const RESCAN: Duration = Duration::from_secs(3);

/// Começa a ler, se algum teclado puder ser aberto. `false`: sem permissão (ou sem teclado).
pub fn start(sender: Sender<Message>) -> bool {
    let readable = devices()
        .into_iter()
        .any(|device| device.keyboard && File::open(&device.path).is_ok());
    if !readable {
        return false;
    }
    std::thread::Builder::new()
        .name("ashtar-teclado".into())
        .spawn(move || watch(&sender))
        .is_ok()
}

struct Device {
    path: PathBuf,
    keyboard: bool,
}

/// Os teclados e os mouses de agora.
fn devices() -> Vec<Device> {
    let Ok(entries) = std::fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if !name.starts_with("event") {
                return None;
            }
            let keys =
                std::fs::read_to_string(entry.path().join("device/capabilities/key")).ok()?;
            let keyboard = has_key(&keys, KEY_A);
            (keyboard || has_key(&keys, BTN_LEFT)).then(|| Device {
                path: Path::new("/dev/input").join(name),
                keyboard,
            })
        })
        .collect()
}

/// O bitmap do kernel: palavras de 64 bits em hexadecimal, a mais alta primeiro.
fn has_key(bitmap: &str, key: usize) -> bool {
    bitmap
        .split_whitespace()
        .rev()
        .nth(key / 64)
        .and_then(|word| u64::from_str_radix(word, 16).ok())
        .is_some_and(|word| word & (1 << (key % 64)) != 0)
}

fn watch(sender: &Sender<Message>) {
    let (closed, gone) = std::sync::mpsc::channel::<PathBuf>();
    let mut open: HashSet<PathBuf> = HashSet::new();
    loop {
        while let Ok(path) = gone.try_recv() {
            open.remove(&path);
        }
        for device in devices() {
            if open.contains(&device.path) {
                continue;
            }
            let Ok(file) = File::open(&device.path) else {
                continue;
            };
            let (sender, closed, path) = (sender.clone(), closed.clone(), device.path.clone());
            let spawned = std::thread::Builder::new()
                .name("ashtar-entrada".into())
                .spawn(move || {
                    read(file, &sender);
                    let _ = closed.send(path);
                });
            if spawned.is_ok() {
                open.insert(device.path);
            }
        }
        std::thread::sleep(RESCAN);
    }
}

/// Lê até o aparelho sair. O que estava apertado nele é solto.
fn read(mut device: impl Read, sender: &Sender<Message>) {
    let mut held: HashSet<u16> = HashSet::new();
    let mut event = [0u8; EVENT_SIZE];
    while device.read_exact(&mut event).is_ok() {
        let Some((code, down)) = parse(&event) else {
            continue;
        };
        let Some(input) = input(code) else { continue };
        if down {
            held.insert(code);
        } else {
            held.remove(&code);
        }
        if sender.send(Message::Input(input, down)).is_err() {
            return;
        }
    }
    for input in held.into_iter().filter_map(input) {
        let _ = sender.send(Message::Input(input, false));
    }
}

/// O código e se apertou. A repetição (valor 2) não interessa.
fn parse(event: &[u8; EVENT_SIZE]) -> Option<(u16, bool)> {
    let kind = u16::from_ne_bytes([event[16], event[17]]);
    let code = u16::from_ne_bytes([event[18], event[19]]);
    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
    match (kind, value) {
        (EV_KEY, 0) => Some((code, false)),
        (EV_KEY, 1) => Some((code, true)),
        _ => None,
    }
}

fn input(code: u16) -> Option<Input> {
    keys::from_kernel(code)
        .map(Input::Key)
        .or_else(|| keys::mouse_from_kernel(code).map(Input::Mouse))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::MouseButton;

    fn event(kind: u16, code: u16, value: i32) -> Vec<u8> {
        let mut bytes = vec![0u8; 16];
        bytes.extend(kind.to_ne_bytes());
        bytes.extend(code.to_ne_bytes());
        bytes.extend(value.to_ne_bytes());
        bytes
    }

    #[test]
    fn le_teclas_e_botoes_e_solta_o_que_sobrou_ao_desligar() {
        // O V aperta, repete e solta; o botão lateral aperta e o mouse é desligado.
        let stream = [
            event(EV_KEY, 47, 1),
            event(0, 0, 0),
            event(EV_KEY, 47, 2),
            event(EV_KEY, 47, 0),
            event(EV_KEY, 0x113, 1),
        ]
        .concat();
        let (sender, receiver) = std::sync::mpsc::channel();
        read(stream.as_slice(), &sender);
        drop(sender);
        let got: Vec<(Input, bool)> = receiver
            .into_iter()
            .filter_map(|message| match message {
                Message::Input(input, down) => Some((input, down)),
                _ => None,
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (Input::Key(0x56), true),
                (Input::Key(0x56), false),
                (Input::Mouse(MouseButton::X1), true),
                (Input::Mouse(MouseButton::X1), false),
            ]
        );
    }

    #[test]
    fn reconhece_teclado_e_mouse_pelo_bitmap_do_kernel() {
        let keyboard = "10000 0 0 0 0 7 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe";
        let mouse = "1f0000 0 0 0 0";
        assert!(has_key(keyboard, KEY_A));
        assert!(!has_key(mouse, KEY_A));
        assert!(has_key(mouse, BTN_LEFT));
        assert!(!has_key("", KEY_A));
    }
}
