use std::f32::consts::PI;

/// Below this a filter or feedback state is silence (−600 dB) and is stored as 0, so a tail ends instead of circling as
/// subnormal floats, which never reach 0 and cost the audio thread up to 100× per operation.
const SILENCE: f32 = 1e-30;

pub(crate) fn flush(x: f32) -> f32 {
    if x.abs() < SILENCE { 0.0 } else { x }
}

/// Temporarily enables the CPU's flush-to-zero mode while a processor runs.
///
/// Recursive-safe: each scope saves and restores the exact previous control register.
/// This prevents denormal arithmetic from slowing the real-time thread and keeps tiny
/// feedback/filter tails from circulating indefinitely.
pub(crate) struct DenormalGuard {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "arm"))]
    previous: u32,
    #[cfg(target_arch = "aarch64")]
    previous: u64,
}

impl DenormalGuard {
    #[inline]
    pub(crate) fn new() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            let mut previous = core::mem::MaybeUninit::<u32>::uninit();
            // STMXCSR writes its 32-bit result through the pointer; read it only after the instruction completes.
            let previous = unsafe {
                core::arch::asm!(
                    "stmxcsr [{address}]",
                    address = in(reg) previous.as_mut_ptr(),
                    options(nostack)
                );
                previous.assume_init()
            };
            let enabled = previous | (1 << 15) | (1 << 6);
            unsafe {
                core::arch::asm!(
                    "ldmxcsr [{address}]",
                    address = in(reg) &enabled,
                    options(nostack)
                );
            }
            Self { previous }
        }
        #[cfg(target_arch = "aarch64")]
        {
            let previous: u64;
            unsafe {
                core::arch::asm!(
                    "mrs {value}, fpcr",
                    value = out(reg) previous,
                    options(nomem, nostack, preserves_flags)
                );
                core::arch::asm!(
                    "msr fpcr, {value}",
                    value = in(reg) (previous | (1 << 24)),
                    options(nomem, nostack, preserves_flags)
                );
            }
            Self { previous }
        }
        #[cfg(target_arch = "arm")]
        {
            let previous: u32;
            unsafe {
                core::arch::asm!(
                    "vmrs {value}, fpscr",
                    value = out(reg) previous,
                    options(nomem, nostack)
                );
                core::arch::asm!(
                    "vmsr fpscr, {value}",
                    value = in(reg) (previous | (1 << 24)),
                    options(nomem, nostack)
                );
            }
            Self { previous }
        }
        #[cfg(not(any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64"
        )))]
        {
            Self {}
        }
    }
}

impl Drop for DenormalGuard {
    #[inline]
    fn drop(&mut self) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        unsafe {
            core::arch::asm!(
                "ldmxcsr [{address}]",
                address = in(reg) &self.previous,
                options(nostack, preserves_flags)
            );
        }
        #[cfg(target_arch = "aarch64")]
        unsafe {
            core::arch::asm!(
                "msr fpcr, {value}",
                value = in(reg) self.previous,
                options(nomem, nostack, preserves_flags)
            );
        }
        #[cfg(target_arch = "arm")]
        unsafe {
            core::arch::asm!(
                "vmsr fpscr, {value}",
                value = in(reg) self.previous,
                options(nomem, nostack)
            );
        }
    }
}

/// Remove inaudible denormal output values at an effect boundary.
#[inline]
pub(crate) fn flush_block(left: &mut [f32], right: &mut [f32]) {
    for sample in left.iter_mut().chain(right.iter_mut()) {
        *sample = flush(*sample);
    }
}

#[cfg(all(
    test,
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64"
    )
))]
mod denormal_tests {
    use super::DenormalGuard;

    #[test]
    fn processor_scope_flushes_subnormal_arithmetic() {
        let tiny = std::hint::black_box(f32::from_bits(1));
        let half = std::hint::black_box(0.5_f32);
        let result = {
            let _guard = DenormalGuard::new();
            std::hint::black_box(tiny * half)
        };
        assert_eq!(
            result.to_bits(),
            0,
            "subnormal arithmetic must flush to zero"
        );
    }
}

