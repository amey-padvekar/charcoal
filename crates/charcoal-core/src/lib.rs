//! Charcoal engine core.
//!
//! Everything here that a simulation touches is deterministic across
//! platforms (ADR-0001 D5, D6): integer time, a self-contained RNG, a fixed
//! checksum algorithm and a fixed-size input encoding.

pub mod checksum;
pub mod input;
pub mod replay;
pub mod rng;
pub mod sim;
pub mod time;

pub use checksum::Checksum;
pub use input::InputFrame;
pub use replay::Replay;
pub use rng::Pcg32;
pub use sim::{Simulation, run_replay};
pub use time::FixedClock;
