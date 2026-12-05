//! Pause-aware sectioning. Ported from `Sources/PauseSegmenter.swift`.
//!
//! Short dictations stay in one piece. Once a take passes ten seconds, it is
//! cut in the middle of a sustained pause so earlier sections can be
//! recognized while you are still talking. No section grows past 18 seconds.
//! Those are Whisper's limits; Parakeet uses its own (see `Transcriber::segmenter`).

pub const SAMPLE_RATE: usize = 16_000;
const FRAME: usize = 320; // 20 ms
const PAUSE_FRAMES: usize = 35;
const QUIETER_SEARCH_FRAMES: usize = 100;
const QUIET_AVERAGE_FRAMES: usize = 5;

pub struct PauseSegmenter {
    /// Cut at a pause only after this many samples.
    minimum: usize,
    /// Never let a section grow past this many samples.
    maximum: usize,
    pending: Vec<f32>,
    powers: Vec<f32>,
    quiet_frames: usize,
    earlier_pause: Option<usize>,
    peak_power: f32,
}

impl Default for PauseSegmenter {
    /// Whisper's limits, which keep its 30-second window from filling up.
    fn default() -> Self {
        Self::new(10, 18)
    }
}

impl PauseSegmenter {
    pub fn new(minimum_seconds: usize, maximum_seconds: usize) -> Self {
        Self {
            minimum: SAMPLE_RATE * minimum_seconds,
            maximum: SAMPLE_RATE * maximum_seconds,
            pending: Vec::new(),
            powers: Vec::new(),
            quiet_frames: 0,
            earlier_pause: None,
            peak_power: 0.0,
        }
    }

    pub fn append(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut sections = Vec::new();
        while (self.powers.len() + 1) * FRAME <= self.pending.len() {
            let start = self.powers.len() * FRAME;
            let power = self.pending[start..start + FRAME]
                .iter()
                .map(|s| s * s)
                .sum::<f32>()
                / FRAME as f32;
            self.powers.push(power);
            self.peak_power = self.peak_power.max(power);
            let quiet_power = (self.peak_power * 0.0025).clamp(0.000006, 0.000064);
            self.quiet_frames = if power < quiet_power {
                self.quiet_frames + 1
            } else {
                0
            };

            if self.quiet_frames >= PAUSE_FRAMES {
                let cut = (self.powers.len() - PAUSE_FRAMES / 2) * FRAME;
                if cut >= self.minimum {
                    sections.push(self.take(cut));
                    continue;
                }
                if cut >= self.minimum / 2 {
                    self.earlier_pause = Some(cut);
                }
            }

            if self.powers.len() * FRAME >= self.maximum {
                // Avoid making Whisper decode a full 30-second window. Prefer a
                // real earlier pause, otherwise the quietest recent moment.
                let cut = self
                    .earlier_pause
                    .unwrap_or_else(|| self.quietest_recent_point());
                sections.push(self.take(cut));
            }
        }
        sections
    }

    pub fn finish(&mut self) -> Vec<f32> {
        let all = self.pending.len();
        self.take(all)
    }

    /// The audio since the last cut: what `finish` would return now.
    pub fn pending(&self) -> &[f32] {
        &self.pending
    }

    /// How long it has been quiet at the end of the pending audio.
    pub fn quiet_seconds(&self) -> f32 {
        (self.quiet_frames * FRAME) as f32 / SAMPLE_RATE as f32
    }

    fn quietest_recent_point(&self) -> usize {
        let width = QUIET_AVERAGE_FRAMES;
        let first = self.powers.len() - QUIETER_SEARCH_FRAMES;
        let mut best = self.powers.len() - width;
        let mut best_power = f32::INFINITY;
        for index in first..=(self.powers.len() - width) {
            let power: f32 = self.powers[index..index + width].iter().sum();
            if power <= best_power {
                best_power = power;
                best = index;
            }
        }
        (best + width / 2) * FRAME
    }

    fn take(&mut self, count: usize) -> Vec<f32> {
        let section: Vec<f32> = self.pending.drain(..count).collect();
        self.powers.clear();
        self.quiet_frames = 0;
        self.earlier_pause = None;
        self.peak_power = 0.0;
        section
    }
}

