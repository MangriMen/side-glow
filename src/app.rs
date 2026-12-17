use crate::autostart;
use crate::capture::{CaptureService, add_bars_zones, plan_sources};
use crate::config::store::ConfigStore;
use crate::config::{Config, MonitorId, OutputKey};
use crate::display::layout::{self, ResolvedOutput, source_insets};
use crate::display::{self, MonitorInfo};
use crate::glow::bus::ColorBus;
use crate::glow::{SourceId, ZoneKey, glow_viewport_id};
use crate::i18n::{self, Language};
use crate::instance::Primary;
use crate::ui::bars_glow::BarsGlows;
use crate::ui::glow_window::{GlowSpec, GlowWindow};
use crate::ui::hover::HoverWatcher;
use crate::ui::overlay::{OverlayKind, set_hide_from_capture};
use crate::ui::settings::{self, SettingsAction, SettingsView};
use crate::ui::tray::{Tray, TrayCommand};
use crate::ui::zone_preview::{PreviewSpec, ZonePreview};
use eframe::egui::{self, ViewportCommand, ViewportId};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// eframe shows the root window after its first frame, so it is hidden again for a few.
const STARTUP_HIDE_FRAMES: u64 = 3;

/// What the auto layout was last computed from.
type LayoutInputs = (Vec<MonitorInfo>, Vec<MonitorId>);

/// The root viewport is the (usually hidden) settings window. Its `logic` pass drives
/// everything else: monitors, capture sessions and the glow windows. The glow windows are
/// immediate viewports (see `GlowWindow::show`), so new colors repaint them through this
/// pass.
pub struct SideGlowApp {
    config: Config,
    store: ConfigStore,
    monitors: Vec<MonitorInfo>,
    monitor_watcher: display::MonitorWatcher,
    layout_inputs: Option<LayoutInputs>,
    outputs: Vec<ResolvedOutput>,
    bus: Arc<ColorBus>,
    capture: CaptureService,
    glows: HashMap<OutputKey, GlowWindow>,
    /// Where the cursor is, for the glows that fade under it.
    hover: HoverWatcher,
    bars_glows: BarsGlows,
    previews: HashMap<SourceId, ZonePreview>,
    tray: Tray,
    /// The language the tray and the window title are worded in; `None` before the first pass.
    shown_language: Option<Language>,
    show_settings: bool,
    /// The settings were asked for again and should come to the front.
    raise_settings: bool,
    shown_settings: Option<bool>,
    paused: bool,
    autostart: bool,
    quitting: bool,
}

