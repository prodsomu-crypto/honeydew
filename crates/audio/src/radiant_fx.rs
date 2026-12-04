//! A clean-room Android-native port of Radiant's Fruity PanOMatic DSP.
//! It runs directly in Honeydew's Rust audio callback: fixed-size state, no allocation, no locks, and no UI/window dependency.

use std::f32::consts::TAU;

pub struct PanOMatic {
    sample_rate: f32,
    pan: f32,
    volume: f32,
    shape: usize,
    target: usize,
    amount: f32,
    phase: u32,
    increment: u32,
    max_step: f32,
    gains: [f32; 4],
    target_gains: [f32; 4],
}

impl PanOMatic {
    pub fn new(sample_rate: f32) -> Self {
        let mut state = Self {
            sample_rate: sample_rate.max(1.0),
            pan: 0.0,
            volume: 1.0,
            shape: 0,
            target: 0,
            amount: 0.0,
            phase: 0,
            increment: 0,
            max_step: 0.001,
            gains: [1.0, 1.0, 0.0, 0.0],
            target_gains: [1.0, 1.0, 0.0, 0.0],
        };
        state.max_step = 0.001 * 44_100.0 / state.sample_rate;
        state
    }

    pub fn refresh(&mut self, params: &[f32], sample_rate: f32) {
        if params.len() < 7 || !sample_rate.is_finite() || sample_rate <= 0.0 {
            return;
        }
        self.sample_rate = sample_rate;
        self.max_step = 0.001 * 44_100.0 / sample_rate;
        self.pan = (params[1].clamp(0.0, 1.0) * 256.0).round() / 128.0 - 1.0;
        let raw_volume = (params[2].clamp(0.0, 1.0) * 320.0).round();
        self.volume = volume_gain(raw_volume);
        self.shape = (params[3].clamp(0.0, 1.0) * 2.0).round() as usize;
        self.target = (params[4].clamp(0.0, 1.0) * 2.0).round() as usize;
        let raw_amount = (params[5].clamp(0.0, 1.0) * 128.0).round();
        self.amount = raw_amount
            * if self.target == 1 {
                1.0 / 128.0
            } else {
                1.0 / 256.0
            };
        let raw_speed = (params[6].clamp(0.0, 1.0) * 55_000.0).round() as i32;
        let span = 65_536 - raw_speed;
        let x = (span as f32 / 65_536.0) * 50001.0_f32.ln();
        let period = ((x.exp() - 1.0) * span as f32) * (2048.0 / sample_rate);
        let samples = period.round().clamp(2.0, u32::MAX as f32) as u32;
        self.increment = ((1_u64 << 32) / samples as u64) as u32;
        self.set_gains(self.pan, self.volume);
    }

    pub fn reset(&mut self, params: &[f32]) {
        self.phase = 0;
        self.refresh(params, self.sample_rate);
        self.gains = self.target_gains;
    }

    #[inline]
    fn set_gains(&mut self, pan: f32, volume: f32) {
        if pan >= 0.0 {
            let a = 1.0 - pan;
            self.target_gains[3] = ((1.0 - a) * 0.5) * volume;
            self.target_gains[0] = a * volume;
            self.target_gains[1] = volume - self.target_gains[3];
            self.target_gains[2] = 0.0;
        } else {
            let b = 1.0 + pan;
            self.target_gains[2] = ((1.0 - b) * 0.5) * volume;
            self.target_gains[1] = b * volume;
            self.target_gains[0] = volume - self.target_gains[2];
            self.target_gains[3] = 0.0;
        }
    }

    #[inline]
    fn lfo(&self) -> f32 {
        let phase = self.phase as f32 / 4_294_967_296.0;
        match self.shape {
            1 => 1.0 - 4.0 * (phase - 0.5).abs(),
            2 => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            _ => (phase * TAU).sin(),
        }
    }

    #[inline]
    pub fn process_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        if self.target > 0 {
            self.phase = self.phase.wrapping_add(self.increment);
            let modulation = self.lfo() * self.amount;
            if self.target == 1 {
                self.set_gains((self.pan + modulation).clamp(-1.0, 1.0), self.volume);
            } else {
                self.set_gains(self.pan, (self.volume + modulation).max(0.0));
            }
        }
        for i in 0..4 {
            let delta = self.target_gains[i] - self.gains[i];
            self.gains[i] += delta.clamp(-self.max_step, self.max_step);
        }
        (
            left * self.gains[0] + right * self.gains[2],
            right * self.gains[1] + left * self.gains[3],
        )
    }
}

#[inline]
fn volume_gain(raw: f32) -> f32 {
    let value = raw * (1.0 / 256.0);
    if value == 1.0 {
        value
    } else {
        ((value * 2.39789534).exp() - 1.0) * 0.1
    }
}

#[cfg(test)]
mod tests {
    use super::PanOMatic;
    #[test]
    fn centre_and_unity_is_transparent() {
        let mut fx = PanOMatic::new(48_000.0);
        let params = [1.0, 0.5, 0.8, 0.0, 0.0, 0.0, 0.5];
        fx.reset(&params);
        let (l, r) = fx.process_frame(0.25, -0.5);
        assert!((l - 0.25).abs() < 1e-5);
        assert!((r + 0.5).abs() < 1e-5);
    }
    #[test]
    fn modulation_stays_finite() {
        let mut fx = PanOMatic::new(48_000.0);
        let params = [1.0, 0.5, 0.8, 0.0, 0.5, 1.0, 0.8];
        fx.reset(&params);
        for _ in 0..20_000 {
            let (l, r) = fx.process_frame(0.5, -0.5);
            assert!(l.is_finite() && r.is_finite());
        }
    }
}
