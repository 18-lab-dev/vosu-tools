//! Per-band onset strength of a song, used to weigh which rows of a chart are
//! musically accented. Original vosu-tools code; method and parameters are in
//! tools/practice/PROVENANCE.md ("Key conversion").
//!
//! Band-wise energy flux (Klapuri 1999; Bello et al. 2005): three RBJ biquad
//! bands (kick/bass, snare/vocal body, hats/cymbals), log-compressed RMS over
//! 5 ms hops and the half-wave rectified rise against the mean of the previous
//! 30 ms. An FFT spectral flux would need a new dependency for no gain at this
//! resolution: only the accent of rows the chart already places is needed.
use crate::audio::Audio;

/// Hop between envelope frames.
pub const HOP_MS: f64 = 5.0;
/// Reference frames the rise is measured against.
const LAG: usize = 6;
/// Weights of the low, mid and high bands in [`Onsets::strength`].
const BAND_WEIGHTS: [f64; 3] = [0.45, 0.35, 0.2];

#[derive(Clone, Debug)]
pub struct Onsets {
    /// Rectified rise per band and hop, each band scaled so its 99th
    /// percentile is 1.
    bands: [Vec<f32>; 3],
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}
impl Biquad {
    /// RBJ Audio EQ Cookbook low-pass, band-pass (constant 0 dB peak) and
    /// high-pass sections.
    fn new(kind: u8, frequency: f64, q: f64, sample_rate: f64) -> Self {
        let w = std::f64::consts::TAU * frequency / sample_rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let (b, a0, a) = match kind {
            0 => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                1.0 + alpha,
                [-2.0 * cos, 1.0 - alpha],
            ),
            1 => ([alpha, 0.0, -alpha], 1.0 + alpha, [-2.0 * cos, 1.0 - alpha]),
            _ => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                1.0 + alpha,
                [-2.0 * cos, 1.0 - alpha],
            ),
        };
        Self {
            b: b.map(|v| v / a0),
            a: a.map(|v| v / a0),
            z: [0.0; 2],
        }
    }
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

impl Onsets {
    pub fn analyse(audio: &Audio) -> Self {
        let rate = f64::from(audio.sample_rate);
        let len = audio.channels.iter().map(Vec::len).min().unwrap_or(0);
        let hop = ((rate * HOP_MS / 1000.0).round() as usize).max(1);
        let nyquist = rate / 2.0;
        let mut filters = [
            Biquad::new(0, 150.0_f64.min(nyquist * 0.9), 0.707, rate),
            Biquad::new(1, 700.0_f64.min(nyquist * 0.9), 0.7, rate),
            Biquad::new(2, 5000.0_f64.min(nyquist * 0.9), 0.707, rate),
        ];
        let frames = len / hop;
        let mut energy = [vec![0.0f32; frames], vec![0.0; frames], vec![0.0; frames]];
        let scale = 1.0 / audio.channels.len() as f64;
        let mut sums = [0.0f64; 3];
        for i in 0..frames * hop {
            let x = audio.channels.iter().map(|c| f64::from(c[i])).sum::<f64>() * scale;
            for (band, filter) in filters.iter_mut().enumerate() {
                let y = filter.run(x);
                sums[band] += y * y;
            }
            if (i + 1) % hop == 0 {
                for band in 0..3 {
                    let rms = (sums[band] / hop as f64).sqrt();
                    energy[band][i / hop] = (1.0 + 1000.0 * rms).ln() as f32;
                    sums[band] = 0.0;
                }
            }
        }
        let bands = energy.map(|e| {
            let mut rise = vec![0.0f32; e.len()];
            for i in LAG..e.len() {
                let reference = e[i - LAG..i].iter().sum::<f32>() / LAG as f32;
                rise[i] = (e[i] - reference).max(0.0);
            }
            let mut sorted: Vec<f32> = rise.iter().copied().filter(|v| *v > 0.0).collect();
            sorted.sort_by(f32::total_cmp);
            let top = sorted
                .get(sorted.len().saturating_sub(1) * 99 / 100)
                .copied()
                .unwrap_or(0.0);
            if top > 0.0 {
                for v in &mut rise {
                    *v = (*v / top).min(1.5);
                }
            }
            rise
        });
        Self { bands }
    }

    /// Weighted band onset strength around `time_ms`: the strongest rise
    /// within ±30 ms, which absorbs chart offset and envelope smearing.
    pub fn strength(&self, time_ms: f64) -> f64 {
        let frames = self.bands[0].len();
        if frames == 0 {
            return 0.0;
        }
        let at = |t: f64| ((t / HOP_MS).round().max(0.0) as usize).min(frames - 1);
        let (lo, hi) = (at(time_ms - 30.0), at(time_ms + 30.0));
        self.bands
            .iter()
            .zip(BAND_WEIGHTS)
            .map(|(band, w)| w * f64::from(band[lo..=hi].iter().copied().fold(0.0, f32::max)))
            .sum()
    }
}
