//! O mesmo atalho pode chegar por dois caminhos no Linux: do compositor e da janela em foco. Aqui
//! ele conta uma vez.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::combo::Event;

/// Um segundo aviso do mesmo aperto, pelo outro caminho, chega dentro disto.
const ECHO: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Keys,
    Portal,
}

#[derive(Debug, Default)]
pub struct Merge {
    /// Quem está segurando cada atalho.
    held: HashMap<String, HashSet<Source>>,
    last_press: HashMap<String, (Source, Instant)>,
}

impl Merge {
    /// Se o evento vai para o app.
    pub fn passes(&mut self, event: &Event, source: Source, now: Instant) -> bool {
        match event {
            Event::Recorded(_) => true,
            Event::Pressed(id) => {
                let echo = self
                    .last_press
                    .get(id)
                    .is_some_and(|(by, at)| *by != source && now.duration_since(*at) < ECHO);
                if echo && !self.held.contains_key(id) {
                    // O outro caminho já apertou e soltou: este é o mesmo aperto, atrasado.
                    return false;
                }
                let holders = self.held.entry(id.clone()).or_default();
                let first = holders.is_empty();
                holders.insert(source);
                if first {
                    self.last_press.insert(id.clone(), (source, now));
                }
                first
            }
            Event::Released(id) => {
                let Some(holders) = self.held.get_mut(id) else {
                    return false;
                };
                if !holders.remove(&source) || !holders.is_empty() {
                    return false;
                }
                self.held.remove(id);
                true
            }
        }
    }

    /// O que `source` segura agora, como "soltou".
    pub fn held_by(&self, source: Source) -> Vec<Event> {
        self.held
            .iter()
            .filter(|(_, holders)| holders.contains(&source))
            .map(|(id, _)| Event::Released(id.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed() -> Event {
        Event::Pressed("mute".into())
    }

    fn released() -> Event {
        Event::Released("mute".into())
    }

    #[test]
    fn um_caminho_so_passa_tudo_mesmo_apertando_rapido() {
        let (mut merge, now) = (Merge::default(), Instant::now());
        for _ in 0..3 {
            assert!(merge.passes(&pressed(), Source::Keys, now));
            assert!(merge.passes(&released(), Source::Keys, now));
        }
    }

    #[test]
    fn os_dois_caminhos_contam_uma_vez() {
        let (mut merge, now) = (Merge::default(), Instant::now());
        assert!(merge.passes(&pressed(), Source::Portal, now));
        assert!(!merge.passes(&pressed(), Source::Keys, now));
        assert!(!merge.passes(&released(), Source::Keys, now));
        assert!(merge.passes(&released(), Source::Portal, now));
        // O eco que chega depois de tudo solto também não conta.
        assert!(!merge.passes(&pressed(), Source::Keys, now + ECHO / 2));
        assert!(!merge.passes(&released(), Source::Keys, now + ECHO / 2));
        assert!(merge.passes(&pressed(), Source::Keys, now + ECHO * 2));
    }

    #[test]
    fn o_portal_que_cai_solta_o_que_segurava() {
        let (mut merge, now) = (Merge::default(), Instant::now());
        merge.passes(&pressed(), Source::Portal, now);
        let events = merge.held_by(Source::Portal);
        assert_eq!(events, vec![released()]);
        assert!(merge.passes(&events[0], Source::Portal, now));
        assert!(merge.held_by(Source::Portal).is_empty());
    }
}
