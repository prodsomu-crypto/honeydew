//! Host adapter for native Radiant mixer effects.
//!
//! Radiant's native effects are block processors with sample-rate preparation, normalised parameters,
//! optional sidechain input, transport context, latency and controller output. This module gives future
//! Rust ports of those processors the same contract while reusing Honeydew's existing AudioEffect wrapper
//! for enable, mix, wet pan, metering, sleeping and dry/wet handling.
//!
//! Implementations must do all allocation in `prepare`; `process`, `process_keyed` and parameter updates
//! are called on the audio thread and must not block or allocate.

use crate::{EffectError, ExternalEffect, ProcessContext};

/// The real-time processing contract shared by the native Radiant effect engines.
///
/// Parameter indices start at zero here, matching Radiant's DSP API. The Honeydew rack reserves parameter
/// zero for Enable, so [`RadiantEffectHost`] translates rack parameter 1 to DSP parameter 0.
pub trait RadiantProcessor: Send {
    /// Prepare or resize DSP state for a sample rate. Called off the audio thread.
    fn prepare(&mut self, sample_rate: f32) -> Result<(), EffectError>;

    /// Clear delay lines, filter state and other effect tails.
    fn reset(&mut self);

    /// Set one normalised DSP parameter (zero-based, finite and in 0..=1).
    fn set_parameter(&mut self, index: usize, value: f32);

    /// Process one stereo block in place.
    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        context: ProcessContext,
    );

    /// Process a block with an optional stereo sidechain key.
    fn process_keyed(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        context: ProcessContext,
    ) {
        let _ = key;
        self.process(left, right, context);
    }

    /// Fixed processing latency, in samples.
    fn latency_samples(&self) -> usize {
        0
    }

    /// Optional 0..=1 controller output from the last processed block.
    fn control(&self) -> Option<f32> {
        None
    }
}

/// Adapts a Radiant-style processor to Honeydew's existing external-effect pipeline.
pub struct RadiantEffectHost {
    processor: Box<dyn RadiantProcessor>,
}

impl RadiantEffectHost {
    /// Prepare a processor before it is attached to the live audio graph.
    pub fn new(
        mut processor: Box<dyn RadiantProcessor>,
        sample_rate: f32,
    ) -> Result<Self, EffectError> {
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err(EffectError::InvalidSampleRate);
        }
        processor.prepare(sample_rate)?;
        Ok(Self { processor })
    }
}

impl ExternalEffect for RadiantEffectHost {
    fn set_parameter(&mut self, rack_index: usize, value: f32) {
        // Rack index 0 is Enable and is deliberately not forwarded by AudioEffect::external.
        if let Some(dsp_index) = rack_index.checked_sub(1) {
            self.processor.set_parameter(dsp_index, value);
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], context: ProcessContext) {
        self.processor.process(left, right, context);
    }

    fn process_keyed(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        context: ProcessContext,
    ) {
        self.processor.process_keyed(left, right, key, context);
    }

    fn reset(&mut self) {
        self.processor.reset();
    }

    fn control(&self) -> Option<f32> {
        self.processor.control()
    }

    fn configure_sample_rate(&mut self, sample_rate: f32) -> Result<(), EffectError> {
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err(EffectError::InvalidSampleRate);
        }
        self.processor.prepare(sample_rate)
    }

    fn latency_samples(&self) -> usize {
        self.processor.latency_samples()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct TestProcessor {
        gain: f32,
        prepares: Arc<AtomicUsize>,
    }

    impl RadiantProcessor for TestProcessor {
        fn prepare(&mut self, sample_rate: f32) -> Result<(), EffectError> {
            if sample_rate < 8_000.0 {
                return Err(EffectError::InvalidSampleRate);
            }
            self.prepares.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn reset(&mut self) {}

        fn set_parameter(&mut self, index: usize, value: f32) {
            assert_eq!(index, 0);
            self.gain = value;
        }

        fn process(
            &mut self,
            left: &mut [f32],
            right: &mut [f32],
            _context: ProcessContext,
        ) {
            for sample in left.iter_mut().chain(right.iter_mut()) {
                *sample *= self.gain;
            }
        }

        fn latency_samples(&self) -> usize {
            17
        }
    }

    fn context(sample_rate: f32) -> ProcessContext {
        ProcessContext {
            sample_rate,
            tempo_bpm: 120.0,
            start_beat: 0.0,
            playing: false,
        }
    }

    #[test]
    fn radiant_parameters_are_offset_past_honeydew_enable() {
        let prepares = Arc::new(AtomicUsize::new(0));
        let processor = TestProcessor {
            gain: 1.0,
            prepares: Arc::clone(&prepares),
        };
        let mut effect = crate::AudioEffect::from_radiant(
            10_001,
            48_000.0,
            Box::new(processor),
            &[0.5],
            64,
        )
        .unwrap();

        let mut left = [1.0; 4];
        let mut right = [1.0; 4];
        effect.process(&mut left, &mut right, context(48_000.0)).unwrap();

        assert_eq!(left, [0.5; 4]);
        assert_eq!(right, [0.5; 4]);
        assert_eq!(effect.latency_samples(), 17);
        assert_eq!(prepares.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn radiant_processor_is_reprepared_when_sample_rate_changes() {
        let prepares = Arc::new(AtomicUsize::new(0));
        let processor = TestProcessor {
            gain: 1.0,
            prepares: Arc::clone(&prepares),
        };
        let mut effect = crate::AudioEffect::from_radiant(
            10_002,
            48_000.0,
            Box::new(processor),
            &[1.0],
            64,
        )
        .unwrap();

        effect.configure_sample_rate(44_100.0).unwrap();
        assert_eq!(prepares.load(Ordering::SeqCst), 2);
        assert_eq!(effect.latency_samples(), 17);
    }
}
