//! Charcoal audio: plays short sounds from memory on the default output.
//!
//! kira types stay inside this crate (AGENTS.md §3).

use std::error::Error;
use std::sync::Arc;

use kira::sound::static_sound::{StaticSoundData, StaticSoundSettings};
use kira::{AudioManager, AudioManagerSettings, DefaultBackend, Frame};

/// A mono sound held in memory. Cheap to clone.
#[derive(Clone)]
pub struct Sound(StaticSoundData);

impl Sound {
    /// `samples` are -1..1, `rate` of them per second.
    pub fn from_samples(rate: u32, samples: &[f32]) -> Self {
        let frames: Arc<[Frame]> = samples
            .iter()
            .map(|&s| Frame { left: s, right: s })
            .collect();
        Sound(StaticSoundData {
            sample_rate: rate,
            frames,
            settings: StaticSoundSettings::default(),
            slice: None,
        })
    }
}

/// How to play a sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// 1 is as recorded, 0 silent.
    pub gain: f32,
    /// Speed and pitch; 1 is as recorded.
    pub pitch: f32,
    /// -1 left, 0 centre, 1 right.
    pub pan: f32,
}

impl Default for Playback {
    fn default() -> Self {
        Playback {
            gain: 1.0,
            pitch: 1.0,
            pan: 0.0,
        }
    }
}

/// The open audio output. Sounds stop when it is dropped.
pub struct Audio(AudioManager<DefaultBackend>);

impl Audio {
    /// # Errors
    /// If there is no usable output device; a game should play on without sound.
    pub fn new() -> Result<Self, Box<dyn Error>> {
        Ok(Audio(AudioManager::new(AudioManagerSettings::default())?))
    }

    /// Starts a sound and returns at once. With too many already playing it
    /// is dropped.
    pub fn play(&mut self, sound: &Sound, p: Playback) {
        if p.gain <= 0.0 {
            return;
        }
        let data = sound
            .0
            .volume(20.0 * p.gain.log10())
            .playback_rate(f64::from(p.pitch))
            .panning(p.pan.clamp(-1.0, 1.0));
        if let Err(e) = self.0.play(data) {
            tracing::debug!("sound dropped: {e}");
        }
    }
}
