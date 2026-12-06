//! Host adapter for Radiant's native C++ mixer DSP.
//!
//! The native implementation is compiled from the pinned Radiant source tree and connected through a small C ABI.
//! This host keeps processors inside Honeydew's normal effect wrapper for Enable, mix, wet pan, metering,
//! latency compensation and sidechain routing. Unsupported targets retain a compatibility fallback.
//!
//! DSP instances are prepared off the audio thread; processing and parameter updates must not block or allocate.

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
    fn process(&mut self, left: &mut [f32], right: &mut [f32], context: ProcessContext);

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
    fn preserve_state_on_edit(&self) -> bool {
        true
    }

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

        fn process(&mut self, left: &mut [f32], right: &mut [f32], _context: ProcessContext) {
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
        let mut effect =
            crate::AudioEffect::from_radiant(10_001, 48_000.0, Box::new(processor), &[0.5], 64)
                .unwrap();

        let mut left = [1.0; 4];
        let mut right = [1.0; 4];
        effect
            .process(&mut left, &mut right, context(48_000.0))
            .unwrap();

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
        let mut effect =
            crate::AudioEffect::from_radiant(10_002, 48_000.0, Box::new(processor), &[1.0], 64)
                .unwrap();

        effect.configure_sample_rate(44_100.0).unwrap();
        assert_eq!(prepares.load(Ordering::SeqCst), 2);
        assert_eq!(effect.latency_samples(), 17);
    }
}

/// Native Radiant parameter metadata, exposed to Honeydew's parameter registry.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterDefinition {
    pub name: String,
    pub default: f32,
}

#[cfg(has_radiant_native)]
mod native {
    use super::{EffectError, ParameterDefinition, ProcessContext, RadiantProcessor};
    #[cfg(target_os = "android")]
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::{
        ffi::{CStr, c_char, c_void},
        ptr::NonNull,
    };

    unsafe extern "C" {
        fn honeydew_radiant_create(id: u16) -> *mut c_void;
        fn honeydew_radiant_destroy(instance: *mut c_void);
        fn honeydew_radiant_parameter_count(id: u16) -> i32;
        fn honeydew_radiant_parameter_name(id: u16, index: u32) -> *const c_char;
        fn honeydew_radiant_parameter_default(id: u16, index: u32) -> f32;
        fn honeydew_radiant_prepare(instance: *mut c_void, sample_rate: f64);
        fn honeydew_radiant_reset(instance: *mut c_void);
        fn honeydew_radiant_set_parameter(instance: *mut c_void, index: u32, value: f32);
        fn honeydew_radiant_process(
            instance: *mut c_void,
            left: *mut f32,
            right: *mut f32,
            frames: i32,
            bpm: f64,
            start_beat: f64,
            playing: i32,
            key_left: *const f32,
            key_right: *const f32,
        );
        fn honeydew_radiant_latency_samples(instance: *const c_void) -> i32;
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_create(id: u16, editor_key: u64) -> *mut c_void;
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_destroy(instance: *mut c_void);
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_size(instance: *mut c_void, width: *mut u32, height: *mut u32);
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_render(instance: *mut c_void, rgba: *mut u8, capacity: i32) -> i32;
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_pointer(
            instance: *mut c_void,
            x: f32,
            y: f32,
            screen_x: f32,
            screen_y: f32,
            action: i32,
            button: i32,
            clicks: i32,
        );
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_wheel(
            instance: *mut c_void,
            x: f32,
            y: f32,
            screen_x: f32,
            screen_y: f32,
            dx: f32,
            dy: f32,
        );
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_set_parameters(
            instance: *mut c_void,
            values: *const f32,
            count: i32,
        );
        #[cfg(target_os = "android")]
        fn honeydew_radiant_ui_get_parameters(
            instance: *mut c_void,
            values: *mut f32,
            capacity: i32,
        ) -> i32;
    }

    pub(super) fn parameter_definitions(id: u16) -> Option<Vec<ParameterDefinition>> {
        let count = unsafe { honeydew_radiant_parameter_count(id) };
        if !(0..=191).contains(&count) {
            return None;
        }

        let mut parameters = Vec::with_capacity(count as usize);
        for index in 0..count as u32 {
            let name = unsafe { honeydew_radiant_parameter_name(id, index) };
            if name.is_null() {
                return None;
            }
            let name = unsafe { CStr::from_ptr(name) }
                .to_string_lossy()
                .into_owned();
            let default = unsafe { honeydew_radiant_parameter_default(id, index) };
            if !default.is_finite() || !(0.0..=1.0).contains(&default) {
                return None;
            }
            parameters.push(ParameterDefinition { name, default });
        }
        Some(parameters)
    }

