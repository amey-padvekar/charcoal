//! Math types for the whole engine.
//!
//! glam is built with `libm` and `scalar-math`, so every crate that uses
//! these types gets the same results on Windows x86-64 and macOS ARM64.

/// View and projection matrix builders (renderer cameras).
pub use glam::camera;
pub use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
