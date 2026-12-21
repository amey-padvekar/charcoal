//! Gamepads, over gilrs. Its types stay in this file: the app sees one
//! [`Gamepad`] snapshot per connected pad, each frame.

/// Buttons the app can read, by position (South is A on Xbox, Cross on PlayStation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    South,
    East,
    West,
    North,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    Start,
    Select,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

impl Button {
    const ALL: [Button; 14] = [
        Button::South,
        Button::East,
        Button::West,
        Button::North,
        Button::LeftShoulder,
        Button::RightShoulder,
        Button::LeftTrigger,
        Button::RightTrigger,
        Button::Start,
        Button::Select,
        Button::DPadUp,
        Button::DPadDown,
        Button::DPadLeft,
        Button::DPadRight,
    ];

    fn bit(self) -> u16 {
        1 << self as u16
    }

    fn gilrs(self) -> gilrs::Button {
        use gilrs::Button as G;
        match self {
            Button::South => G::South,
            Button::East => G::East,
            Button::West => G::West,
            Button::North => G::North,
            Button::LeftShoulder => G::LeftTrigger,
            Button::RightShoulder => G::RightTrigger,
            Button::LeftTrigger => G::LeftTrigger2,
            Button::RightTrigger => G::RightTrigger2,
            Button::Start => G::Start,
            Button::Select => G::Select,
            Button::DPadUp => G::DPadUp,
            Button::DPadDown => G::DPadDown,
            Button::DPadLeft => G::DPadLeft,
            Button::DPadRight => G::DPadRight,
        }
    }
}

/// One gamepad's state this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Gamepad {
    /// Stays the same while the pad is connected, whatever other pads do.
    pub id: usize,
    /// Left stick, each axis -1..1, +y up; small values are already zero.
    pub stick: [f32; 2],
    /// Right stick, the same way.
    pub look: [f32; 2],
    down: u16,
}

impl Gamepad {
    /// A pad state, for tests and replays of pad input.
    pub fn new(stick: [f32; 2], down: &[Button]) -> Self {
        Gamepad {
            id: 0,
            stick,
            look: [0.0; 2],
            down: down.iter().fold(0, |d, b| d | b.bit()),
        }
    }

    pub fn is_down(&self, b: Button) -> bool {
        self.down & b.bit() != 0
    }
}

/// Stick values inside this radius read as zero, so a worn stick does not drift.
const DEAD_ZONE: f32 = 0.15;

/// Scales the stick so the dead zone edge is 0 and full tilt stays 1.
fn dead_zone([x, y]: [f32; 2]) -> [f32; 2] {
    let len = (x * x + y * y).sqrt();
    if len <= DEAD_ZONE {
        return [0.0; 2];
    }
    let scale = ((len - DEAD_ZONE) / (1.0 - DEAD_ZONE)).min(1.0) / len;
    [x * scale, y * scale]
}

/// Connected pads, in the order they connected.
pub(crate) struct Pads {
    gilrs: Option<gilrs::Gilrs>,
    pub now: Vec<Gamepad>,
}

impl Pads {
    pub fn new() -> Self {
        let gilrs = match gilrs::Gilrs::new() {
            Ok(g) => {
                for (_, pad) in g.gamepads() {
                    tracing::info!(name = pad.name(), "gamepad connected");
                }
                Some(g)
            }
            Err(e) => {
                tracing::warn!("gamepads unavailable: {e}");
                None
            }
        };
        Pads {
            gilrs,
            now: Vec::new(),
        }
    }

    /// Reads every pad's state; call once per frame.
    pub fn poll(&mut self) {
        let Some(g) = &mut self.gilrs else {
            return;
        };
        while let Some(ev) = g.next_event() {
            match ev.event {
                gilrs::EventType::Connected => {
                    tracing::info!(name = g.gamepad(ev.id).name(), "gamepad connected");
                }
                gilrs::EventType::Disconnected => tracing::info!("gamepad disconnected"),
                _ => {}
            }
        }
        self.now.clear();
        for (id, pad) in g.gamepads() {
            let axis = |a| pad.value(a);
            let down = Button::ALL
                .iter()
                .filter(|b| pad.is_pressed(b.gilrs()))
                .fold(0, |d, b| d | b.bit());
            self.now.push(Gamepad {
                id: id.into(),
                stick: dead_zone([axis(gilrs::Axis::LeftStickX), axis(gilrs::Axis::LeftStickY)]),
                look: dead_zone([
                    axis(gilrs::Axis::RightStickX),
                    axis(gilrs::Axis::RightStickY),
                ]),
                down,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_dead_zone() {
        let p = Gamepad::new([0.0; 2], &[Button::South, Button::DPadLeft]);
        assert!(p.is_down(Button::South) && p.is_down(Button::DPadLeft));
        assert!(!p.is_down(Button::East));
        assert_eq!(dead_zone([0.1, 0.05]), [0.0; 2]);
        assert_eq!(dead_zone([1.0, 0.0]), [1.0, 0.0]);
        let [x, y] = dead_zone([0.0, 0.575]);
        assert!(
            x == 0.0 && (y - 0.5).abs() < 1e-6,
            "halfway past the dead zone: {y}"
        );
        // Past full tilt (square stick corners) stays at length 1.
        let [x, y] = dead_zone([1.0, 1.0]);
        assert!(((x * x + y * y).sqrt() - 1.0).abs() < 1e-6);
    }
}
