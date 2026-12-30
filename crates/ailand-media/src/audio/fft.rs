//! Pure Rust 256-point Radix-2 FFT + Hann window + 5 log bands (16 kHz / 62.5 Hz per bin)
//! with independent bass/mid/high adaptive AGC and silence gate (1:1 parity with Python).

pub const FFT_SIZE: usize = 256;

pub(super) struct SpectrumAnalyzer {
    ring: [f32; FFT_SIZE],
    write_pos: usize,
    re: [f32; FFT_SIZE],
    im: [f32; FFT_SIZE],
    hann: [f32; FFT_SIZE],
    trio_agc: [f32; 3],
}

impl SpectrumAnalyzer {
    pub fn new() -> Self {
        let mut hann = [0.0f32; FFT_SIZE];
        for (i, w) in hann.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (FFT_SIZE - 1) as f32).cos());
        }
        Self {
            ring: [0.0; FFT_SIZE],
            write_pos: 0,
            re: [0.0; FFT_SIZE],
            im: [0.0; FFT_SIZE],
            hann,
            trio_agc: [0.09, 0.075, 0.055],
        }
    }

    #[inline]
    pub fn push_sample(&mut self, s: f32) {
        self.ring[self.write_pos] = s;
        self.write_pos = (self.write_pos + 1) & (FFT_SIZE - 1);
    }

    pub fn decay_silence(&mut self) {
        const FLOORS: [f32; 3] = [0.045, 0.038, 0.030];
        for i in 0..3 {
            self.trio_agc[i] = (self.trio_agc[i] * 0.97).max(FLOORS[i]);
        }
    }

    /// Computes 5 normalized frequency bands (`0.0..=1.0`) for a ~16 kHz downsampled ring.
    /// Returns `[0.0; 5]` on silence. Bass (0..2), Mid (2..4), and High (4) use independent AGC.
    pub fn compute_bands(&mut self) -> [f32; 5] {
        let mut sum_sq = 0.0f32;
        for i in 0..FFT_SIZE {
            let s = self.ring[(self.write_pos + i) & (FFT_SIZE - 1)];
            sum_sq += s * s;
            self.re[i] = s * self.hann[i];
            self.im[i] = 0.0;
        }
        let rms = (sum_sq / FFT_SIZE as f32).sqrt();
        if rms < 0.0025 {
            self.decay_silence();
            return [0.0; 5];
        }

        fft_radix2_inplace(&mut self.re, &mut self.im);

        // Bin ranges at ~16 kHz effective rate (62.5 Hz/bin):
        // Band 0: Sub-bass/Kick (~62–125 Hz), Band 1: Bass (~125–250 Hz),
        // Band 2: Low-Mid (~250–625 Hz), Band 3: Mid/Vocals (~625–2000 Hz),
        // Band 4: Highs/Air (~2000–7900 Hz).
        const RANGES: [(usize, usize); 5] = [(1, 2), (2, 4), (4, 10), (10, 32), (32, 126)];
        const WEIGHTS: [f32; 5] = [0.95, 1.08, 1.22, 1.44, 1.92];

        let mut raw = [0.0f32; 5];
        for (b, (&(lo, hi), &wt)) in RANGES.iter().zip(WEIGHTS.iter()).enumerate() {
            let mut acc_sq = 0.0f32;
            let count = (hi - lo).max(1) as f32;
            for k in lo..hi {
                let re = self.re[k];
                let im = self.im[k];
                acc_sq += re * re + im * im;
            }
            raw[b] = (acc_sq / count).sqrt() * (2.0 / FFT_SIZE as f32) * wt;
        }

        // Independent adaptive AGC for bass, mid, and high (matches Python `_trio_agc`).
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

        [
            (raw[0] * trio_scale[0]).powf(0.78).clamp(0.0, 1.0),
            (raw[1] * trio_scale[0]).powf(0.78).clamp(0.0, 1.0),
            (raw[2] * trio_scale[1]).powf(0.78).clamp(0.0, 1.0),
            (raw[3] * trio_scale[1]).powf(0.78).clamp(0.0, 1.0),
            (raw[4] * trio_scale[2]).powf(0.78).clamp(0.0, 1.0),
        ]
    }
}

fn fft_radix2_inplace(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE]) {
    // Bit-reversal permutation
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
    // Cooley-Tukey iterative butterflies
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
}
