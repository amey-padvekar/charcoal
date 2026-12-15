//! A replayed input recording must give identical per-tick checksums.

use charcoal_core::{Checksum, InputFrame, Pcg32, Replay, Simulation, run_replay};

/// Toy two-player sim: positions driven by input plus RNG jitter.
struct Toy {
    rng: Pcg32,
    pos: [(f32, f32); 2],
}

impl Toy {
    fn new(seed: u64) -> Self {
        Self {
            rng: Pcg32::new(seed, 0),
            pos: [(0.0, 0.0); 2],
        }
    }
}

impl Simulation for Toy {
    fn step(&mut self, inputs: &[InputFrame]) {
        for (p, input) in self.pos.iter_mut().zip(inputs) {
            let jitter = self.rng.next_f32() * 0.01;
            p.0 += f32::from(input.move_x) / 127.0 * 0.1 + jitter;
            p.1 += f32::from(input.move_y) / 127.0 * 0.1 - jitter;
        }
    }

    fn checksum(&self) -> u64 {
        let mut c = Checksum::new();
        let (state, inc) = self.rng.state();
        c.write_u64(state);
        c.write_u64(inc);
        for (x, y) in self.pos {
            c.write_f32(x);
            c.write_f32(y);
        }
        c.finish()
    }
}

fn recording(seed: u64, ticks: u32) -> Replay {
    let mut inputs = Pcg32::new(seed, 1);
    let mut r = Replay::new(seed, 2);
    for _ in 0..ticks {
        let mut frame = || InputFrame {
            buttons: inputs.next_u32() as u16,
            move_x: (inputs.next_u32() % 255) as i8,
            move_y: (inputs.next_u32() % 255) as i8,
        };
        let tick = [frame(), frame()];
        r.push_tick(&tick);
    }
    r
}

#[test]
fn same_replay_gives_same_checksums_every_tick() {
    let replay = recording(1234, 600);
    let a = run_replay(&mut Toy::new(replay.seed), &replay);
    let b = run_replay(&mut Toy::new(replay.seed), &replay);
    assert_eq!(a.len(), 600);
    assert_eq!(a, b);
}

#[test]
fn replay_survives_serialization() {
    let replay = recording(5, 120);
    let mut bytes = Vec::new();
    replay.write_to(&mut bytes).unwrap();
    let loaded = Replay::read_from(bytes.as_slice()).unwrap();
    assert_eq!(
        run_replay(&mut Toy::new(replay.seed), &replay),
        run_replay(&mut Toy::new(loaded.seed), &loaded)
    );
}

#[test]
fn one_changed_input_diverges_from_that_tick_on() {
    let replay = recording(77, 100);
    let mut changed = Replay::new(replay.seed, 2);
    for (t, tick) in replay.ticks().enumerate() {
        let mut tick = [tick[0], tick[1]];
        if t == 50 {
            tick[1].move_x = tick[1].move_x.wrapping_add(1);
        }
        changed.push_tick(&tick);
    }
    let a = run_replay(&mut Toy::new(replay.seed), &replay);
    let b = run_replay(&mut Toy::new(replay.seed), &changed);
    assert_eq!(a[..50], b[..50]);
    assert!(a[50..].iter().zip(&b[50..]).all(|(x, y)| x != y));
}