/// The Mac app's silence gate: at least a quarter second of audio and five
/// 20 ms windows above a very low power floor.
pub fn has_speech(audio: &[f32]) -> bool {
    if audio.len() < 4000 {
        return false;
    }
    audio
        .chunks_exact(FRAME)
        .filter(|w| w.iter().map(|s| s * s).sum::<f32>() / FRAME as f32 > 0.000006)
        .count()
        >= 5
}

#[cfg(test)]
mod tests {
    use super::*;
    const RATE: usize = SAMPLE_RATE;

    fn concat(parts: &[&[f32]]) -> Vec<f32> {
        parts.iter().flat_map(|p| p.iter().copied()).collect()
    }

    // Same cases as Tests/PauseSegmenterChecks.swift.
    #[test]
    fn short_take_stays_whole() {
        let speech = vec![0.08f32; 7 * RATE];
        let mut s = PauseSegmenter::default();
        assert!(s.append(&speech).is_empty());
        assert_eq!(s.finish(), speech);
    }

    #[test]
    fn cuts_in_pause_after_ten_seconds() {
        let speech = vec![0.08f32; 7 * RATE];
        let quiet = vec![0.0f32; RATE];
        let other = vec![-0.1f32; 6 * RATE];
        let leading = concat(&[&speech, &speech[..5 * RATE / 2]]);
        let recording = concat(&[&leading, &quiet, &other]);
        let mut s = PauseSegmenter::default();
        let mut sections = Vec::new();
        for chunk in recording.chunks(1600) {
            sections.extend(s.append(chunk));
        }
        assert_eq!(sections.len(), 1);
        assert!(sections[0].len() >= leading.len());
        assert!(sections[0].len() < leading.len() + quiet.len());
        let mut joined: Vec<f32> = sections.concat();
        joined.extend(s.finish());
        assert_eq!(joined, recording);
    }

    #[test]
    fn continuous_speech_caps_sections() {
        let long = vec![0.05f32; 38 * RATE + 7];
        let mut s = PauseSegmenter::default();
        let chunks = s.append(&long);
        assert_eq!(chunks.len(), 2);
        assert!(
            chunks
                .iter()
                .all(|c| (16 * RATE..=18 * RATE).contains(&c.len()))
        );
        let mut joined = chunks.concat();
        joined.extend(s.finish());
        assert_eq!(joined, long);
    }

    #[test]
    fn uses_earlier_pause_at_deadline() {
        let speech = vec![0.08f32; 7 * RATE];
        let quiet = vec![0.0f32; RATE];
        let other = vec![-0.1f32; 6 * RATE];
        let recording = concat(&[&speech, &quiet, &speech, &other]);
        let mut s = PauseSegmenter::default();
        let early = s.append(&recording);
        assert!(early.len() == 1 && early[0].len() < 8 * RATE);
        let mut joined = early[0].clone();
        joined.extend(s.finish());
        assert_eq!(joined, recording);
    }

    #[test]
    fn longer_limits_keep_a_twenty_second_take_whole() {
        let speech = vec![0.08f32; 7 * RATE];
        let quiet = vec![0.0f32; RATE];
        let recording = concat(&[&speech, &quiet, &speech, &quiet, &speech]);
        let mut s = PauseSegmenter::new(20, 30);
        assert!(s.append(&recording).is_empty());
        assert_eq!(s.finish(), recording);
    }

    #[test]
    fn measures_the_pause_at_the_end() {
        let mut s = PauseSegmenter::new(8, 30);
        s.append(&vec![0.08f32; 2 * RATE]);
        assert_eq!(s.quiet_seconds(), 0.0);
        s.append(&vec![0.0f32; RATE / 2]);
        assert!((s.quiet_seconds() - 0.5).abs() < 0.03);
        assert_eq!(s.pending().len(), 2 * RATE + RATE / 2);
        s.append(&vec![0.08f32; RATE / 10]);
        assert_eq!(s.quiet_seconds(), 0.0);
    }

    #[test]
    fn silence_gate() {
        assert!(!has_speech(&vec![0.0; RATE]));
        assert!(!has_speech(&vec![0.1; 3000]));
        assert!(has_speech(&vec![0.01; RATE]));
    }
}
