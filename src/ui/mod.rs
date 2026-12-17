//! The windows of SideGlow: settings, tray, glow and zone-preview overlays. The app uses
//! only what is re-exported here.

mod bars_glow;
mod fonts;
mod geometry;
mod glow;
mod glow_mesh;
mod glow_window;
mod hover;
mod overlay;
mod settings;
mod tray;
mod zone_preview;

pub use bars_glow::BarsGlows;
pub use fonts::install as install_fonts;
pub use glow_window::{GlowSpec, GlowWindow};
pub use hover::HoverWatcher;
pub use settings::{SettingsAction, SettingsView, show as show_settings};
pub use tray::{Tray, TrayCommand};
pub use zone_preview::{PreviewSpec, ZonePreview};
