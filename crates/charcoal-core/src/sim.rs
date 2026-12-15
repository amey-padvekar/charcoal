//! The contract a deterministic simulation implements (ADR-0001 D6).

use crate::input::InputFrame;
use crate::replay::Replay;

/// A fixed-step simulation whose next state depends only on its current
/// state and this tick's inputs.
pub trait Simulation {
    /// Advances one tick. `inputs` has one frame per player, in player order.
    fn step(&mut self, inputs: &[InputFrame]);

    /// Checksum of the full simulation state after the last step.
    fn checksum(&self) -> u64;
}

/// Runs every tick of `replay` and returns the checksum after each tick.
pub fn run_replay<S: Simulation>(sim: &mut S, replay: &Replay) -> Vec<u64> {
    replay
        .ticks()
        .map(|inputs| {
            sim.step(inputs);
            sim.checksum()
        })
        .collect()
}
