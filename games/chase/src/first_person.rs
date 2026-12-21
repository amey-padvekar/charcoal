//! First-person prototype, in practice only (docs/GAME_LOOP.md): look around
//! freely and move where you look. The look is not part of the sim: it only
//! turns the stick before input is sampled, so replays stay valid.

use charcoal_core::InputFrame;
use charcoal_math::{Vec2, Vec3};
use charcoal_renderer::PerspectiveCamera;

use crate::runner::{Runner, VIEW_LEFT_BIT, VIEW_RIGHT_BIT, view_basis};
use crate::tag::body_height;

/// Radians per unit of mouse motion.
const MOUSE: f32 = 0.0025;
/// Radians per second at full stick tilt, or with an arrow key held.
const TURN_RATE: f32 = 3.0;
/// Short of straight up and down, where forward would flip.
const MAX_PITCH: f32 = 1.4;
/// Eye height as a fraction of the body height.
const EYES: f32 = 0.92;
/// How fast the eyes follow a crouch or a stand, per second.
const EYE_RATE: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstPerson {
    /// Turn about +Y; 0 looks along -Z, positive turns left.
    yaw: f32,
    /// Positive looks up.
    pitch: f32,
    /// Eye height above the feet, eased.
    height: f32,
}

impl FirstPerson {
    /// Starts looking along `forward`.
    pub fn new(r: &Runner, forward: Vec3) -> Self {
        FirstPerson {
            yaw: (-forward.x).atan2(-forward.z),
            pitch: 0.0,
            height: body_height(r) * EYES,
        }
    }

    /// Turns by mouse motion (+y down) and by `stick` (each axis -1..1, +y
    /// up) held for `dt` seconds.
    pub fn turn(&mut self, mouse: Vec2, stick: Vec2, dt: f32) {
        let rate = TURN_RATE * dt;
        self.yaw = (self.yaw - mouse.x * MOUSE - stick.x * rate) % std::f32::consts::TAU;
        self.pitch = (self.pitch - mouse.y * MOUSE + stick.y * rate).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Turns a stick relative to the look into the one the sim expects,
    /// relative to its isometric `view`. Drops the view buttons.
    pub fn steer(&self, f: InputFrame, view: u8) -> InputFrame {
        let (sin, cos) = self.yaw.sin_cos();
        let (ahead, right) = (Vec3::new(-sin, 0.0, -cos), Vec3::new(cos, 0.0, -sin));
        // Diagonal keys are longer than a full tilt; shorten them before
        // turning, or clamping each axis would bend the direction.
        let stick = Vec2::new(f32::from(f.move_x), f32::from(f.move_y)).clamp_length_max(127.0);
        let wish = right * stick.x + ahead * stick.y;
        let (screen_right, screen_up) = view_basis(view);
        InputFrame {
            buttons: f.buttons & !(VIEW_LEFT_BIT | VIEW_RIGHT_BIT),
            move_x: wish.dot(screen_right).round() as i8,
            move_y: wish.dot(screen_up).round() as i8,
        }
    }

    /// The view from runner `r`, drawn with its feet at `feet`.
    pub fn camera(&mut self, r: &Runner, feet: Vec3, dt: f32) -> PerspectiveCamera {
        let target = body_height(r) * EYES;
        self.height += (target - self.height) * (1.0 - (-EYE_RATE * dt).exp());
        let eye = feet + Vec3::Y * self.height;
        let (sin, cos) = self.yaw.sin_cos();
        let (up, flat) = self.pitch.sin_cos();
        PerspectiveCamera {
            eye,
            target: eye + Vec3::new(-sin * flat, up, -cos * flat),
            fov_y: PerspectiveCamera::DEFAULT_FOV_Y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_where_it_looks_from_every_view() {
        let r = Runner::default();
        for forward in [Vec3::X, Vec3::NEG_Z, Vec3::new(0.6, 0.0, 0.8)] {
            let fp = FirstPerson::new(&r, forward);
            for view in 0..4 {
                let (right, up) = view_basis(view);
                let world = |x, y| {
                    let f = InputFrame {
                        buttons: VIEW_LEFT_BIT | 1,
                        move_x: x,
                        move_y: y,
                    };
                    let f = fp.steer(f, view);
                    assert_eq!(f.buttons, 1);
                    (right * f32::from(f.move_x) + up * f32::from(f.move_y)) / 127.0
                };
                assert!((world(0, 127) - forward).length() < 0.02);
                let side = forward.cross(Vec3::Y);
                assert!((world(127, 0) - side).length() < 0.02);
                // Both keys: diagonal, at full speed and no more.
                let diagonal = (forward + side).normalize();
                assert!((world(127, 127) - diagonal).length() < 0.02);
            }
        }
    }

    #[test]
    fn mouse_and_stick_turn_the_same_way() {
        let r = Runner::default();
        let look = |mouse: Vec2, stick: Vec2| {
            let mut fp = FirstPerson::new(&r, Vec3::NEG_Z);
            fp.turn(mouse, stick, 0.1);
            let c = fp.camera(&r, Vec3::ZERO, 0.1);
            c.target - c.eye
        };
        // Right and up: +X and +Y when looking along -Z.
        for d in [
            look(Vec2::new(50.0, -50.0), Vec2::ZERO),
            look(Vec2::ZERO, Vec2::ONE),
        ] {
            assert!(d.x > 0.05 && d.y > 0.05 && d.z < 0.0, "{d}");
        }
        // However hard it is pushed, up never flips over.
        let d = look(Vec2::new(0.0, -1e6), Vec2::ZERO);
        assert!(d.y > 0.9 && d.z < 0.0, "{d}");
    }
}
