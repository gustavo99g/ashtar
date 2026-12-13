//! O `ERROR failed to negotiate the publisher` do fim da transmissão (decisão 4 da v1.0).
//!
//! Quando a `:screen` sai da sala, a biblioteca da LiveKit ainda tenta renegociar o publicador
//! com a conexão já fechada e registra o erro, em toda transmissão que acaba. Ele é inofensivo,
//! mas um `ERROR` no log de toda noite esconde os que importam. A biblioteca não muda: aqui,
//! [`ending`] abre uma janela curta em que essa linha some do log (o `debug!` do nosso lado diz
//! que ela era esperada). Fora dessa janela, o erro continua `ERROR`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

/// Quanto tempo depois de a `:screen` sair o erro ainda é esperado (a renegociação é atrasada).
const WINDOW: Duration = Duration::from_secs(5);

/// O começo da linha que a LiveKit registra.
const MESSAGE: &str = "failed to negotiate the publisher";

/// Até quando (em milissegundos desde [`epoch`]) o erro é esperado. Zero: nunca.
static UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

/// A sessão da tela está saindo da sala (parou por pedido, a fonte fechou ou a conexão caiu): o
/// erro da renegociação nos próximos segundos é esperado.
pub fn ending() {
    UNTIL_MS.store(now_ms() + WINDOW.as_millis() as u64, Ordering::Relaxed);
    tracing::debug!(
        target: "media",
        "a :screen está saindo: o \"{MESSAGE}\" da LiveKit nos próximos segundos é esperado"
    );
}

fn in_window() -> bool {
    now_ms() < UNTIL_MS.load(Ordering::Relaxed)
}

/// Procura a mensagem nos campos do evento (`message`, como o `log` da LiveKit chega).
struct FindMessage(bool);

impl Visit for FindMessage {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" && value.starts_with(MESSAGE) {
            self.0 = true;
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" && format!("{value:?}").starts_with(MESSAGE) {
            self.0 = true;
        }
    }
}

/// A camada que tira o erro esperado do log (do terminal e do arquivo).
pub struct QuietEnding;

impl<S: Subscriber> Layer<S> for QuietEnding {
    fn event_enabled(&self, event: &Event<'_>, _ctx: Context<'_, S>) -> bool {
        let meta = event.metadata();
        if *meta.level() != Level::ERROR || !meta.target().starts_with("livekit") || !in_window() {
            return true;
        }
        let mut found = FindMessage(false);
        event.record(&mut found);
        !found.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use tracing_subscriber::prelude::*;

    /// Conta os eventos que passaram.
    struct Count(Arc<AtomicUsize>);

    impl<S: Subscriber> Layer<S> for Count {
        fn on_event(&self, _event: &Event<'_>, _ctx: Context<'_, S>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn passed(emit: impl FnOnce()) -> usize {
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = tracing_subscriber::registry()
            .with(QuietEnding)
            .with(Count(Arc::clone(&count)));
        tracing::subscriber::with_default(subscriber, emit);
        count.load(Ordering::Relaxed)
    }

    #[test]
    fn o_erro_esperado_some_so_na_janela_e_so_ele_e_ending_abre_a_janela() {
        UNTIL_MS.store(0, Ordering::Relaxed);
        let negotiate = || {
            tracing::error!(
                target: "livekit::rtc_engine::rtc_session",
                "failed to negotiate the publisher: {:?}",
                "closed"
            );
        };
        // Fora da janela, continua ERROR.
        assert_eq!(passed(negotiate), 1);

        UNTIL_MS.store(now_ms() + 60_000, Ordering::Relaxed);
        assert_eq!(passed(negotiate), 0);
        // Outro erro da LiveKit, e o mesmo texto de outro lugar, passam.
        assert_eq!(
            passed(|| tracing::error!(target: "livekit::room", "signal closed")),
            1
        );
        assert_eq!(
            passed(|| tracing::error!(target: "media", "failed to negotiate the publisher")),
            1
        );
        assert_eq!(
            passed(|| tracing::warn!(
                target: "livekit::rtc_engine::rtc_session",
                "failed to negotiate the publisher"
            )),
            1
        );

        // O `ending` abre a janela (no mesmo teste: o estado é global).
        UNTIL_MS.store(0, Ordering::Relaxed);
        assert!(!in_window());
        ending();
        assert!(in_window());
        UNTIL_MS.store(0, Ordering::Relaxed);
    }
}