#[derive(Clone, Copy)]
pub enum Response {
    LowPass,
    BandPass,
    HighPass,
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(Clone, Copy)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }
}

impl Biquad {
    pub fn set_parametric_response(
        &mut self,
        response: Response,
        frequency: f32,
        bandwidth: f32,
        gain_db: f32,
        sample_rate: f32,
    ) {
        if gain_db == 0.0 {
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let a = 10.0_f32.powf(gain_db * 0.05);
        let omega = (frequency * std::f32::consts::TAU.next_down() / sample_rate).clamp(0.0, 3.0);
        let (sin, cos) = omega.sin_cos();
        let alpha = sin * (0.346_573_6 * bandwidth * omega / sin).sinh();
        let (b0, b1, b2, a0, a1, a2) = match response {
            Response::Peak => (
                1.0 + alpha * a,
                -2.0 * cos,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos,
                1.0 - alpha / a,
            ),
            Response::LowShelf | Response::HighShelf => {
                let shelf = 2.0 * a.sqrt() * alpha;
                let a_plus = a + 1.0;
                let a_minus = a - 1.0;
                if matches!(response, Response::LowShelf) {
                    (
                        a * (a_plus - a_minus * cos + shelf),
                        2.0 * a * (a_minus - a_plus * cos),
                        a * (a_plus - a_minus * cos - shelf),
                        a_plus + a_minus * cos + shelf,
                        -2.0 * (a_minus + a_plus * cos),
                        a_plus + a_minus * cos - shelf,
                    )
                } else {
                    (
                        a * (a_plus + a_minus * cos + shelf),
                        -2.0 * a * (a_minus + a_plus * cos),
                        a * (a_plus + a_minus * cos - shelf),
                        a_plus - a_minus * cos + shelf,
                        2.0 * (a_minus - a_plus * cos),
                        a_plus - a_minus * cos - shelf,
                    )
                }
            }
            _ => return,
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    pub fn set_filter_response(
        &mut self,
        response: Response,
        frequency: f32,
        resonance: f32,
        sample_rate: f32,
    ) {
        // Clamped below π as the Equalizer's is: a cutoff past Nyquist (the Filter's 20 kHz top at a 16 kHz device
        // rate, which has no floor) turned the poles unstable. No cutoff at 44.1 kHz and above reaches 3.
        let omega = (frequency * (2.0 * PI) / sample_rate).min(3.0);
        let (sin, cos) = omega.sin_cos();
        let (b0, b1, b2, a1, a2) = match response {
            Response::LowPass | Response::HighPass => {
                let high = matches!(response, Response::HighPass);
                let b0 = (1.0 + if high { cos } else { -cos }) / (sin / resonance + 2.0);
                let b1 = if high { -2.0 * b0 } else { 2.0 * b0 };
                (
                    b0,
                    b1,
                    b0,
                    -2.0 * resonance * cos / (sin + resonance),
                    (resonance - sin) / (sin + resonance),
                )
            }
            Response::BandPass => {
                let alpha = sin / (2.0 * resonance);
                let denominator = 1.0 + alpha;
                let b0 = 0.5 * sin / denominator;
                (
                    b0,
                    0.0,
                    -b0,
                    -2.0 * cos / denominator,
                    (1.0 - alpha) / denominator,
                )
            }
            _ => return,
        };
        self.b0 = if b0.abs() < 1e-9 { 0.0 } else { b0 };
        self.b1 = if b1.abs() < 1e-9 { 0.0 } else { b1 };
        self.b2 = if b2.abs() < 1e-9 { 0.0 } else { b2 };
        self.a1 = if a1.abs() < 1e-9 { 0.0 } else { a1 };
        self.a2 = if a2.abs() < 1e-9 { 0.0 } else { a2 };
    }

    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    pub fn process(&mut self, input: f32) -> f32 {
        let output = flush(
            self.b0 * input + self.b1 * self.x1 + self.b2 * self.x2
                - self.a1 * self.y1
                - self.a2 * self.y2,
        );
        self.x2 = self.x1;
        self.x1 = input;
        self.y2 = self.y1;
        self.y1 = output;
        output
    }
}
