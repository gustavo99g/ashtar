//! Os últimos minutos do áudio da transmissão, na memória (decisão 5 do plano da v1.1).
//!
//! O áudio da captura chega sem horário: o [`AudioRing`] marca o fim de cada pacote com o
//! relógio do sistema (o mesmo do horário dos frames de vídeo) e guarda as amostras em `i16`
//! (2 min em estéreo a 48 kHz são 23 MB). Um buraco maior que [`GAP`] entre um pacote e outro
//! (a captura parou e voltou) vira silêncio, para o áudio não adiantar em relação ao vídeo.
//!
//! O [`AudioTee`] fica na frente do destino de verdade (a LiveKit): copia cada pacote para o anel
//! e repassa o mesmo pacote adiante.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::media::{AudioSink, SinkStatus, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};

/// Um buraco acima disso entre dois pacotes vira silêncio.
const GAP: Duration = Duration::from_millis(200);

/// Amostras por segundo, somando os canais.
const PER_SECOND: i64 = AUDIO_SAMPLE_RATE as i64 * AUDIO_CHANNELS as i64;

/// O relógio dos frames: microssegundos desde 1970.
pub fn now_us() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_micros() as i64)
}

/// Quantos microssegundos duram `samples` amostras intercaladas.
fn duration_us(samples: usize) -> i64 {
    samples as i64 * 1_000_000 / PER_SECOND
}

/// Quantas amostras intercaladas (sempre um múltiplo dos canais) cabem em `us`.
fn samples_in(us: i64) -> usize {
    let frames = us.max(0) * i64::from(AUDIO_SAMPLE_RATE) / 1_000_000;
    frames as usize * AUDIO_CHANNELS
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

pub struct AudioRing {
    samples: VecDeque<i16>,
    capacity: usize,
    /// O horário do fim da última amostra guardada.
    end_us: Option<i64>,
}

impl AudioRing {
    pub fn new(keep: Duration) -> Self {
        let capacity = samples_in(keep.as_micros() as i64);
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
            end_us: None,
        }
    }

    /// Guarda `samples`, que acabaram de chegar em `now_us`.
    pub fn push_at(&mut self, samples: &[f32], now_us: i64) {
        if let Some(end) = self.end_us {
            let expected = end + duration_us(samples.len());
            let late = now_us - expected;
            if late > GAP.as_micros() as i64 {
                let silence = samples_in(late).min(self.capacity);
                self.extend(std::iter::repeat_n(0, silence));
            }
        }
        self.extend(samples.iter().copied().map(to_i16));
        self.end_us = Some(now_us);
    }

    fn extend(&mut self, samples: impl Iterator<Item = i16>) {
        for sample in samples {
            if self.samples.len() == self.capacity {
                self.samples.pop_front();
            }
            self.samples.push_back(sample);
        }
        // Sempre começar num par esquerdo-direito.
        while !self.samples.len().is_multiple_of(AUDIO_CHANNELS) {
            self.samples.pop_front();
        }
    }

    /// As amostras de `from_us` a `to_us`, com silêncio onde o anel não tem nada. `None` se
    /// nunca chegou áudio (o clipe sai sem a trilha).
    pub fn range(&self, from_us: i64, to_us: i64) -> Option<Vec<i16>> {
        let end = self.end_us?;
        let start = end - duration_us(self.samples.len());
        let wanted = samples_in(to_us - from_us);
        let mut out = Vec::with_capacity(wanted);
        // Antes do que o anel guarda: silêncio.
        let before = samples_in(start - from_us).min(wanted);
        out.resize(before, 0);
        let skip = samples_in(from_us - start);
        out.extend(
            self.samples
                .iter()
                .skip(skip)
                .take(wanted - out.len())
                .copied(),
        );
        // Depois do fim (o áudio parou antes do vídeo): silêncio.
        out.resize(wanted, 0);
        Some(out)
    }
}

/// O anel compartilhado entre a captura de áudio e o corte.
pub type SharedRing = Arc<Mutex<AudioRing>>;

/// Repassa o áudio para `inner` e guarda uma cópia no anel.
pub struct AudioTee<S> {
    inner: S,
    ring: SharedRing,
}

impl<S> AudioTee<S> {
    pub fn new(inner: S, ring: SharedRing) -> Self {
        Self { inner, ring }
    }
}

impl<S: AudioSink> AudioSink for AudioTee<S> {
    fn push(&mut self, samples: &[f32]) -> SinkStatus {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_at(samples, now_us());
        self.inner.push(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 ms de estéreo a 48 kHz.
    const PACKET: usize = 960;

    #[test]
    fn a_range_comes_back_in_order() {
        let mut ring = AudioRing::new(Duration::from_secs(1));
        // 30 pacotes de 10 ms, de 0 a 300 ms; o pacote n vale n / 100.
        for n in 0..30 {
            let value = n as f32 / 100.0;
            ring.push_at(&[value; PACKET], (n + 1) * 10_000);
        }
        let out = ring.range(100_000, 120_000).unwrap();
        assert_eq!(out.len(), 2 * PACKET);
        assert_eq!(out[0], to_i16(0.10));
        assert_eq!(out[PACKET], to_i16(0.11));
    }

    #[test]
    fn missing_parts_are_silence() {
        let mut ring = AudioRing::new(Duration::from_secs(1));
        ring.push_at(&[0.5; PACKET], 110_000); // 100 a 110 ms
        let out = ring.range(90_000, 130_000).unwrap();
        assert_eq!(out.len(), 4 * PACKET);
        assert!(out[..PACKET].iter().all(|&s| s == 0));
        assert!(out[PACKET..2 * PACKET].iter().all(|&s| s == to_i16(0.5)));
        assert!(out[2 * PACKET..].iter().all(|&s| s == 0));
    }

    #[test]
    fn a_gap_becomes_silence() {
        let mut ring = AudioRing::new(Duration::from_secs(2));
        ring.push_at(&[0.5; PACKET], 10_000);
        // Meio segundo sem nada, e outro pacote.
        ring.push_at(&[0.5; PACKET], 520_000);
        let out = ring.range(0, 520_000).unwrap();
        assert_eq!(out[0], to_i16(0.5));
        // No meio do buraco, silêncio; no fim, o pacote novo.
        assert_eq!(out[samples_in(250_000)], 0);
        assert_eq!(*out.last().unwrap(), to_i16(0.5));
    }

    #[test]
    fn the_ring_keeps_only_the_newest() {
        let mut ring = AudioRing::new(Duration::from_millis(100));
        for n in 0..50 {
            ring.push_at(&[n as f32 / 100.0; PACKET], (n + 1) * 10_000);
        }
        assert_eq!(ring.samples.len(), samples_in(100_000));
        let out = ring.range(490_000, 500_000).unwrap();
        assert_eq!(out[0], to_i16(0.49));
    }

    #[test]
    fn no_audio_means_no_track() {
        assert!(AudioRing::new(Duration::from_secs(1))
            .range(0, 1000)
            .is_none());
    }
}
