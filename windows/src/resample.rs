//! Streaming conversion from the microphone's rate (usually 44.1 or 48 kHz)
//! to Whisper's 16 kHz. A windowed-sinc low-pass removes content above
//! about 7.4 kHz before decimation so it cannot alias into the speech band.

use std::f64::consts::PI;

const PHASES: usize = 256;

pub struct Resampler {
    step: f64,
    half: usize,
    table: Vec<f32>, // PHASES + 1 rows of 2 * half taps
    buffer: Vec<f32>,
    position: f64,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        let step = input_rate as f64 / output_rate as f64;
        // Cutoff in cycles per input sample, a little below the output Nyquist.
        let cutoff = 0.5 * (1.0 / step).min(1.0) * 0.92;
        let half = (12.0 * step.max(1.0)).ceil() as usize;
        let taps = 2 * half;
        let mut table = vec![0f32; (PHASES + 1) * taps];
        for phase in 0..=PHASES {
            let fraction = phase as f64 / PHASES as f64;
            let row = &mut table[phase * taps..(phase + 1) * taps];
            let mut sum = 0.0;
            let mut weights = vec![0f64; taps];
            for (tap, weight) in weights.iter_mut().enumerate() {
                // Distance from the output point to input sample `floor + tap - half + 1`.
                let x = fraction - (tap as f64 - half as f64 + 1.0);
                let sinc = if x.abs() < 1e-9 {
                    1.0
                } else {
                    (2.0 * PI * cutoff * x).sin() / (PI * x) / (2.0 * cutoff)
                };
                let w = x / half as f64;
                let blackman = if w.abs() >= 1.0 {
                    0.0
                } else {
                    0.42 + 0.5 * (PI * w).cos() + 0.08 * (2.0 * PI * w).cos()
                };
                *weight = sinc * blackman;
                sum += *weight;
            }
            for (out, weight) in row.iter_mut().zip(weights) {
                *out = (weight / sum) as f32;
            }
        }
        Self {
            step,
            half,
            table,
            buffer: Vec::new(),
            position: 0.0,
        }
    }

    pub fn is_passthrough(&self) -> bool {
        (self.step - 1.0).abs() < f64::EPSILON
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if self.is_passthrough() {
            output.extend_from_slice(input);
            return;
        }
        if self.buffer.is_empty() && self.position == 0.0 {
            // Prime with silence so the first output sits on the first input sample.
            self.buffer.resize(self.half - 1, 0.0);
            self.position = (self.half - 1) as f64;
        }
        self.buffer.extend_from_slice(input);
        let taps = 2 * self.half;
        loop {
            let floor = self.position.floor() as usize;
            if floor + self.half >= self.buffer.len() {
                break;
            }
            let phase = ((self.position - floor as f64) * PHASES as f64).round() as usize;
            let row = &self.table[phase * taps..(phase + 1) * taps];
            let window = &self.buffer[floor + 1 - self.half..=floor + self.half];
            output.push(row.iter().zip(window).map(|(w, s)| w * s).sum());
            self.position += self.step;
        }
        // Drop input that no future output point can reach.
        let keep_from = (self.position.floor() as usize + 1).saturating_sub(self.half);
        self.buffer.drain(..keep_from);
        self.position -= keep_from as f64;
    }

    /// Emit the remaining output once the input has ended.
    pub fn flush(&mut self, output: &mut Vec<f32>) {
        if !self.is_passthrough() {
            let padding = vec![0f32; self.half + 1];
            self.process(&padding, output);
        }
    }
}

/// Convert a whole clip at once.
pub fn resample(input: &[f32], input_rate: u32, output_rate: u32) -> Vec<f32> {
    let mut resampler = Resampler::new(input_rate, output_rate);
    let mut output =
        Vec::with_capacity(input.len() * output_rate as usize / input_rate as usize + 64);
    resampler.process(input, &mut output);
    resampler.flush(&mut output);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64, seconds: f64) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize)
            .map(|i| (2.0 * PI * hz * i as f64 / rate as f64).sin() as f32 * 0.5)
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn keeps_length_and_speech_band() {
        for rate in [44_100, 48_000, 32_000, 22_050] {
            let input = tone(rate, 1000.0, 1.0);
            let output = resample(&input, rate, 16_000);
            assert!(
                (output.len() as i64 - 16_000).abs() <= 16,
                "{rate}: {} samples",
                output.len()
            );
            let middle = &output[2000..14_000];
            assert!(
                (rms(middle) - 0.3536).abs() < 0.01,
                "{rate}: rms {}",
                rms(middle)
            );
            // Same frequency: compare against an ideal 1 kHz tone at 16 kHz.
            let ideal = tone(16_000, 1000.0, 1.0);
            let error: f32 = middle
                .iter()
                .zip(&ideal[2000..14_000])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(error < 0.02, "{rate}: max error {error}");
        }
    }

    #[test]
    fn removes_content_above_nyquist() {
        // 12 kHz would alias to 4 kHz at 16 kHz without filtering.
        let output = resample(&tone(48_000, 12_000.0, 1.0), 48_000, 16_000);
        assert!(rms(&output[1000..15_000]) < 0.005);
    }

    #[test]
    fn streaming_matches_whole_clip() {
        let input = tone(44_100, 440.0, 0.5);
        let whole = resample(&input, 44_100, 16_000);
        let mut streamed = Vec::new();
        let mut r = Resampler::new(44_100, 16_000);
        for chunk in input.chunks(441) {
            r.process(chunk, &mut streamed);
        }
        r.flush(&mut streamed);
        assert_eq!(whole.len(), streamed.len());
        assert!(
            whole
                .iter()
                .zip(&streamed)
                .all(|(a, b)| (a - b).abs() < 1e-6)
        );
    }

    #[test]
    fn passthrough_at_16k() {
        let input = tone(16_000, 300.0, 0.1);
        assert_eq!(resample(&input, 16_000, 16_000), input);
    }
}