impl SideGlowApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        icon: tray_icon::Icon,
        instance: Primary,
    ) -> anyhow::Result<Self> {
        let ctx = &cc.egui_ctx;
        // Only a regular run owns the registration: a benchmark or a debug build would
        // otherwise point it at itself.
        if !cfg!(debug_assertions) && !instance.is_standalone() {
            autostart::refresh_path();
        }
        // Before the tray, so its menu is in the chosen language from the start.
        let (store, config) = ConfigStore::load();
        i18n::set(config.language);
        let tray = Tray::new(icon, ctx)?;
        // Starting SideGlow again opens the settings, like a click on the tray icon.
        let show_settings = tray.command_sender();
        let wake = ctx.clone();
        instance.listen(move || {
            let _ = show_settings.send(TrayCommand::ShowSettings);
            wake.request_repaint_of(ViewportId::ROOT);
        });
        let bus = Arc::new(ColorBus::new(ctx.clone()));
        let monitors = display::enumerate_monitors();
        log::info!("monitors: {}", describe(&monitors));
        let monitor_wake = ctx.clone();
        let monitor_watcher = display::MonitorWatcher::start(monitors.clone(), move || {
            monitor_wake.request_repaint_of(ViewportId::ROOT);
        });

        Ok(Self {
            config,
            store,
            monitors,
            monitor_watcher,
            layout_inputs: None,
            outputs: Vec::new(),
            capture: CaptureService::new(bus.clone()),
            bus,
            glows: HashMap::new(),
            hover: HoverWatcher::new({
                let ctx = ctx.clone();
                move || ctx.request_repaint_of(ViewportId::ROOT)
            }),
            bars_glows: BarsGlows::default(),
            previews: HashMap::new(),
            tray,
            shown_language: None,
            show_settings: false,
            raise_settings: false,
            shown_settings: None,
            paused: false,
            autostart: autostart::is_enabled(),
            quitting: false,
        })
    }

    fn handle_tray(&mut self, ctx: &egui::Context) {
        let commands: Vec<_> = self.tray.poll().collect();
        for command in commands {
            match command {
                TrayCommand::ShowSettings => {
                    // Task Manager can change it while the settings are closed.
                    self.autostart = autostart::is_enabled();
                    self.show_settings = true;
                    self.raise_settings = true;
                }
                TrayCommand::TogglePause => self.set_paused(!self.paused),
                TrayCommand::Quit => self.quit(ctx),
            }
        }
    }

    fn handle_action(&mut self, ctx: &egui::Context, action: SettingsAction) {
        match action {
            SettingsAction::TogglePause => self.set_paused(!self.paused),
            SettingsAction::Quit => self.quit(ctx),
            SettingsAction::ResetDefaults => {
                self.config = Config::default();
                self.layout_inputs = None;
            }
            SettingsAction::DetectLayout => self.apply_layout(true),
            SettingsAction::SetAutostart(enabled) => {
                if let Err(err) = autostart::set_enabled(enabled) {
                    log::warn!("cannot change the autostart: {err:#}");
                }
                self.autostart = autostart::is_enabled();
            }
        }
    }

    /// Applies a change of the interface language to what is not redrawn every frame.
    fn update_language(&mut self, ctx: &egui::Context) {
        let language = self.config.language;
        if self.shown_language == Some(language) {
            return;
        }
        self.shown_language = Some(language);
        i18n::set(language);
        self.tray.refresh_texts();
        ctx.send_viewport_cmd(ViewportCommand::Title(
            i18n::tr(i18n::Key::WindowTitle).to_owned(),
        ));
        ctx.request_repaint();
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.tray.set_paused(paused);
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        self.shutdown();
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn shutdown(&mut self) {
        self.store.flush(&self.config);
        self.capture.stop_all();
    }

    fn update_settings_visibility(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            // Closing the settings window only hides it; the app lives in the tray.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.show_settings = false;
        }

        if self.raise_settings {
            log::info!("raising the settings window");
        }
        if std::mem::take(&mut self.raise_settings) && self.show_settings {
            // Asked again while already open: it may be minimized or behind other windows.
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }

        let starting = ctx.cumulative_frame_nr() < STARTUP_HIDE_FRAMES;
        if self.shown_settings != Some(self.show_settings) || starting {
            ctx.send_viewport_cmd(ViewportCommand::Visible(self.show_settings));
            if self.show_settings && self.shown_settings != Some(true) {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            self.shown_settings = Some(self.show_settings);
            if starting {
                ctx.request_repaint();
            }
        }
    }

    fn refresh_monitors(&mut self) {
        if let Some(monitors) = self.monitor_watcher.take_change() {
            log::info!("monitor configuration changed: {}", describe(&monitors));
            self.monitors = monitors;
        }
    }

    /// Rebuilds the outputs from the monitor layout when it (or the chosen sources) changed.
    fn apply_layout(&mut self, force: bool) {
        if !self.config.auto_layout && !force {
            return;
        }
        let inputs = (self.monitors.clone(), self.config.sources.clone());
        if !force && self.layout_inputs.as_ref() == Some(&inputs) {
            return;
        }
        let sources = layout::source_monitors(&self.config, &self.monitors);
        self.config.outputs = layout::auto_outputs(&self.monitors, &sources, &self.config.outputs);
        self.layout_inputs = Some(inputs);
    }

    /// Resolves the outputs and brings capture sessions and windows in line with them.
    /// Returns when this needs to run again for a pending capture restart.
    fn sync_outputs(&mut self, ctx: &egui::Context) -> Option<Duration> {
        self.outputs = layout::resolve(&self.config, &self.monitors);
        let active: &[ResolvedOutput] = if self.paused { &[] } else { &self.outputs };

        let capture = &self.config.capture;
        let mut plans = plan_sources(active, capture.target_fps, capture.sample_stride);
        // Monitors captured for what is drawn on them, not only for the outputs.
        let bars_sources = if self.paused {
            Vec::new()
        } else {
            layout::bars_sources(&self.config, &self.monitors, active)
        };
        add_bars_zones(&mut plans, &bars_sources, capture);
        let mut wake = self.capture.sync(&plans);
        let bars_ids: Vec<SourceId> = bars_sources.iter().map(SourceId::of).collect();
        let active_sources: Vec<SourceId> =
            active.iter().map(|o| SourceId::of(&o.source)).collect();
        self.bus.retain(|key| match key {
            ZoneKey::Output(key) => active.iter().any(|o| o.key == key),
            ZoneKey::Bars(source, _) => bars_ids.contains(&source),
        });
        self.bus
            .retain_bars(|source| active_sources.contains(&source) || bars_ids.contains(&source));

        // Overlays apply the setting in their own pass, so they need waking when it changes.
        if set_hide_from_capture(OverlayKind::Glow, self.config.hide_from_capture) {
            for &key in self.glows.keys() {
                ctx.request_repaint_of(glow_viewport_id(key));
            }
        }
        if set_hide_from_capture(
            OverlayKind::ZonePreview,
            self.config.hide_preview_from_capture,
        ) {
            for preview in self.previews.values() {
                preview.request_repaint(ctx);
            }
        }

        // Windows that are not shown in this pass are closed by egui.
        let mut glows = HashMap::with_capacity(active.len());
        let specs: Vec<GlowSpec> = active
            .iter()
            .map(|o| GlowSpec::new(o, &self.config.look, self.config.capture.target_fps))
            .collect();
        let bars_plan = self.bars_glows.plan(&self.bus, &self.config, &bars_sources);
        wake = [wake, bars_plan.wake].into_iter().flatten().min();
        // Before the windows are shown, so a new one starts in the right state.
        let mut watched: Vec<_> = specs
            .iter()
            .filter(|s| s.fade_on_hover)
            .map(|s| (s.key.0, s.rect))
            .collect();
        watched.extend(bars_plan.hover_targets(&self.bus));
        self.hover.set_targets(&watched);
        let reader = self.hover.reader();
        self.bars_glows.show(ctx, &self.bus, bars_plan, &reader);
        for spec in specs {
            let key = spec.key;
            let window = match self.glows.remove(&key) {
                Some(mut window) => {
                    if window.set_spec(spec) {
                        ctx.request_repaint_of(glow_viewport_id(key));
                    }
                    window
                }
                None => GlowWindow::new(spec),
            };
            window.show(ctx, &self.bus, &reader);
            glows.insert(key, window);
        }
        self.glows = glows;

        // One preview layer per source monitor, whatever the number of its outputs.
        // A monitor captured only for the glow on its bars has one too. What exists depends on
        // the settings only, not on what the capture found: a window can be created only in
        // a pass of this kind.
        let mut previews = HashMap::new();
        if self.config.show_zone_preview {
            for group in layout::preview_groups(active, &bars_sources) {
                let id = SourceId::of(group.source);
                let size = (
                    group.source.rect.width().max(0) as u32,
                    group.source.rect.height().max(0) as u32,
                );
                let reported = self.bus.bars(id).map(|b| (b.insets, b.frame));
                let insets = source_insets(&self.config.capture.black_bars, size, reported);
                let spec = PreviewSpec::new(&group, insets, &self.config);
                let preview = match self.previews.remove(&id) {
                    Some(mut preview) => {
                        if preview.set_spec(spec) {
                            preview.request_repaint(ctx);
                        }
                        preview
                    }
                    None => ZonePreview::new(spec),
                };
                preview.show(ctx);
                previews.insert(id, preview);
            }
        }
        self.previews = previews;

        wake
    }
}

