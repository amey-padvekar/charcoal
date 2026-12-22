//! Charcoal platform layer: one window, the event loop, keyboard and gamepad state.
//!
//! winit types stay inside this crate (AGENTS.md §3). Other crates get a
//! [`Window`] that implements the `raw-window-handle` traits, so the
//! renderer can draw to it without depending on winit.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, WindowId};

pub struct WindowConfig {
    pub title: String,
    /// Logical (DPI-independent) size.
    pub width: u32,
    pub height: u32,
}

/// A handle to the game window. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Window {
    inner: Arc<winit::window::Window>,
    mouse_captured: Arc<AtomicBool>,
}

impl Window {
    /// Drawable size in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        let s = self.inner.inner_size();
        (s.width, s.height)
    }

    /// Hides the mouse pointer and keeps it in the window, for looking
    /// around. Only while the window has focus, so call it every frame with
    /// what the game wants; it does nothing when that has not changed.
    pub fn capture_mouse(&self, on: bool) {
        let on = on && self.inner.has_focus();
        if self.mouse_captured.swap(on, Ordering::Relaxed) == on {
            return;
        }
        let grabbed = if on {
            // Not every system can lock the pointer in place.
            self.inner
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.inner.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            self.inner.set_cursor_grab(CursorGrabMode::None)
        };
        if let Err(e) = grabbed {
            tracing::warn!("mouse capture: {e}");
        }
        self.inner.set_cursor_visible(!on);
    }
}

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.inner.window_handle()
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.inner.display_handle()
    }
}

/// Keys the engine tracks. Physical positions, so WASD works on any layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    W,
    A,
    S,
    D,
    Up,
    Down,
    Left,
    Right,
    ShiftLeft,
    ShiftRight,
    Space,
    Enter,
    Q,
    E,
    Escape,
    F1,
    G,
    C,
    F,
    V,
    M,
    T,
    ControlRight,
    AltRight,
    R,
    Y,
    Z,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    Minus,
    Equal,
}

impl Key {
    fn from_code(code: KeyCode) -> Option<Self> {
        Some(match code {
            KeyCode::KeyW => Key::W,
            KeyCode::KeyA => Key::A,
            KeyCode::KeyS => Key::S,
            KeyCode::KeyD => Key::D,
            KeyCode::ArrowUp => Key::Up,
            KeyCode::ArrowDown => Key::Down,
            KeyCode::ArrowLeft => Key::Left,
            KeyCode::ArrowRight => Key::Right,
            KeyCode::ShiftLeft => Key::ShiftLeft,
            KeyCode::ShiftRight => Key::ShiftRight,
            KeyCode::Space => Key::Space,
            KeyCode::Enter => Key::Enter,
            KeyCode::KeyQ => Key::Q,
            KeyCode::KeyE => Key::E,
            KeyCode::Escape => Key::Escape,
            KeyCode::F1 => Key::F1,
            KeyCode::KeyG => Key::G,
            KeyCode::KeyC => Key::C,
            KeyCode::KeyF => Key::F,
            KeyCode::KeyV => Key::V,
            KeyCode::KeyM => Key::M,
            KeyCode::KeyT => Key::T,
            KeyCode::ControlRight => Key::ControlRight,
            KeyCode::AltRight => Key::AltRight,
            KeyCode::KeyR => Key::R,
            KeyCode::KeyY => Key::Y,
            KeyCode::KeyZ => Key::Z,
            KeyCode::Digit1 => Key::Digit1,
            KeyCode::Digit2 => Key::Digit2,
            KeyCode::Digit3 => Key::Digit3,
            KeyCode::Digit4 => Key::Digit4,
            KeyCode::Digit5 => Key::Digit5,
            KeyCode::Digit6 => Key::Digit6,
            KeyCode::Digit7 => Key::Digit7,
            KeyCode::Digit8 => Key::Digit8,
            KeyCode::Digit9 => Key::Digit9,
            KeyCode::Minus => Key::Minus,
            KeyCode::Equal => Key::Equal,
            _ => return None,
        })
    }

    fn bit(self) -> u64 {
        1 << self as u64
    }
}

mod gamepad;
pub use gamepad::{Button, Gamepad};

/// Which tracked keys are held right now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Keyboard {
    down: u64,
}

/// The mouse this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mouse {
    /// How far it moved since the last frame (+x right, +y down).
    pub moved: [f32; 2],
    /// Where it is in the window: 0..1 from the left and from the top.
    /// `None` outside the window.
    pub at: Option<[f32; 2]>,
    /// The left button is held.
    pub left: bool,
    /// Buttons that went down since the last frame, even if already up again.
    pub left_pressed: bool,
    pub right_pressed: bool,
}

