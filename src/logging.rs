//! Minimal logger: stderr in debug builds, `%LOCALAPPDATA%\SideGlow\sideglow.log` in release
//! builds (which have no console). Also reports panics, which would otherwise vanish.

use log::{Level, LevelFilter, Log, Metadata, Record};
use parking_lot::Mutex;
use std::io::Write;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

pub const LOG_FILE: &str = "sideglow.log";
const OLD_LOG_FILE: &str = "sideglow.old.log";
/// A panic hook must not wait for a log lock held by the panicking thread forever.
const LOCK_TIMEOUT: Duration = Duration::from_millis(200);

static START: OnceLock<Instant> = OnceLock::new();

struct Logger {
    file: Option<Mutex<std::fs::File>>,
    level: LevelFilter,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.level
            // Our own messages, plus warnings from dependencies.
            && (metadata.target().starts_with(env!("CARGO_CRATE_NAME"))
                || metadata.level() <= Level::Warn)
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Time since start: enough to order and space events without a date library.
        let uptime = START.get().map_or(Duration::ZERO, Instant::elapsed);
        let line = format!(
            "[{:>9.3} {:<5} {}] {}\n",
            uptime.as_secs_f64(),
            record.level(),
            record.target(),
            record.args()
        );
        match &self.file {
            Some(file) => {
                if let Some(mut file) = file.try_lock_for(LOCK_TIMEOUT) {
                    let _ = file.write_all(line.as_bytes());
                }
            }
            None => eprint!("{line}"),
        }
    }

    fn flush(&self) {
        if let Some(file) = &self.file
            && let Some(mut file) = file.try_lock_for(LOCK_TIMEOUT)
        {
            let _ = file.flush();
        }
    }
}

pub fn init() {
    START.get_or_init(Instant::now);
    let level = match std::env::var("SIDEGLOW_LOG").as_deref() {
        Ok("trace") => LevelFilter::Trace,
        Ok("debug") => LevelFilter::Debug,
        Ok("warn") => LevelFilter::Warn,
        Ok("error") => LevelFilter::Error,
        _ => LevelFilter::Info,
    };
    let file = if cfg!(debug_assertions) {
        None
    } else {
        crate::config::store::app_dir().and_then(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            // Keep the log of the previous run: it is the one that explains a crash.
            let path = dir.join(LOG_FILE);
            if std::fs::rename(&path, dir.join(OLD_LOG_FILE)).is_ok() || !path.exists() {
                std::fs::File::create(path).ok()
            } else {
                // The old log couldn't be moved; add to it rather than erase it.
                std::fs::OpenOptions::new().append(true).open(path).ok()
            }
        })
    };
    let logger = Logger {
        file: file.map(Mutex::new),
        level,
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(level);
    }
    install_panic_hook();
}

/// "Log: <path>" for an error dialog; empty when the folder is unknown.
pub fn log_hint() -> String {
    crate::config::store::app_dir()
        .map(|dir| {
            crate::i18n::tr_args(
                crate::i18n::Key::LogHint,
                &[("path", &dir.join(LOG_FILE).display())],
            )
        })
        .unwrap_or_default()
}

/// Release builds abort on panic and have no console, so without this a crash leaves
/// nothing behind. The hook logs the panic with a backtrace and tells the user.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let backtrace = std::backtrace::Backtrace::force_capture();
        // Addresses in the backtrace are only meaningful with the module's load address.
        // SAFETY: a null name asks for the handle of the running exe.
        let base = unsafe { GetModuleHandleW(None) }.map_or(0, |module| module.0 as usize);
        log::error!("panic in thread '{name}' (exe base {base:#x}): {info}\n{backtrace}");
        log::logger().flush();

        if !cfg!(debug_assertions) {
            let message = crate::i18n::tr_args(
                crate::i18n::Key::ErrorCrash,
                &[("error", info), ("log_hint", &log_hint())],
            );
            // On its own thread: a panic on the UI thread may be inside a window procedure,
            // and a message box there would re-enter it.
            let _ = std::thread::Builder::new()
                .name("sideglow-crash-dialog".into())
                .spawn(move || crate::platform::error_dialog::show(&message))
                .map(std::thread::JoinHandle::join);
        }
    }));
}
