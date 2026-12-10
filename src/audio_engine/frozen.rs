//! A frozen channel's pre-mixer audio source. Large 24-bit WAVs are kept as streamed PCM with
//! short cached heads; the sample streamer fills their rings while the real-time engine plays them.

use honeydew_audio::stream::{Pcm, Rings};

use crate::sample_cache::SampleCache;

/// The rendered audio replacing a channel's instrument and effect rack.
pub(super) struct FrozenTrack {
    pcm: Pcm,
    rings: Option<std::sync::Arc<Rings>>,
    frames: usize,
    sample_rate: u32,
    next_source_frame: Option<f64>,
}

impl FrozenTrack {
    /// Builds a runtime source only when the sample matches the freeze metadata.
    pub fn new(
        pcm: Pcm,
        expected_frames: u64,
        expected_rate: u32,
        live: bool,
        samples: &SampleCache,
    ) -> Option<Self> {
        if pcm.frames() as u64 != expected_frames
            || pcm.sample_rate() != expected_rate
            || expected_rate == 0
        {
            return None;
        }
        let rings = pcm
            .disk()
            .and_then(|streamed| Rings::new_single(vec![Some(streamed)]));
        if let Some(rings) = &rings {
            // Prime the first segment before registering it with the live streamer, avoiding a silent first block.
            rings.start(0, 0, 0, false);
            if live {
                samples.streamer().register(rings);
            }
        }
        Some(Self {
            frames: pcm.frames(),
            sample_rate: pcm.sample_rate(),
            pcm,
            rings,
            next_source_frame: Some(0.0),
        })
    }

    /// Adds the frozen source at the channel's pre-fader position.
    ///
    /// transport_frame is the engine's absolute position at this render segment. A seek or loop wrap
    /// starts a new ring segment; continuous playback advances without restarting the stream. During
    /// an offline render tail, continue_from_previous keeps the frozen source moving after the transport halts.
    pub fn render(
        &mut self,
        transport_frame: u64,
        engine_rate: f32,
        continue_from_previous: bool,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let frames = left.len().min(right.len());
        if frames == 0 || !engine_rate.is_finite() || engine_rate <= 0.0 {
            return;
        }
        let ratio = f64::from(self.sample_rate) / f64::from(engine_rate);
        let transport_start = transport_frame as f64 * ratio;
        let start = if continue_from_previous {
            self.next_source_frame.unwrap_or(transport_start)
        } else {
            transport_start
        };
        let discontinuity = self
            .next_source_frame
            .is_none_or(|next| (next - start).abs() > 1.0);
        if discontinuity && let Some(rings) = &self.rings {
            let origin = start.floor().max(0.0) as usize;
            rings.start(0, 0, origin.min(self.frames.saturating_sub(1)), false);
        }

        let mut last_source = None;
        for (index, (out_l, out_r)) in left[..frames]
            .iter_mut()
            .zip(&mut right[..frames])
            .enumerate()
        {
            let position = start + index as f64 * ratio;
            let source = position.floor().max(0.0) as usize;
            if source >= self.frames {
                *out_l = 0.0;
                *out_r = 0.0;
                continue;
            }
            let fraction = (position - source as f64) as f32;
            let a = self.frame(source).unwrap_or((0.0, 0.0));
            let b = if fraction > 0.0 && source + 1 < self.frames {
                self.frame(source + 1).unwrap_or((0.0, 0.0))
            } else if source + 1 >= self.frames {
                (0.0, 0.0)
            } else {
                a
            };
            *out_l = a.0 + (b.0 - a.0) * fraction;
            *out_r = a.1 + (b.1 - a.1) * fraction;
            last_source = Some(source.min(self.frames.saturating_sub(1)));
        }
        if let (Some(rings), Some(source)) = (&self.rings, last_source) {
            // One streamer update per block, not one atomic update per rendered sample.
            rings.advance(0, source);
        }
        self.next_source_frame = Some(start + frames as f64 * ratio);
    }

    fn frame(&self, index: usize) -> Option<(f32, f32)> {
        match &self.pcm {
            Pcm::Ram(data) => {
                let left = *data.left.get(index)?;
                let right = data
                    .right
                    .as_ref()
                    .and_then(|channel| channel.get(index))
                    .copied()
                    .unwrap_or(left);
                Some((left, right))
            }
            Pcm::Disk(_) => self.rings.as_ref()?.frame(0, index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use honeydew_audio::stream::{Source, Streamed, head_frames};
    use honeydew_audio::wav_writer::Wav24Writer;
    use std::f32::consts::TAU;
    use std::fs::File;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn streamed_24_bit_freeze_reads_past_its_cached_head() {
        const RATE: u32 = 48_000;
        const FRAMES: usize = RATE as usize * 2;
        const BLOCK: usize = 512;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "honeydew-frozen-stream-{}-{nonce}.wav",
            std::process::id()
        ));

        let file = File::create(&path).unwrap();
        let mut writer = Wav24Writer::new(file, RATE, 2).unwrap();
        let mut data = vec![0.0_f32; BLOCK * 2];
        for start in (0..FRAMES).step_by(BLOCK) {
            let count = (FRAMES - start).min(BLOCK);
            for frame in 0..count {
                let phase = (start + frame) as f32 * 440.0 * TAU / RATE as f32;
                let value = phase.sin() * 0.5;
                data[frame * 2] = value;
                data[frame * 2 + 1] = -value;
            }
            writer.write(&data[..count * 2]).unwrap();
        }
        writer.finish().unwrap().sync_all().unwrap();

        let source = Source::open(&path).unwrap();
        let tail = FRAMES.saturating_sub(head_frames(RATE));
        let streamed = Arc::new(Streamed::new(source, &[0, tail]).unwrap());
        let pcm = Pcm::Disk(streamed);
        let samples = SampleCache::default();
        let mut frozen = FrozenTrack::new(pcm, FRAMES as u64, RATE, false, &samples).unwrap();
        assert_eq!(frozen.rings.as_ref().unwrap().voices(), 1);
        let mut left = vec![0.0; BLOCK];
        let mut right = vec![0.0; BLOCK];
        let mut late_peak = 0.0_f32;

        for start in (0..FRAMES).step_by(BLOCK) {
            frozen.render(start as u64, RATE as f32, false, &mut left, &mut right);
            if start >= head_frames(RATE) + BLOCK {
                late_peak = late_peak.max(
                    left.iter()
                        .fold(0.0_f32, |peak, value| peak.max(value.abs())),
                );
            }
        }

        assert!(late_peak > 0.4, "streamed tail was silent: {late_peak}");
        drop(frozen);
        let _ = std::fs::remove_file(path);
    }
}
