//! Per-track freeze identity and sound-state invalidation.
//!
//! Mixer strip controls and sends are downstream of the freeze point and deliberately excluded.
//! A freeze includes its own channel plus upstream MIDI-send, modulation and sidechain dependencies,
//! so unrelated tracks can be added or edited without invalidating every freeze in the project.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use crate::song::Song;

/// A sound-affecting fingerprint for one channel.
///
/// The master timing settings are global. Other channels are included only when their output or
/// control data can affect this channel: sidechain key sources, incoming MIDI sends, or modulation
/// sources. Dependencies are followed transitively so a sidechain source that itself receives MIDI
/// or another sidechain is covered too.
pub fn fingerprint(song: &Song, channel_id: i32) -> u64 {
    let mut included = HashSet::new();
    included.insert(channel_id);
    included.insert(0); // The master carries the global tempo automation lane.

    loop {
        let before = included.len();
        let current: Vec<i32> = included.iter().copied().collect();

        for id in current {
            let Some(channel) = song.channels.iter().find(|channel| channel.id == id) else {
                continue;
            };

            // The current channel's audio can be keyed by these upstream channel outputs.
            for module in &channel.rack.modules {
                if let Some(source) = module.key_source() {
                    included.insert(source);
                }
            }

            // Other channels can send MIDI notes/CCs or modulation values into this channel.
            for source in &song.channels {
                let sends_midi_here = source
                    .file
                    .midi_sends
                    .iter()
                    .any(|send| send.enabled && send.target_channel_id == id);
                let modulates_here = source
                    .file
                    .modulations
                    .iter()
                    .any(|modulation| modulation.channel == id);
                if sends_midi_here || modulates_here {
                    included.insert(source.id);
                }
            }
        }

        if included.len() == before {
            break;
        }
    }

    let mut source = song.clone();

    // Only the selected channel, the master clock and actual upstream dependencies affect this render.
    source
        .channels
        .retain(|channel| included.contains(&channel.id));
    source.title.clear();
    source.play_loop = None;
    source.file = Default::default();
    source.master_below = None;
    source.sections.clear();

    for channel in &mut source.channels {
        channel.name.clear();
        channel.zipped = false;
        channel.hue = 0.0;
        // Volume, pan, mute and solo are downstream of the freeze point.
        channel.params.0[..4].fill(0.0);
        channel.bus_id = -1;
        channel.output_bus = -1;
        // Mixer sends are downstream of the freeze point.
        channel.file.sends.clear();
        // A track's outgoing MIDI sends do not change its own rendered audio. Keep them on dependency
        // channels because they can be the route by which MIDI reaches the frozen target.
        if channel.id == channel_id {
            channel.file.midi_sends.clear();
        }
        channel.file.view = [0.0; 2];
        channel.file.guid = [0; 16];
        channel.file.preset_name.clear();
        channel.file.names = Default::default();
        channel.file.rack_order = Default::default();
        channel.file.cc_links.clear();
        channel.file.freeze = None;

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
                clip.file.zoom = [0.0; 4];
            }
        }
    }

    // The master rack is downstream from every channel's freeze point.
    if let Some(master) = source.channels.iter_mut().find(|channel| channel.id == 0) {
        master.rack.modules.clear();
    }

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    "honeydew-track-freeze-v2".hash(&mut hasher);
    format!("{source:?}").hash(&mut hasher);
    hasher.finish()
}

/// Whether channel audio is routed into this channel before its rack runs. A freeze captures that
/// input along with the channel's own source, while the original sends would remain live afterward.
pub fn has_incoming_audio(song: &Song, channel_id: i32) -> bool {
    song.channels.iter().any(|source| {
        source.id != 0
            && source.id != channel_id
            && (source
                .file
                .sends
                .iter()
                .any(|send| send.target_channel_id == channel_id)
                || source
                    .drum_kit
                    .iter()
                    .flat_map(|kit| &kit.slots)
                    .any(|slot| slot.file.send_target == channel_id))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::{ChannelKind, MidiSend, SynthKind};

    fn song_with_two_synths() -> Song {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        song
    }

    #[test]
    fn mixer_strip_edits_do_not_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let id = song.channels[1].id;
        let before = fingerprint(&song, id);
        song.channels[1].params.0[0] = 0.37;
        song.channels[1].params.0[1] = 0.8;
        song.channels[1].params.0[2] = 1.0;
        song.channels[1].params.0[3] = 1.0;
        assert_eq!(before, fingerprint(&song, id));
    }

    #[test]
    fn editor_and_track_display_changes_do_not_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let id = song.channels[1].id;
        let before = fingerprint(&song, id);
        song.title = "Renamed".into();
        song.channels[1].name = "New track name".into();
        song.channels[1].hue = 0.87;
        song.channels[1].zipped = true;
        song.channels[1].lanes[0].hidden = true;
        song.channels[1].lanes[0].collapsed = true;
        song.channels[1].lanes[0].label = "Visible label".into();
        song.file.playlist_view = [12.0, 4.0, 2.0, 3.0];
        assert_eq!(before, fingerprint(&song, id));
    }

    #[test]
    fn adding_an_unrelated_channel_does_not_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let id = song.channels[1].id;
        let before = fingerprint(&song, id);
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        assert_eq!(before, fingerprint(&song, id));
    }

    #[test]
    fn incoming_midi_send_changes_invalidate_the_target_freeze() {
        let mut song = song_with_two_synths();
        let target = song.channels[2].id;
        let before = fingerprint(&song, target);
        song.channels[1].file.midi_sends.push(MidiSend {
            target_channel_id: target,
            enabled: true,
        });
        assert_ne!(before, fingerprint(&song, target));
        let with_send = fingerprint(&song, target);
        song.channels[1].file.midi_sends[0].enabled = false;
        assert_ne!(with_send, fingerprint(&song, target));
        assert_eq!(before, fingerprint(&song, target));
    }

    #[test]
    fn instrument_edits_invalidate_a_freeze() {
        let mut song = Song::default();
        song.add_channel(ChannelKind::Synth(SynthKind::MiniSynth));
        let id = song.channels[1].id;
        let before = fingerprint(&song, id);
        song.channels[1].rack.modules[0].params[0] += 0.1;
        assert_ne!(before, fingerprint(&song, id));
    }
}
