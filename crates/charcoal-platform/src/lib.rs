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
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, WindowEvent};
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
    ControlRight,
    AltRight,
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
            KeyCode::ControlRight => Key::ControlRight,
            KeyCode::AltRight => Key::AltRight,
            _ => return None,
        })
    }

    fn bit(self) -> u32 {
        1 << self as u32
    }
}

mod gamepad;
pub use gamepad::{Button, Gamepad};

/// Which tracked keys are held right now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Keyboard {
    down: u32,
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
    /// connected gamepad, in the order they connected. `mouse` is how far the
    /// mouse moved since the last frame (+x right, +y down).
    fn frame(&mut self, keys: &Keyboard, pads: &[Gamepad], mouse: [f32; 2]) -> Flow;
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
        mouse: [0.0; 2],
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
    mouse: [f32; 2],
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
            WindowEvent::RedrawRequested => {
                self.pads.poll();
                if self
                    .app
                    .frame(&self.keys, &self.pads.now, std::mem::take(&mut self.mouse))
                    == Flow::Exit
                {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event {
            self.mouse[0] += x as f32;
            self.mouse[1] += y as f32;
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