    pub(crate) struct NativeRadiantProcessor {
        instance: NonNull<c_void>,
    }

    // Each processor belongs to one AudioEffect and is called only by that effect's audio thread.
    unsafe impl Send for NativeRadiantProcessor {}

    impl NativeRadiantProcessor {
        pub fn new(id: u16) -> Result<Self, EffectError> {
            let instance = NonNull::new(unsafe { honeydew_radiant_create(id) })
                .ok_or(EffectError::UnsupportedEffect(id))?;
            Ok(Self { instance })
        }
    }

    #[cfg(target_os = "android")]
    pub struct NativeRadiantEditor {
        instance: NonNull<c_void>,
        width: u32,
        height: u32,
        parameters: usize,
    }

    #[cfg(target_os = "android")]
    impl NativeRadiantEditor {
        pub fn new(id: u16) -> Option<Self> {
            static NEXT_EDITOR_KEY: AtomicU64 = AtomicU64::new(1);
            let editor_key = NEXT_EDITOR_KEY.fetch_add(1, Ordering::Relaxed);
            let definitions = parameter_definitions(id)?;
            let instance = NonNull::new(unsafe { honeydew_radiant_ui_create(id, editor_key) })?;
            let (mut width, mut height) = (0, 0);
            unsafe { honeydew_radiant_ui_size(instance.as_ptr(), &mut width, &mut height) };
            if width == 0 || height == 0 {
                unsafe { honeydew_radiant_ui_destroy(instance.as_ptr()) };
                return None;
            }
            Some(Self {
                instance,
                width,
                height,
                parameters: definitions.len(),
            })
        }

        pub fn size(&self) -> (usize, usize) {
            (self.width as usize, self.height as usize)
        }

        pub fn render(&mut self) -> Option<Vec<u8>> {
            let bytes = (self.width as usize)
                .checked_mul(self.height as usize)?
                .checked_mul(4)?;
            let mut rgba = vec![0; bytes];
            let result = unsafe {
                honeydew_radiant_ui_render(
                    self.instance.as_ptr(),
                    rgba.as_mut_ptr(),
                    i32::try_from(bytes).ok()?,
                )
            };
            (result != 0).then_some(rgba)
        }

        pub fn pointer(
            &mut self,
            x: f32,
            y: f32,
            screen_x: f32,
            screen_y: f32,
            action: i32,
            button: i32,
            clicks: i32,
        ) {
            unsafe {
                honeydew_radiant_ui_pointer(
                    self.instance.as_ptr(),
                    x,
                    y,
                    screen_x,
                    screen_y,
                    action,
                    button,
                    clicks,
                )
            };
        }

        pub fn wheel(&mut self, x: f32, y: f32, screen_x: f32, screen_y: f32, dx: f32, dy: f32) {
            unsafe {
                honeydew_radiant_ui_wheel(self.instance.as_ptr(), x, y, screen_x, screen_y, dx, dy)
            };
        }

        pub fn set_parameters(&mut self, values: &[f32]) {
            let count = self.parameters.min(values.len());
            unsafe {
                honeydew_radiant_ui_set_parameters(
                    self.instance.as_ptr(),
                    values.as_ptr(),
                    count as i32,
                );
            }
        }

        pub fn parameters(&mut self) -> Vec<f32> {
            let mut values = vec![0.0; self.parameters];
            let count = unsafe {
                honeydew_radiant_ui_get_parameters(
                    self.instance.as_ptr(),
                    values.as_mut_ptr(),
                    values.len() as i32,
                )
            };
            values.truncate(count.max(0) as usize);
            values
        }
    }

    #[cfg(target_os = "android")]
    impl Drop for NativeRadiantEditor {
        fn drop(&mut self) {
            unsafe { honeydew_radiant_ui_destroy(self.instance.as_ptr()) };
        }
    }

    impl Drop for NativeRadiantProcessor {
        fn drop(&mut self) {
            unsafe { honeydew_radiant_destroy(self.instance.as_ptr()) };
        }
    }

    impl RadiantProcessor for NativeRadiantProcessor {
        fn prepare(&mut self, sample_rate: f32) -> Result<(), EffectError> {
            if !sample_rate.is_finite() || sample_rate <= 0.0 {
                return Err(EffectError::InvalidSampleRate);
            }
            unsafe { honeydew_radiant_prepare(self.instance.as_ptr(), sample_rate as f64) };
            Ok(())
        }

        fn reset(&mut self) {
            unsafe { honeydew_radiant_reset(self.instance.as_ptr()) };
        }

        fn set_parameter(&mut self, index: usize, value: f32) {
            if let Ok(index) = u32::try_from(index) {
                unsafe { honeydew_radiant_set_parameter(self.instance.as_ptr(), index, value) };
            }
        }

