//! Recorded inputs for deterministic replay.
//!
//! Binary format, little-endian:
//! `b"CHRP"`, version `u16`, seed `u64`, players `u8`, ticks `u32`,
//! then `ticks * players` 4-byte input frames, tick-major.

use std::io::{self, Read, Write};

use crate::input::{INPUT_FRAME_BYTES, InputFrame};

const MAGIC: &[u8; 4] = b"CHRP";
pub const REPLAY_VERSION: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub seed: u64,
    players: u8,
    frames: Vec<InputFrame>,
}

impl Replay {
    pub fn new(seed: u64, players: u8) -> Self {
        assert!(players > 0, "a replay needs at least one player");
        Self {
            seed,
            players,
            frames: Vec::new(),
        }
    }

    pub fn players(&self) -> u8 {
        self.players
    }

    /// Appends one tick: one input per player, in player order.
    pub fn push_tick(&mut self, inputs: &[InputFrame]) {
        assert_eq!(
            inputs.len(),
            usize::from(self.players),
            "one input per player"
        );
        self.frames.extend_from_slice(inputs);
    }

    pub fn tick_count(&self) -> usize {
        self.frames.len() / usize::from(self.players)
    }

    /// Inputs for each tick in order, one slice of `players` frames per tick.
    pub fn ticks(&self) -> impl Iterator<Item = &[InputFrame]> {
        self.frames.chunks_exact(usize::from(self.players))
    }

    pub fn write_to(&self, mut w: impl Write) -> io::Result<()> {
        w.write_all(MAGIC)?;
        w.write_all(&REPLAY_VERSION.to_le_bytes())?;
        w.write_all(&self.seed.to_le_bytes())?;
        w.write_all(&[self.players])?;
        let ticks = u32::try_from(self.tick_count())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "replay too long"))?;
        w.write_all(&ticks.to_le_bytes())?;
        for f in &self.frames {
            w.write_all(&f.to_bytes())?;
        }
        Ok(())
    }

    pub fn read_from(mut r: impl Read) -> io::Result<Self> {
        let mut magic = [0; 4];
        r.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(invalid("not a Charcoal replay"));
        }
        let version = u16::from_le_bytes(read_array(&mut r)?);
        if version != REPLAY_VERSION {
            return Err(invalid(&format!(
                "replay version {version}, expected {REPLAY_VERSION}"
            )));
        }
        let seed = u64::from_le_bytes(read_array(&mut r)?);
        let [players] = read_array(&mut r)?;
        if players == 0 {
            return Err(invalid("replay has zero players"));
        }
        let ticks = u32::from_le_bytes(read_array(&mut r)?);
        let count = ticks as usize * usize::from(players);
        // Read frame by frame instead of trusting `count` for an allocation size.
        let mut frames = Vec::new();
        for _ in 0..count {
            frames.push(InputFrame::from_bytes(read_array::<INPUT_FRAME_BYTES>(
                &mut r,
            )?));
        }
        Ok(Self {
            seed,
            players,
            frames,
        })
    }
}

fn read_array<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut buf = [0; N];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Replay {
        let mut r = Replay::new(99, 2);
        for t in 0..10i8 {
            r.push_tick(&[
                InputFrame {
                    buttons: t as u16,
                    move_x: t,
                    move_y: -t,
                },
                InputFrame::default(),
            ]);
        }
        r
    }

    #[test]
    fn round_trips_through_bytes() {
        let r = sample();
        let mut bytes = Vec::new();
        r.write_to(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 4 + 2 + 8 + 1 + 4 + 10 * 2 * INPUT_FRAME_BYTES);
        assert_eq!(Replay::read_from(bytes.as_slice()).unwrap(), r);
    }

    #[test]
    fn rejects_bad_magic_version_and_truncation() {
        let mut bytes = Vec::new();
        sample().write_to(&mut bytes).unwrap();

        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(Replay::read_from(bad.as_slice()).is_err());

        let mut bad = bytes.clone();
        bad[4] = 2;
        assert!(Replay::read_from(bad.as_slice()).is_err());

        let truncated = &bytes[..bytes.len() - 1];
        assert!(Replay::read_from(truncated).is_err());
    }
}
