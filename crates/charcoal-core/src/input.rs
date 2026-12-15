//! One player's input for one simulation tick.
//!
//! Fixed 4-byte encoding: it is what replays store and what netcode sends.
//! Stick axes are quantized to `i8` on the sampling side, so no
//! platform-dependent float ever enters the simulation through input.

pub const INPUT_FRAME_BYTES: usize = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputFrame {
    /// Button bit flags; their meaning belongs to the game.
    pub buttons: u16,
    /// Movement axes, -127..=127, relative to the camera.
    pub move_x: i8,
    pub move_y: i8,
}

impl InputFrame {
    pub fn pressed(&self, button_bit: u16) -> bool {
        self.buttons & button_bit != 0
    }

    pub fn to_bytes(self) -> [u8; INPUT_FRAME_BYTES] {
        let [b0, b1] = self.buttons.to_le_bytes();
        [b0, b1, self.move_x as u8, self.move_y as u8]
    }

    pub fn from_bytes(bytes: [u8; INPUT_FRAME_BYTES]) -> Self {
        Self {
            buttons: u16::from_le_bytes([bytes[0], bytes[1]]),
            move_x: bytes[2] as i8,
            move_y: bytes[3] as i8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip() {
        let f = InputFrame {
            buttons: 0b1010_0000_0000_0001,
            move_x: -127,
            move_y: 64,
        };
        assert_eq!(InputFrame::from_bytes(f.to_bytes()), f);
        assert!(f.pressed(1));
        assert!(!f.pressed(2));
    }
}
