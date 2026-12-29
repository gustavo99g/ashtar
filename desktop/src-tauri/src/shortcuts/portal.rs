//! Os atalhos pelo portal do sistema (`org.freedesktop.portal.GlobalShortcuts`): no Wayland, só o
//! compositor vê as teclas dos outros programas, e ele avisa o app quando a combinação combinada é
//! apertada e solta.
//!
//! - Uma sessão do portal aceita a lista de atalhos uma vez só; mudar a lista pede uma sessão nova.
//! - O id leva a combinação junto (`mute:CTRL+SHIFT+m`): o compositor guarda a tecla aprovada por
//!   id e ignoraria uma troca feita no Ashtar. Assim, uma combinação nova pede aprovação de novo, e
//!   voltar para uma antiga não.
//! - Gravando, a sessão fecha: senão o compositor engoliria a combinação que já é atalho.

use std::collections::HashSet;
use std::sync::mpsc::Sender;
use std::time::Duration;

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::desktop::Session;
use futures_util::{Stream, StreamExt};
use tauri::async_runtime;
use tokio::sync::watch;

use super::combo::Binding;
use super::{keys, Message};

/// O app manda a lista logo depois de encerrar a gravação: espera assentar antes de pedir.
const SETTLE: Duration = Duration::from_millis(200);
const RETRY: Duration = Duration::from_secs(10);

/// O pedido de agora: a lista, ou `None` enquanto a pessoa grava um atalho.
pub type Wanted = Option<Vec<Binding>>;

pub fn start(sender: Sender<Message>) -> watch::Sender<Wanted> {
    let (wanted, receiver) = watch::channel(None);
    async_runtime::spawn(run(sender, receiver));
    wanted
}

async fn run(sender: Sender<Message>, mut wanted: watch::Receiver<Wanted>) {
    loop {
        tokio::time::sleep(SETTLE).await;
        let bindings = wanted.borrow_and_update().clone();
        let bindings = bindings.unwrap_or_default();
        if bindings.is_empty() {
            let _ = sender.send(Message::PortalBound(Vec::new()));
            if wanted.changed().await.is_err() {
                return;
            }
            continue;
        }
        let served = tokio::select! {
            result = serve(&sender, &bindings) => result,
            changed = wanted.changed() => {
                if changed.is_err() {
                    return;
                }
                let _ = sender.send(Message::PortalLost);
                continue;
            }
        };
        let _ = sender.send(Message::PortalLost);
        match &served {
            Ok(()) => tracing::warn!("o portal encerrou os atalhos"),
            Err(error) => {
                tracing::warn!(%error, "o portal não aceitou os atalhos");
                let _ = sender.send(Message::PortalBound(Vec::new()));
            }
        }
        // O diálogo recusado não volta sozinho: só com uma mudança na lista. O portal que caiu, sim.
        let retry = !matches!(served, Err(ashpd::Error::Response(_)));
        tokio::select! {
            () = tokio::time::sleep(RETRY), if retry => {}
            changed = wanted.changed() => if changed.is_err() { return },
        }
    }
}

/// Fecha a sessão quando a lista muda (o `serve` é abandonado no meio).
struct Open(Option<Session<GlobalShortcuts>>);

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(session) = self.0.take() {
            async_runtime::spawn(async move {
                let _ = session.close().await;
            });
        }
    }
}

async fn serve(sender: &Sender<Message>, bindings: &[Binding]) -> Result<(), ashpd::Error> {
    crate::desktop_entry::register_portal().await;
    let requested: Vec<NewShortcut> = bindings
        .iter()
        .filter_map(|binding| {
            let trigger = keys::portal_trigger(&binding.combo)?;
            Some(
                NewShortcut::new(portal_id(&binding.id, &trigger), description(&binding.id))
                    .preferred_trigger(trigger.as_str()),
            )
        })
        .collect();
    if requested.is_empty() {
        let _ = sender.send(Message::PortalBound(Vec::new()));
        return std::future::pending().await;
    }
    let proxy = GlobalShortcuts::new().await?;
    // Ouvir antes de pedir: nenhum aperto se perde.
    let activated = proxy.receive_activated().await?;
    let deactivated = proxy.receive_deactivated().await?;
    let changed = proxy.receive_shortcuts_changed().await?;
    let open = Open(Some(proxy.create_session(Default::default()).await?));
    let session = open.0.as_ref().expect("a sessão acabou de abrir");
    let mut closed = std::pin::pin!(session.receive_closed().await?);
    let bound = proxy
        .bind_shortcuts(session, &requested, None, Default::default())
        .await?
        .response()?;
    let ids = |shortcuts: &[ashpd::desktop::global_shortcuts::Shortcut]| -> Vec<String> {
        let unique: HashSet<String> = shortcuts
            .iter()
            .filter(|shortcut| !shortcut.trigger_description().is_empty())
            .map(|shortcut| app_id(shortcut.id()).to_owned())
            .collect();
        unique.into_iter().collect()
    };
    let working = ids(bound.shortcuts());
    tracing::info!(
        pedidos = requested.len(),
        aceitos = working.len(),
        "atalhos no portal"
    );
    let _ = sender.send(Message::PortalBound(working));

    enum Signal {
        Key(String, bool),
        Changed(Vec<String>),
    }
    let mut signals = futures_util::stream::select_all([
        boxed(activated.map(|event| Signal::Key(app_id(event.shortcut_id()).into(), true))),
        boxed(deactivated.map(|event| Signal::Key(app_id(event.shortcut_id()).into(), false))),
        boxed(changed.map(move |event| Signal::Changed(ids(event.shortcuts())))),
    ]);
    loop {
        let signal = tokio::select! {
            signal = signals.next() => signal,
            _ = closed.next() => None,
        };
        let Some(signal) = signal else { break };
        let message = match signal {
            Signal::Key(id, pressed) => Message::Portal(id, pressed),
            Signal::Changed(ids) => Message::PortalBound(ids),
        };
        let _ = sender.send(message);
    }
    Ok(())
}

fn boxed<T>(
    stream: impl Stream<Item = T> + Send + 'static,
) -> std::pin::Pin<Box<dyn Stream<Item = T> + Send>> {
    Box::pin(stream)
}

fn portal_id(id: &str, trigger: &str) -> String {
    format!("{id}:{trigger}")
}

fn app_id(portal_id: &str) -> &str {
    portal_id.split(':').next().unwrap_or(portal_id)
}

/// O que a pessoa lê no diálogo do compositor.
fn description(id: &str) -> String {
    match id {
        "mute" => "Desativar microfone",
        "deafen" => "Desativar áudio",
        "ptt" => "Pressionar para falar",
        "answer" => "Atender ligação",
        "decline" => "Recusar ou desligar",
        "screenshot" => "Tirar print da transmissão",
        "clip" => "Clipar transmissão",
        "overlay" => "Abrir o overlay",
        "sound1" => "Tocar o som do lugar 1",
        "sound2" => "Tocar o som do lugar 2",
        "sound3" => "Tocar o som do lugar 3",
        "sound4" => "Tocar o som do lugar 4",
        other => other,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_id_do_portal_leva_a_combinacao_e_volta_ao_do_app() {
        let id = portal_id("mute", "CTRL+SHIFT+m");
        assert_eq!(id, "mute:CTRL+SHIFT+m");
        assert_eq!(app_id(&id), "mute");
    }
}
