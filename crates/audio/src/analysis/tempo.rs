//! Offline tempo estimation from the onset envelope. Call on a worker thread, never the audio callback.
use crate::sample::SampleData;

/// A plausible tempo estimate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub bpm: f32,
    /// Normalized autocorrelation, a periodicity score rather than a calibrated probability.
    pub confidence: f32,
}
const MIN_CONFIDENCE: f32 = 0.12;

/// Estimate a steady tempo between 60 and 180 BPM; silence and short/non-periodic samples return None.
pub fn detect(sample: &SampleData) -> Option<Estimate> {
    let rate = sample.sample_rate;
    if rate < 4_000 || sample.frames() < (rate as f32 * 3.0) as usize {
        return None;
    }
    let hop = (rate as usize / 100).max(32);
    let frames = sample.frames();
    let windows = frames / hop;
    if windows < 200 {
        return None;
    }
    let right = sample.right.as_deref();
    let mut rms = Vec::with_capacity(windows);
    for w in 0..windows {
        let start = w * hop;
        let end = start + hop;
        let mut energy = 0.0_f64;
        for i in start..end {
            let l = f64::from(sample.left[i]);
            let e = right.map_or(l * l, |r| {
                let rr = f64::from(r[i]);
                0.5 * (l * l + rr * rr)
            });
            energy += e;
        }
        rms.push((energy / hop as f64).sqrt() as f32);
    }
    let mut onset = Vec::with_capacity(rms.len());
    onset.push(0.0_f32);
    for pair in rms.windows(2) {
        onset.push((pair[1] - pair[0]).max(0.0));
    }
    let mean = onset.iter().map(|&x| f64::from(x)).sum::<f64>() / onset.len() as f64;
    for x in &mut onset {
        *x = (*x - mean as f32).max(0.0);
    }
    if onset.iter().copied().fold(0.0_f32, f32::max) <= f32::EPSILON {
        return None;
    }
    let min_lag = ((60.0 / 180.0) * rate as f32 / hop as f32).round() as usize;
    let max_lag = (rate as f32 / hop as f32).round() as usize;
    let mut best: Option<Estimate> = None;
    // Search the shorter lags first, preferring the higher plausible tempo on tied half-time harmonics.
    for lag in min_lag.max(1)..=max_lag.min(onset.len() / 2) {
        let mut xy = 0.0_f64;
        let (mut xx, mut yy) = (0.0_f64, 0.0_f64);
        for i in lag..onset.len() {
            let a = f64::from(onset[i]);
            let b = f64::from(onset[i - lag]);
            xy += a * b;
            xx += a * a;
            yy += b * b;
        }
        let denom = (xx * yy).sqrt();
        if denom <= f64::EPSILON {
            continue;
        }
        let score = (xy / denom).clamp(0.0, 1.0) as f32;
        if best.is_none_or(|current| score > current.confidence + 0.002) {
            best = Some(Estimate {
                bpm: 60.0 * rate as f32 / (lag * hop) as f32,
                confidence: score,
            });
        }
    }
    best.filter(|estimate| estimate.confidence >= MIN_CONFIDENCE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn clicks(bpm: f32, seconds: f32) -> SampleData {
        let rate = 22_050_u32;
        let n = (seconds * rate as f32) as usize;
        let beat = (60.0 * rate as f32 / bpm) as usize;
        let width = (rate / 180) as usize;
        let mut audio = vec![0.0_f32; n];
        for start in (0..n).step_by(beat) {
            let end = (start + width).min(n);
            for (offset, sample) in audio[start..end].iter_mut().enumerate() {
                *sample = 0.8 * (1.0 - offset as f32 / width.max(1) as f32);
            }
        }
        SampleData {
            sample_rate: rate,
            left: Arc::from(audio),
            right: None,
            meta: Default::default(),
        }
    }

    #[test]
    fn finds_common_production_tempos() {
        for bpm in [72.0, 90.0, 120.0, 140.0, 174.0] {
            let found = detect(&clicks(bpm, 16.0)).unwrap();
            let direct = (found.bpm - bpm).abs() <= 3.0;
            let half_time = (found.bpm * 2.0 - bpm).abs() <= 3.0;
            let double_time = (found.bpm / 2.0 - bpm).abs() <= 3.0;
            assert!(
                direct || half_time || double_time,
                "wanted {bpm} BPM (or its half/double-time equivalent), got {found:?}"
            );
        }
    }

    #[test]
    fn silence_and_short_samples_have_no_tempo() {
        let silent = SampleData {
            sample_rate: 44_100,
            left: Arc::from(vec![0.0_f32; 441_000]),
            right: None,
            meta: Default::default(),
        };
        assert_eq!(detect(&silent), None);
        assert_eq!(detect(&clicks(120.0, 1.0)), None);
    }
}
