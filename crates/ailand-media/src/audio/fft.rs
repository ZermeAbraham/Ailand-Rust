//! Pure Rust 256-point Radix-2 FFT + periodic Hann window + 5 log bands
//! dynamically scaled to the effective sample rate (44.1 kHz, 48 kHz, etc.).

pub const FFT_SIZE: usize = 256;

pub(super) struct SpectrumAnalyzer {
    ring: [f32; FFT_SIZE],
    write_pos: usize,
    re: [f32; FFT_SIZE],
    im: [f32; FFT_SIZE],
    hann: [f32; FFT_SIZE],
    ranges: [(usize, usize); 5],
    trio_agc: [f32; 3],
}

fn compute_bin_ranges(effective_rate_hz: f32) -> [(usize, usize); 5] {
    let sr = if effective_rate_hz.is_finite() && effective_rate_hz >= 4_000.0 {
        effective_rate_hz
    } else {
        16_000.0
    };
    let hz_per_bin = sr / FFT_SIZE as f32;
    let nyquist_bin = FFT_SIZE / 2 - 2;
    const EDGES_HZ: [f32; 6] = [62.5, 125.0, 250.0, 625.0, 2_000.0, 7_900.0];
    let mut bins = [0usize; 6];
    for (i, &hz) in EDGES_HZ.iter().enumerate() {
        bins[i] = ((hz / hz_per_bin).round() as usize).clamp(1, nyquist_bin);
    }
    let mut ranges = [(1usize, 2usize); 5];
    let mut prev_hi = 1usize;
    for b in 0..5 {
        let lo = bins[b].max(prev_hi).min(nyquist_bin - 1);
        let hi = bins[b + 1].max(lo + 1).min(nyquist_bin);
        ranges[b] = (lo, hi);
        prev_hi = hi;
    }
    ranges
}

impl SpectrumAnalyzer {
    pub fn with_sample_rate(effective_rate_hz: f32) -> Self {
        let mut hann = [0.0f32; FFT_SIZE];
        for (i, w) in hann.iter_mut().enumerate() {
            // Periodic Hann window for minimal spectral leakage in DFT frames.
            *w = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / FFT_SIZE as f32).cos());
        }
        Self {
            ring: [0.0; FFT_SIZE],
            write_pos: 0,
            re: [0.0; FFT_SIZE],
            im: [0.0; FFT_SIZE],
            hann,
            ranges: compute_bin_ranges(effective_rate_hz),
            trio_agc: [0.09, 0.075, 0.055],
        }
    }

    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_sample_rate(16_000.0)
    }

    #[inline]
    pub fn push_sample(&mut self, s: f32) {
        let clean = if s.is_finite() {
            s.clamp(-4.0, 4.0)
        } else {
            0.0
        };
        self.ring[self.write_pos] = clean;
        self.write_pos = (self.write_pos + 1) & (FFT_SIZE - 1);
    }

    pub fn decay_silence(&mut self) {
        const FLOORS: [f32; 3] = [0.045, 0.038, 0.030];
        for i in 0..3 {
            self.trio_agc[i] = (self.trio_agc[i] * 0.97).max(FLOORS[i]);
        }
    }

    /// Computes 5 normalized frequency bands (`0.0..=1.0`). Returns `[0.0; 5]` on silence.
    pub fn compute_bands(&mut self) -> [f32; 5] {
        let mut sum_sq = 0.0f32;
        for i in 0..FFT_SIZE {
            let s = self.ring[(self.write_pos + i) & (FFT_SIZE - 1)];
            sum_sq += s * s;
            self.re[i] = s * self.hann[i];
            self.im[i] = 0.0;
        }
        let rms = (sum_sq / FFT_SIZE as f32).sqrt();
        if !rms.is_finite() || rms < 0.0025 {
            self.decay_silence();
            return [0.0; 5];
        }

        fft_radix2_inplace(&mut self.re, &mut self.im);

        const WEIGHTS: [f32; 5] = [0.95, 1.08, 1.22, 1.44, 1.92];
        let mut raw = [0.0f32; 5];
        for (b, (&(lo, hi), &wt)) in self.ranges.iter().zip(WEIGHTS.iter()).enumerate() {
            let mut acc_sq = 0.0f32;
            let count = (hi - lo).max(1) as f32;
            for k in lo..hi {
                let re = self.re[k];
                let im = self.im[k];
                acc_sq += re * re + im * im;
            }
            let val = (acc_sq / count).sqrt() * (2.0 / FFT_SIZE as f32) * wt;
            raw[b] = if val.is_finite() { val } else { 0.0 };
        }

        let raw_trio = [
            raw[0].max(raw[1] * 0.92),
            raw[2] * 0.44 + raw[3] * 0.56,
            raw[4],
        ];
        const FLOORS: [f32; 3] = [0.045, 0.038, 0.030];
        let mut trio_scale = [1.0f32; 3];
        for i in 0..3 {
            let rv = raw_trio[i];
            let mut r = self.trio_agc[i];
            if rv > r {
                r += (rv - r) * 0.34;
            } else {
                r += (rv.max(FLOORS[i]) - r) * 0.025;
            }
            self.trio_agc[i] = r.max(FLOORS[i]);
            trio_scale[i] = 1.0 / self.trio_agc[i];
        }

        let mut out = [0.0f32; 5];
        let agc_idx = [0usize, 0, 1, 1, 2];
        for i in 0..5 {
            let v = (raw[i] * trio_scale[agc_idx[i]]).powf(0.78);
            out[i] = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        }
        out
    }
}

fn fft_radix2_inplace(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE]) {
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= FFT_SIZE {
        let ang = -std::f32::consts::TAU / len as f32;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let half = len / 2;
        let mut i = 0;
        while i < FFT_SIZE {
            let (mut w_re, mut w_im) = (1.0f32, 0.0f32);
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_detects_bass_sine_and_gates_silence() {
        let mut an = SpectrumAnalyzer::new();
        assert_eq!(an.compute_bands(), [0.0; 5]);
        // ~125 Hz at 16 kHz (62.5 Hz/bin) lands cleanly in bin 2 (Bass band 2..4).
        for n in 0..FFT_SIZE {
            an.push_sample((std::f32::consts::TAU * 2.0 * n as f32 / FFT_SIZE as f32).sin() * 0.5);
        }
        let bands = an.compute_bands();
        assert!(bands[1] > 0.7 && bands[1] > bands[4], "unexpected bands: {bands:?}");
    }

    #[test]
    fn fft_scales_bins_for_44k_and_sanitizes_non_finite_samples() {
        let r_16k = compute_bin_ranges(16_000.0);
        let r_22k = compute_bin_ranges(22_050.0); // 44.1 kHz / 2
        assert!(r_22k[4].1 < r_16k[4].1, "22.05 kHz must use fewer bins for 7.9 kHz: {r_22k:?} vs {r_16k:?}");

        let mut an = SpectrumAnalyzer::with_sample_rate(22_050.0);
        for _ in 0..FFT_SIZE {
            an.push_sample(f32::NAN);
        }
        assert_eq!(an.compute_bands(), [0.0; 5]);
        for _ in 0..FFT_SIZE {
            an.push_sample(f32::INFINITY);
        }
        let bands = an.compute_bands();
        assert!(bands.iter().all(|b| b.is_finite() && (0.0..=1.0).contains(b)));
    }
}
