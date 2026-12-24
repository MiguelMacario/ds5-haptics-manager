//! Energy per frequency band, without an FFT: a cascade of one-pole
//! low-passes, where what each stage removes is the band above its cutoff.
//!
//! Nine numbers and one derived from them, the spectral [`BandBank::tilt`].
//! It describes where the energy is; it does not claim what the sound is.
//!
//! Ported from `core/dsp/bands.py`.

use super::envelope::{one_pole_alpha, SILENCE};

const CUTOFFS: [f64; 8] = [8000.0, 4000.0, 2000.0, 1000.0, 500.0, 250.0, 120.0, 60.0];
pub const BANDS: usize = CUTOFFS.len() + 1;
const TOP_HZ: f64 = 24000.0;
const BOTTOM_HZ: f64 = 20.0;

#[derive(Debug, Clone)]
pub struct BandBank {
    alphas: [f64; CUTOFFS.len()],
    state: [f64; CUTOFFS.len()],
    /// RMS per band, from the highest to the lowest.
    pub energy: [f64; BANDS],
    /// Centre of each band, in octaves.
    octaves: [f64; BANDS],
}

impl BandBank {
    pub fn new(rate: f64) -> BandBank {
        let mut edges = [0.0; BANDS + 1];
        edges[0] = (rate / 2.0).min(TOP_HZ);
        edges[1..BANDS].copy_from_slice(&CUTOFFS);
        edges[BANDS] = BOTTOM_HZ;
        BandBank {
            alphas: CUTOFFS.map(|f| one_pole_alpha(f, rate)),
            state: [0.0; CUTOFFS.len()],
            energy: [0.0; BANDS],
            octaves: std::array::from_fn(|i| (edges[i] * edges[i + 1]).sqrt().log2()),
        }
    }

    pub fn feed(&mut self, mono: &[f32]) {
        if mono.is_empty() {
            return;
        }
        let mut sums = [0.0; BANDS];
        for &x in mono {
            let mut rest = x as f64;
            for ((state, alpha), sum) in self.state.iter_mut().zip(&self.alphas).zip(&mut sums) {
                *state += alpha * (rest - *state);
                let band = rest - *state;
                *sum += band * band;
                rest = *state;
            }
            sums[BANDS - 1] += rest * rest;
        }
        self.energy = sums.map(|s| (s / mono.len() as f64).sqrt());
    }

    /// `(low, mid, high)`: below 250 Hz, 250 Hz to 2 kHz (voices), above.
    pub fn groups(&self) -> (f64, f64, f64) {
        let sum = |range: std::ops::Range<usize>| self.energy[range].iter().sum();
        (sum(6..9), sum(3..6), sum(0..3))
    }

    /// -1 (all bass) to +1 (all treble): the spectral centroid over octaves,
    /// weighted by energy.
    pub fn tilt(&self) -> f64 {
        let (high, low) = (self.octaves[0], self.octaves[BANDS - 1]);
        let (middle, half_span) = (0.5 * (high + low), 0.5 * (high - low));
        let weight: f64 = self.energy.iter().map(|e| e * e).sum();
        if weight <= SILENCE * SILENCE {
            return 0.0;
        }
        let centroid = self.energy.iter().zip(&self.octaves).map(|(e, o)| e * e * o).sum::<f64>() / weight;
        ((centroid - middle) / half_span).clamp(-1.0, 1.0)
    }
}