        fn process(&mut self, left: &mut [f32], right: &mut [f32], context: ProcessContext) {
            self.process_keyed(left, right, None, context);
        }

        fn process_keyed(
            &mut self,
            left: &mut [f32],
            right: &mut [f32],
            key: Option<(&[f32], &[f32])>,
            context: ProcessContext,
        ) {
            if left.len() != right.len() || left.len() > i32::MAX as usize {
                return;
            }
            let (key_left, key_right) = match key {
                Some((key_left, key_right))
                    if key_left.len() == left.len() && key_right.len() == right.len() =>
                {
                    (key_left.as_ptr(), key_right.as_ptr())
                }
                _ => (std::ptr::null(), std::ptr::null()),
            };
            unsafe {
                honeydew_radiant_process(
                    self.instance.as_ptr(),
                    left.as_mut_ptr(),
                    right.as_mut_ptr(),
                    left.len() as i32,
                    context.tempo_bpm as f64,
                    context.start_beat,
                    i32::from(context.playing),
                    key_left,
                    key_right,
                );
            }
        }

        fn latency_samples(&self) -> usize {
            unsafe { honeydew_radiant_latency_samples(self.instance.as_ptr()) }.max(0) as usize
        }
    }
}

#[cfg(has_radiant_ui)]
pub use native::NativeRadiantEditor;
#[cfg(has_radiant_native)]
pub(crate) use native::NativeRadiantProcessor;

/// Original Radiant parameter names and defaults on native targets; unsupported targets return None.
pub fn parameter_definitions(id: u16) -> Option<Vec<ParameterDefinition>> {
    #[cfg(has_radiant_native)]
    {
        native::parameter_definitions(id)
    }
    #[cfg(not(has_radiant_native))]
    {
        let _ = id;
        None
    }
}

/// A Radiant effect exposed as its own saved Honeydew module type.
/// `base_type_id` is retained for unsupported-platform compatibility and sidechain metadata.
/// Phase 2 initially routes each entry through the closest existing Honeydew DSP engine;
/// the corresponding Radiant DSP implementation can replace that adapter without changing projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectDefinition {
    pub id: u16,
    pub name: &'static str,
    pub base_type_id: u16,
}

pub const EFFECTS: [EffectDefinition; 32] = [
    EffectDefinition {
        id: 2000,
        name: "Epoch Verb",
        base_type_id: 35,
    },
    EffectDefinition {
        id: 2001,
        name: "Atrium",
        base_type_id: 32,
    },
    EffectDefinition {
        id: 2002,
        name: "Foil Plate",
        base_type_id: 35,
    },
    EffectDefinition {
        id: 2003,
        name: "Nebula",
        base_type_id: 16,
    },
    EffectDefinition {
        id: 2004,
        name: "Halo",
        base_type_id: 32,
    },
    EffectDefinition {
        id: 2005,
        name: "Horizon",
        base_type_id: 16,
    },
    EffectDefinition {
        id: 2006,
        name: "LuxeVerb",
        base_type_id: 35,
    },
    EffectDefinition {
        id: 2007,
        name: "Reeverb 2",
        base_type_id: 35,
    },
    EffectDefinition {
        id: 2008,
        name: "Echoform",
        base_type_id: 18,
    },
    EffectDefinition {
        id: 2009,
        name: "Fruity Delay 3",
        base_type_id: 16,
    },
    EffectDefinition {
        id: 2010,
        name: "Spiral Echo",
        base_type_id: 18,
    },
    EffectDefinition {
        id: 2011,
        name: "Orbit",
        base_type_id: 11,
    },
    EffectDefinition {
        id: 2012,
        name: "Lattice Mod",
        base_type_id: 13,
    },
    EffectDefinition {
        id: 2013,
        name: "Limiter",
        base_type_id: 28,
    },
    EffectDefinition {
        id: 2014,
        name: "Apex Limiter",
        base_type_id: 28,
    },
    EffectDefinition {
        id: 2015,
        name: "Compressor",
        base_type_id: 8,
    },
    EffectDefinition {
        id: 2016,
        name: "Glow Leveler",
        base_type_id: 20,
    },
    EffectDefinition {
        id: 2017,
        name: "Crest Compressor",
        base_type_id: 8,
    },
    EffectDefinition {
        id: 2018,
        name: "Prism Multiband",
        base_type_id: 36,
    },
    EffectDefinition {
        id: 2019,
        name: "Sentry Gate",
        base_type_id: 27,
    },
    EffectDefinition {
        id: 2020,
        name: "Ridge Strip",
        base_type_id: 8,
    },
    EffectDefinition {
        id: 2021,
        name: "Kiln Channel",
        base_type_id: 4,
    },
    EffectDefinition {
        id: 2022,
        name: "Facet EQ",
        base_type_id: 3,
    },
    EffectDefinition {
        id: 2023,
        name: "Hush De-esser",
        base_type_id: crate::de_esser::DE_ESSER,
    },
    EffectDefinition {
        id: 2024,
        name: "Ember Saturator",
        base_type_id: 6,
    },
    EffectDefinition {
        id: 2025,
        name: "LYNX Tune",
        base_type_id: 25,
    },
    EffectDefinition {
        id: 2026,
        name: "Stereo Shaper",
        base_type_id: 15,
    },
    EffectDefinition {
        id: 2027,
        name: "Parametric EQ",
        base_type_id: 3,
    },
    EffectDefinition {
        id: 2028,
        name: "Aether",
        base_type_id: 32,
    },
    EffectDefinition {
        id: 2029,
        name: "Auto-pan",
        base_type_id: 46,
    },
    EffectDefinition {
        id: 2030,
        name: "Quell Denoiser",
        base_type_id: crate::denoise::DENOISE,
    },
    EffectDefinition {
        id: 2031,
        name: "Gemini Doubler",
        base_type_id: 15,
    },
];

