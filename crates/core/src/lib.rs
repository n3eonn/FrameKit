//! FrameKit core: the platform-independent overlay model.
//!
//! * [`model`]   – the document tree of containers and widgets
//! * [`layout`]  – measuring and arranging nodes (shared by editor and overlay)
//! * [`display`] – the display list both renderers paint
//! * [`metrics`] – metric ids, units, the telemetry store and sensor descriptions
//! * [`expr`]    – the restricted expression language
//! * [`frames`]  – FPS / frametime statistics from measured presents
//! * [`capture`] – benchmark recordings (CSV + summary)
//! * [`ops`]     – structural editing operations
//! * [`presets`] – primitive defaults, smart widgets and layout presets
//! * [`profile`] – profiles, settings and JSON storage

pub mod capture;
pub mod color;
pub mod display;
pub mod expr;
pub mod format;
pub mod frames;
pub mod icons;
pub mod layout;
pub mod metrics;
pub mod model;
pub mod ops;
pub mod presets;
pub mod profile;
pub mod sim;
pub mod styles;

pub use color::Color;
