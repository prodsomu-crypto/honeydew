//! Track-freeze identity and sound-state invalidation.
//!
//! Mixer strip controls and sends are deliberately excluded: frozen audio is captured before the
//! channel strip, so those controls remain live. The rest of the song is included conservatively
//! because sidechains and MIDI sends can make one channel depend on another.

use std::hash::{Hash, Hasher};

use crate::song::Song;

/// A stable-for-this-build fingerprint of the audio-affecting project state.
///
/// The formatted model is hashed rather than serializing a second project format. This is deliberately
/// conservative: editing another channel may invalidate a freeze when that channel could be a sidechain
/// source. That is preferable to silently playing stale audio.
pub fn fingerprint(song: &Song) -> u64 {
    let mut source = song.clone();

    // Project identity, playhead, zooms, sections and playlist arrangement do not change rendered audio.
    source.title.clear();
    source.key_root = 0;
    source.key_scale = 0;
    source.play_loop = None;
    source.file = Default::default();
    source.master_below = None;
    source.sections.clear();
    // The master rack is after every channel's freeze point.
    if let Some(master) = source.channels.first_mut() {
        master.rack.modules.clear();
    }

    for channel in &mut source.channels {
        channel.name.clear();
        channel.zipped = false;
        channel.hue = 0.0;
        // Volume, pan, mute and solo are downstream of the freeze point.
        channel.params.0[..4].fill(0.0);
        // The channel's pre-fader sends and strip are downstream too.
        channel.file.sends.clear();
        channel.file.view = [0.0; 2];
        channel.file.record_armed = false;
        channel.file.input_monitoring = false;
        channel.file.guid = [0; 16];
        channel.file.preset_name.clear();
        channel.file.names = Default::default();
        channel.file.rack_order = Default::default();
        channel.file.cc_links.clear();
        channel.file.midi_input = Default::default();
        channel.file.freeze = None;

        // Keep MIDI sends and modulations: they can change another channel's sound.
        for module in &mut channel.rack.modules {
            module.minimized = false;
        }
        for lane in &mut channel.lanes {
            lane.label.clear();
            lane.hidden = false;
            lane.collapsed = false;
            lane.file.current_clip_id = 0;
            lane.file.custom_label.clear();
            for clip in &mut lane.clips {
                // Editor zoom does not change the clip's timing or audio data.
                clip.file.zoom = [0.0; 4];
            }
        }
    }

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    "honeydew-track-freeze-v1".hash(&mut hasher);
    format!("{source:?}").hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::{ChannelKind, SynthKind};

    #[test]
    fn mixer_strip_edits_do_not_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let before = fingerprint(&song);
        song.channels[1].params.0[0] = 0.37;
        song.channels[1].params.0[1] = 0.8;
        song.channels[1].params.0[2] = 1.0;
        song.channels[1].params.0[3] = 1.0;
        assert_eq!(before, fingerprint(&song));
    }

    #[test]
    fn editor_and_track_display_changes_do_not_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let before = fingerprint(&song);
        song.title = "Renamed".into();
        song.channels[1].name = "New track name".into();
        song.channels[1].hue = 0.87;
        song.channels[1].zipped = true;
        song.channels[1].lanes[0].hidden = true;
        song.channels[1].lanes[0].collapsed = true;
        song.channels[1].lanes[0].label = "Visible label".into();
        song.file.playlist_view = [12.0, 4.0, 2.0, 3.0];
        assert_eq!(before, fingerprint(&song));
    }

    #[test]
    fn instrument_edits_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let before = fingerprint(&song);
        song.channels[1].rack.modules[0].params[0] += 0.1;
        assert_ne!(before, fingerprint(&song));
    }
}