pub fn definition(id: u16) -> Option<&'static EffectDefinition> {
    EFFECTS.iter().find(|effect| effect.id == id)
}

/// Compatibility fallback for targets where the native Radiant engine is not built.
#[cfg(not(has_radiant_native))]
pub(crate) struct CompatibleEffect {
    inner: crate::AudioEffect,
}

#[cfg(not(has_radiant_native))]
impl CompatibleEffect {
    pub(crate) fn new(inner: crate::AudioEffect) -> Self {
        Self { inner }
    }
}

#[cfg(not(has_radiant_native))]
impl RadiantProcessor for CompatibleEffect {
    fn prepare(&mut self, sample_rate: f32) -> Result<(), EffectError> {
        self.inner.configure_sample_rate(sample_rate)
    }

    fn reset(&mut self) {
        self.inner.reset();
    }

    fn set_parameter(&mut self, index: usize, value: f32) {
        let _ = self.inner.set_parameter(index + 1, value);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], context: ProcessContext) {
        let _ = self.inner.process(left, right, context);
    }

    fn process_keyed(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        context: ProcessContext,
    ) {
        let _ = self.inner.process_keyed(left, right, key, context);
    }

    fn latency_samples(&self) -> usize {
        self.inner.latency_samples()
    }

    fn control(&self) -> Option<f32> {
        self.inner.control()
    }
}

#[cfg(test)]
mod equivalent_tests {
    use super::*;

    #[test]
    fn all_radiant_equivalents_construct_as_audio_effects() {
        assert_eq!(EFFECTS.len(), 32);
        for definition in EFFECTS {
            let info = crate::effect_info(definition.id)
                .unwrap_or_else(|| panic!("missing audio metadata for {}", definition.name));
            assert_eq!(info.id, definition.id);
            assert_eq!(info.name, definition.name);
            let effect = crate::AudioEffect::new(definition.id, 48_000.0).unwrap_or_else(|error| {
                panic!("{} failed to construct: {error:?}", definition.name)
            });
            assert_eq!(effect.type_id(), definition.id);
        }
    }
}

#[cfg(all(test, has_radiant_native))]
mod native_tests {
    use super::*;

    #[test]
    fn every_registered_effect_uses_native_radiant_metadata_and_processor() {
        let context = ProcessContext {
            sample_rate: 48_000.0,
            tempo_bpm: 120.0,
            start_beat: 1.25,
            playing: true,
        };

        for definition in EFFECTS {
            let parameters = parameter_definitions(definition.id)
                .unwrap_or_else(|| panic!("{} has no native parameter metadata", definition.name));
            assert!(
                !parameters.is_empty(),
                "{} has no parameters",
                definition.name
            );

            let mut processor = NativeRadiantProcessor::new(definition.id)
                .unwrap_or_else(|error| panic!("{} did not construct: {error:?}", definition.name));
            processor
                .prepare(context.sample_rate)
                .unwrap_or_else(|error| panic!("{} did not prepare: {error:?}", definition.name));

            let mut left = (0..256)
                .map(|sample| (sample as f32 * 0.031).sin() * 0.1)
                .collect::<Vec<_>>();
            let mut right = left.clone();
            processor.process(&mut left, &mut right, context);

            assert!(
                left.iter()
                    .chain(right.iter())
                    .all(|sample| sample.is_finite()),
                "{} produced a non-finite sample",
                definition.name
            );
        }
    }
}