impl eframe::App for SideGlowApp {
    /// Fully transparent: the overlay windows (glow, zone frames) are drawn over the desktop,
    /// and the settings panel covers its own window completely. The default is a 70% dark
    /// tint that would show on every overlay.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_tray(ctx);
        if self.quitting {
            return;
        }
        self.update_language(ctx);
        self.update_settings_visibility(ctx);
        self.refresh_monitors();
        self.apply_layout(false);

        let capture_wake = self.sync_outputs(ctx);
        let save_wake = self.store.tick(&self.config);
        // Everything else (colors, tray, monitors) wakes the UI itself.
        if let Some(wake) = [capture_wake, save_wake].into_iter().flatten().min() {
            ctx.request_repaint_after(wake);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.show_settings || self.quitting {
            return;
        }
        let before = self.config.clone();
        let status = self.capture.status();
        let action = egui::CentralPanel::default()
            .show(ui, |ui| {
                settings::show(
                    ui,
                    SettingsView {
                        config: &mut self.config,
                        monitors: &self.monitors,
                        outputs: &self.outputs,
                        status: &status,
                        bus: &self.bus,
                        paused: self.paused,
                        autostart: self.autostart,
                        notice: self.store.notice(),
                    },
                )
            })
            .inner;

        if let Some(action) = action {
            self.handle_action(ui.ctx(), action);
        }
        if self.config != before {
            // Apply the change in the next logic pass right away.
            ui.ctx().request_repaint();
        }
    }

    fn on_exit(&mut self) {
        // `quit` already shut down; a second time would wait for stuck capture threads again.
        if !self.quitting {
            self.shutdown();
        }
    }
}

fn describe(monitors: &[MonitorInfo]) -> String {
    monitors
        .iter()
        .map(|m| {
            format!(
                "{} {}x{} at ({}, {}) x{:.2}{}",
                m.id.display_name(),
                m.rect.width(),
                m.rect.height(),
                m.rect.left,
                m.rect.top,
                m.scale,
                if m.is_primary { " primary" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}
