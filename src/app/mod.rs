mod reconcile;

use crate::capture::{CaptureService, WgcBackend};
use crate::colors::SourceId;
use crate::colors::bus::ColorBus;
use crate::config::store::{ConfigStore, LoadedConfig};
use crate::config::{Config, MonitorId, OutputKey};
use crate::display::layout;
use crate::display::{self, MonitorInfo};
use crate::i18n::{self, Language};
use crate::platform::instance::Primary;
use crate::platform::{self, autostart};
use crate::ui::{
    BarsGlows, GlowSpec, GlowWindow, HoverTarget, HoverWatcher, PreviewSpec, SettingsAction,
    SettingsView, Tray, TrayCommand, ZonePreview, show_settings,
};
use eframe::egui::{self, ViewportCommand, ViewportId};
use reconcile::{Desired, LastInputs};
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
    /// What `desired` was worked out from.
    reconciled: LastInputs,
    desired: Desired,
    /// `ColorBus::bars_version` the previews were made for; `None` makes them again.
    previews_bars: Option<u64>,
    bus: Arc<ColorBus>,
    capture: CaptureService,
    /// In the order of the active outputs.
    glows: Vec<GlowWindow>,
    /// Where the cursor is, for the glows that fade under it.
    hover: HoverWatcher,
    /// What `hover` watches; kept to be filled again in every pass.
    watched: Vec<HoverTarget>,
    bars_glows: BarsGlows,
    /// One per source monitor with a preview layer.
    previews: Vec<ZonePreview>,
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
        let LoadedConfig { store, config } = ConfigStore::load();
        i18n::set(config.language);
        let tray = Tray::new(icon, wake_root(ctx))?;
        // Starting SideGlow again opens the settings, like a click on the tray icon.
        let show_settings = tray.command_sender();
        let wake = wake_root(ctx);
        instance.listen(move || {
            let _ = show_settings.send(TrayCommand::ShowSettings);
            wake();
        });
        // The glow and zone-preview windows are immediate viewports (see `GlowWindow::show`),
        // which egui redraws only in root's own pass, so new colors wake root, even when the
        // settings window isn't shown. Root only, not the window of the zone as well: for a
        // window that doesn't exist (yet, or any more) egui makes an empty viewport, and
        // eframe then creates it with the wrong builder and recreates it, which drops the
        // surfaces of every window (the settings window flashed white).
        let bus = Arc::new(ColorBus::new(wake_root(ctx)));
        let monitors = platform::monitors::enumerate();
        log::info!("monitors: {}", describe(&monitors));
        let monitor_watcher = display::MonitorWatcher::start(
            monitors.clone(),
            platform::monitors::enumerate,
            wake_root(ctx),
        );

        Ok(Self {
            config,
            store,
            monitors,
            monitor_watcher,
            layout_inputs: None,
            reconciled: LastInputs::default(),
            desired: Desired::default(),
            previews_bars: None,
            capture: CaptureService::new(WgcBackend::new(bus.clone()), wake_root(ctx)),
            bus,
            glows: Vec::new(),
            hover: HoverWatcher::new(wake_root(ctx)),
            watched: Vec::new(),
            bars_glows: BarsGlows::default(),
            previews: Vec::new(),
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

    /// Works out the outputs, the capture plans and the specs of the windows again, when
    /// anything they depend on changed since the last time (see `LastInputs`). Most passes
    /// are for new colors and change none of it.
    fn reconcile(&mut self, ctx: &egui::Context) {
        if self
            .reconciled
            .changed(&self.config, &self.monitors, self.paused)
        {
            self.desired = Desired::new(&self.config, &self.monitors, self.paused);
            self.reconcile_glows(ctx);
            self.previews_bars = None;
        }
        // Read before the bars are: a change in between is seen in the next pass.
        let bars_version = self.bus.bars_version();
        if self.previews_bars != Some(bars_version) {
            self.previews_bars = Some(bars_version);
            self.reconcile_previews(ctx);
        }
    }

    fn reconcile_glows(&mut self, ctx: &egui::Context) {
        let desired = &self.desired;

        // A window left out is not shown in the next pass, and egui closes it.
        let mut glows: HashMap<OutputKey, GlowWindow> =
            self.glows.drain(..).map(|w| (w.key(), w)).collect();
        self.glows = desired
            .active()
            .iter()
            .map(|output| {
                let spec = GlowSpec::new(output, &self.config);
                match glows.remove(&spec.key) {
                    Some(mut window) => {
                        if window.set_spec(spec) {
                            window.request_repaint(ctx);
                        }
                        window
                    }
                    None => GlowWindow::new(spec),
                }
            })
            .collect();
        self.bars_glows
            .set_sources(&self.config, &desired.bars_sources);
    }

    /// One preview layer per source monitor, whatever the number of its outputs.
    /// A monitor captured only for the glow on its bars has one too. What exists depends on
    /// the settings only, not on what the capture found: a window can be created only in
    /// a pass of root. What a layer shows does depend on the bars the capture reports.
    fn reconcile_previews(&mut self, ctx: &egui::Context) {
        let desired = &self.desired;
        let mut previews: HashMap<SourceId, ZonePreview> =
            self.previews.drain(..).map(|p| (p.source(), p)).collect();
        if self.config.show_zone_preview {
            for group in layout::preview_groups(desired.active(), &desired.bars_sources) {
                let id = SourceId::of(group.source);
                let insets = self.bus.source_insets(
                    id,
                    &self.config.capture.black_bars,
                    group.source.rect.size_u32(),
                );
                let spec = PreviewSpec::new(&group, insets, &self.config);
                let preview = match previews.remove(&id) {
                    Some(mut preview) => {
                        if preview.set_spec(spec) {
                            preview.request_repaint(ctx);
                        }
                        preview
                    }
                    None => ZonePreview::new(spec),
                };
                self.previews.push(preview);
            }
        }
    }

    /// Brings the capture sessions and the windows in line with the outputs, and shows the
    /// windows: eframe closes an immediate window that a pass of root does not show.
    /// Returns when this needs to run again for a pending capture restart or a bars glow
    /// that waits out its grace.
    fn sync_outputs(&mut self, ctx: &egui::Context) -> Option<Duration> {
        self.reconcile(ctx);
        let desired = &self.desired;

        let mut wake = self.capture.sync(&desired.plans);
        // Every pass: a late frame can put back what a stopped capture published.
        self.bus.retain(|key| desired.keeps(key));
        self.bus.retain_bars(|source| desired.keeps_bars(source));

        let draft = self.bars_glows.plan(&self.bus);
        let bars_wake = self.bars_glows.set_readers(draft, &self.bus);
        wake = [wake, bars_wake].into_iter().flatten().min();
        // Before the windows are shown, so a new one starts in the right state.
        self.watched.clear();
        self.watched
            .extend(self.glows.iter().filter_map(GlowWindow::hover_target));
        self.watched.extend(self.bars_glows.hover_targets());
        self.hover.set_targets(&self.watched);

        let reader = self.hover.reader();
        self.bars_glows.show(ctx, &self.bus, &reader);
        for window in &self.glows {
            window.show(ctx, &self.bus, &reader);
        }
        for preview in &self.previews {
            preview.show(ctx);
        }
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
                show_settings(
                    ui,
                    &mut SettingsView {
                        config: &mut self.config,
                        monitors: &self.monitors,
                        outputs: &self.desired.outputs,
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

/// Asks for a pass of the root viewport, which drives everything else (see `SideGlowApp`);
/// for the threads that have news for the UI.
fn wake_root(ctx: &egui::Context) -> impl Fn() + Send + Sync + 'static {
    let ctx = ctx.clone();
    move || ctx.request_repaint_of(ViewportId::ROOT)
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
