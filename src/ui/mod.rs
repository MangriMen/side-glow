//! The windows of SideGlow: settings, tray, glow and zone-preview overlays. The app uses
//! only what is re-exported here.

mod fonts;
mod geometry;
mod glow;
mod glow_mesh;
mod glow_window;
mod hover;
mod overlay;
mod preview;
mod settings;
mod tray;

pub use fonts::install as install_fonts;
pub use glow::bars::BarsGlows;
pub use glow_window::{GlowSpec, GlowWindow};
pub use hover::{HoverWatcher, Target as HoverTarget};
pub use preview::{PreviewSpec, ZonePreview};
pub use settings::{SettingsAction, SettingsView, show as show_settings};
pub use tray::{Tray, TrayCommand};