impl Keyboard {
    pub fn is_down(&self, key: Key) -> bool {
        self.down & key.bit() != 0
    }

    fn set(&mut self, key: Key, down: bool) {
        if down {
            self.down |= key.bit();
        } else {
            self.down &= !key.bit();
        }
    }
}

/// Where this system keeps an app's per-user files, such as saves. The
/// directory may not exist yet. `None` if the system does not say.
pub fn data_dir(app: &str) -> Option<std::path::PathBuf> {
    let env = |name| std::env::var_os(name).map(std::path::PathBuf::from);
    let base = if cfg!(target_os = "windows") {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))
    };
    // An empty or relative value would put saves in the working directory.
    base.filter(|b| b.is_absolute()).map(|b| b.join(app))
}

/// Whether the app wants to keep running after a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Exit,
}

/// What a game implements to run on the platform layer.
pub trait App {
    /// Called once, when the window exists.
    fn start(&mut self, window: Window) -> Result<(), Box<dyn Error>>;
    /// Drawable size changed, in physical pixels. May be 0 when minimized.
    fn resized(&mut self, width: u32, height: u32);
    /// Called once per displayed frame, with the keys held and each
    /// connected gamepad, in the order they connected.
    fn frame(&mut self, keys: &Keyboard, pads: &[Gamepad], mouse: &Mouse) -> Flow;
}

/// Opens the window and runs `app` until it exits or the window closes.
pub fn run(config: WindowConfig, app: impl App) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut runner = Runner {
        config,
        app,
        window: None,
        keys: Keyboard::default(),
        mouse: Mouse::default(),
        pads: gamepad::Pads::new(),
        error: None,
    };
    event_loop.run_app(&mut runner)?;
    tracing::info!("event loop finished");
    match runner.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct Runner<A> {
    config: WindowConfig,
    app: A,
    window: Option<Window>,
    keys: Keyboard,
    mouse: Mouse,
    pads: gamepad::Pads,
    error: Option<Box<dyn Error>>,
}

impl<A: App> ApplicationHandler for Runner<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = winit::window::Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_inner_size(LogicalSize::new(self.config.width, self.config.height));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Window {
                inner: Arc::new(w),
                mouse_captured: Arc::default(),
            },
            Err(e) => {
                self.error = Some(e.into());
                event_loop.exit();
                return;
            }
        };
        let (w, h) = window.size();
        tracing::info!(width = w, height = h, "window created");
        if let Err(e) = self.app.start(window.clone()) {
            self.error = Some(e);
            event_loop.exit();
            return;
        }
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.app.resized(size.width, size.height),
            // Released keys are missed while unfocused; drop them so nothing sticks.
            WindowEvent::Focused(false) => {
                self.keys = Keyboard::default();
                self.mouse = Mouse {
                    at: self.mouse.at,
                    ..Mouse::default()
                };
                // Here too: an unfocused window may not get another frame.
                if let Some(w) = &self.window {
                    w.capture_mouse(false);
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state,
                        ..
                    },
                ..
            } => {
                if let Some(key) = Key::from_code(code) {
                    self.keys.set(key, state == ElementState::Pressed);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(w) = &self.window {
                    let (width, height) = w.size();
                    let share = |v: f64, size: u32| (v / f64::from(size.max(1))) as f32;
                    self.mouse.at = Some([share(position.x, width), share(position.y, height)]);
                }
            }
            WindowEvent::CursorLeft { .. } => self.mouse.at = None,
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                match button {
                    MouseButton::Left => {
                        self.mouse.left = down;
                        self.mouse.left_pressed |= down;
                    }
                    MouseButton::Right => self.mouse.right_pressed |= down,
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                self.pads.poll();
                let mouse = self.mouse;
                self.mouse = Mouse {
                    at: mouse.at,
                    left: mouse.left,
                    ..Mouse::default()
                };
                if self.app.frame(&self.keys, &self.pads.now, &mouse) == Flow::Exit {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event {
            self.mouse.moved[0] += x as f32;
            self.mouse.moved[1] += y as f32;
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.inner.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_tracks_each_key_separately() {
        let mut k = Keyboard::default();
        k.set(Key::Escape, true);
        k.set(Key::W, true);
        k.set(Key::W, false);
        assert!(k.is_down(Key::Escape));
        assert!(!k.is_down(Key::W));
        assert!(!k.is_down(Key::A));
    }
}
