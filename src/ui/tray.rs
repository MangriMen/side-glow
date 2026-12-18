//! The tray icon and its menu; menu events are queued as `TrayCommand`s for the UI pass.

use crate::i18n::{Key, tr};
use anyhow::{Context as _, Result};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const SETTINGS_ID: &str = "settings";
const PAUSE_ID: &str = "pause";
const QUIT_ID: &str = "quit";
const OPEN_CONFIG_ID: &str = "open-config";
const OPEN_LOG_ID: &str = "open-log";
/// The name of the app, not translated.
const TOOLTIP: &str = "SideGlow";

/// Opens a folder or file in Explorer (the default app for a file).
fn open_in_explorer(path: &std::path::Path) {
    if let Err(err) = std::process::Command::new("explorer").arg(path).spawn() {
        log::warn!("cannot open {}: {err}", path.display());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    ShowSettings,
    TogglePause,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    settings_item: MenuItem,
    pause_item: CheckMenuItem,
    quit_item: MenuItem,
    config_item: MenuItem,
    log_item: MenuItem,
    paused: Cell<bool>,
    commands: Receiver<TrayCommand>,
    sender: Sender<TrayCommand>,
}

impl Tray {
    /// Tray events are forwarded to a channel and `wake` the (possibly hidden, idle) UI,
    /// which is the only place they are processed.
    pub fn new(icon: tray_icon::Icon, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let settings_item = MenuItem::with_id(SETTINGS_ID, tr(Key::TraySettings), true, None);
        let pause_item = CheckMenuItem::with_id(PAUSE_ID, tr(Key::TrayPause), true, false, None);
        let quit_item = MenuItem::with_id(QUIT_ID, tr(Key::TrayQuit), true, None);
        let config_item = MenuItem::with_id(OPEN_CONFIG_ID, tr(Key::TrayOpenConfig), true, None);
        let log_item = MenuItem::with_id(OPEN_LOG_ID, tr(Key::TrayOpenLog), true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &settings_item,
            &pause_item,
            &PredefinedMenuItem::separator(),
            &config_item,
            &log_item,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ])
        .context("building tray menu")?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(TOOLTIP)
            .with_icon(icon)
            .with_menu_on_left_click(false)
            .build()
            .context("creating tray icon")?;

        let (sender, commands) = mpsc::channel();
        let menu_sender = sender.clone();
        let icon_sender = sender.clone();
        let icon_wake = Arc::new(wake);
        let menu_wake = Arc::clone(&icon_wake);
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let command = match event.id.as_ref() {
                SETTINGS_ID => TrayCommand::ShowSettings,
                PAUSE_ID => TrayCommand::TogglePause,
                QUIT_ID => TrayCommand::Quit,
                OPEN_CONFIG_ID | OPEN_LOG_ID => {
                    if let Some(dir) = crate::config::store::app_dir() {
                        open_in_explorer(&if event.id.as_ref() == OPEN_LOG_ID {
                            dir.join(crate::logging::LOG_FILE)
                        } else {
                            dir
                        });
                    }
                    return;
                }
                _ => return,
            };
            let _ = menu_sender.send(command);
            menu_wake();
        }));

        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = icon_sender.send(TrayCommand::ShowSettings);
                icon_wake();
            }
        }));

        Ok(Self {
            icon,
            settings_item,
            pause_item,
            quit_item,
            config_item,
            log_item,
            paused: Cell::new(false),
            commands,
            sender,
        })
    }

    /// For other sources of commands. The caller wakes the root viewport itself.
    pub fn command_sender(&self) -> Sender<TrayCommand> {
        self.sender.clone()
    }

    pub fn poll(&self) -> impl Iterator<Item = TrayCommand> + '_ {
        self.commands.try_iter()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        self.pause_item.set_checked(paused);
        let tooltip = if paused {
            tr(Key::TrayTooltipPaused)
        } else {
            TOOLTIP
        };
        let _ = self.icon.set_tooltip(Some(tooltip));
    }

    /// Words the menu and the tooltip in the current language.
    pub fn refresh_texts(&self) {
        self.settings_item.set_text(tr(Key::TraySettings));
        self.pause_item.set_text(tr(Key::TrayPause));
        self.quit_item.set_text(tr(Key::TrayQuit));
        self.config_item.set_text(tr(Key::TrayOpenConfig));
        self.log_item.set_text(tr(Key::TrayOpenLog));
        self.set_paused(self.paused.get());
    }
}
