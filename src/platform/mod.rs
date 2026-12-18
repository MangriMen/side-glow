//! Win32 adapters: the monitors, "start with Windows", the single instance and the error
//! dialog. Pure rules they rely on live with the code that uses them.

pub mod autostart;
pub mod error_dialog;
pub mod instance;
pub mod monitors;
mod wide;
