# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-18

### Added

- Russian interface: the settings window, hover texts, tray menu, the layers over the monitors
  and error messages. The new **Language** setting is Auto by default (the display language of
  Windows), or English / Русский. The log stays in English. The `language` field of the config
  file is `"auto"`, `"en"` or `"ru"`; an older build ignores it and drops it when it saves.
- "Glow on the bars" setting (off by default, needs Black bars to be Auto or Manual): the black
  bars of a captured monitor are filled with the colors of the edges of the picture, as if the
  picture went on. It has its own opacity, and a bar fades out while the cursor is on it
  (can be turned off).
- "Show sampled areas" now also shows the glow on the black bars: the four edges of the picture
  that are sampled for it (amber), the bars it lies on (hatched), the area kept free for
  subtitles, and a legend of the colors. The layer also appears over a monitor that is captured
  only for the glow on its bars. The marks in the bars are drawn only while the frames are hidden
  from screenshots, because Auto would otherwise see them in the bars.
- "Keep an area free (subtitles)" for the glow on the bars (off by default): a rectangle, the same
  on every monitor and set in percent of the monitor, where the glow is not drawn, so the
  subtitles of a player stay readable. Draw it on the scheme of the bars, drag it or its sides to
  move or resize it, or use the sliders.
- "Forget" button for the outputs of monitors that are no longer connected, also with the automatic layout.
- "Hide glow from screenshots" setting (on by default); turn it off to capture the glow.
- "Black is transparent" setting (on by default): Overlay glows fade out where the captured color
  is black, so black bars and dark scenes no longer dim the windows on the neighbouring monitor.
  Dedicated glows still fade into black.
- "Fade on hover" setting (off by default, with a per-output override) and "Fade time": the
  glow of a monitor fades out completely while the cursor is on that monitor and comes back
  when it leaves, with either backing. A Black backing takes no clicks while this is on. The
  cursor is polled about 30 times a second, and only while some output has the option on.
- "Black bars" setting (Off, Auto or Manual): the capture zones stay inside the picture of a
  letterboxed or pillarboxed video, so the neighbouring monitors glow with its colors instead of
  black. Auto looks at a few lines of the screen four times a second and needs the same bar on
  both sides, so subtitles and player controls are not taken for bars. Off by default. With
  aligned mapping, the zones keep facing the neighbouring monitor, and what faces a bar gets
  the color at the edge of the picture. The capture zone preview is now one transparent layer
  per source monitor: it shows the zones with their depth in pixels, the bars in use (found
  ones too) with their sizes, a dashed outline of the picture and a summary in the middle.
  The bar settings have their own "Black bars" section with a scheme of each captured monitor
  (bar sizes in pixels and percent, picture size and aspect ratio, the "Smallest bar" limit, what
  Auto found) and a "Use as manual" button that keeps the bars found by Auto.
- `letterbox`, `pillarbox` and `bars-cycle` modes in the `test_pattern` example. Its window is
  no longer always on top, has no rounded corners, shows what it is doing in the middle and
  closes with Q.
- `bars-demo` mode in the `test_pattern` example: a rainbow along each side of the picture, so
  the segments of the glow that face a bar are easy to tell. With "Black bars" Off they are
  black (transparent in Overlay with "Black is transparent"), with Auto they take the colors at
  the edge of the picture. It cycles through letterbox, full screen and pillarbox; keys 1, 2, 3
  stay on a stage and C goes on cycling.
- The `test_pattern` example loads the system fonts, so the text in the middle of its window is
  visible (it was drawn without any glyphs before).
- The help of "Black bars" says that only the segments of a glow facing a bar are affected.
- "Hide capture zones from screenshots" setting (on by default), separate from the one for the glow.
- Only one SideGlow runs at a time; starting it again opens the settings of the running one.
  If that fails (for example, the running one was started as administrator), a message box
  says so.
- "Start with Windows" in the settings.
- Tray items "Open config folder" and "Open log", and a tooltip that shows the pause.
- Panics are written to the log with a backtrace and shown in a message box. The log of the
  previous run is kept as `sideglow.old.log`, and log lines carry the time since start.
- "Reset to defaults" asks for a confirmation.

### Changed

- The glow's backing is now a global "Backing" setting (Transparent or Black), and an output can
  override it ("Use global" by default). These are the old Overlay and Dedicated modes under new
  names. Existing outputs follow the global setting unless they were Dedicated. An output that
  appears later (a newly connected monitor) starts Transparent. A Black backing takes the clicks
  without taking the focus from the window below.
- The config file is version 3. A build older than this one reads it but does not save changes,
  and it ignores the global backing, so every glow there is transparent.
- The config and the log moved from `%APPDATA%` to `%LOCALAPPDATA%\SideGlow`, because the
  config holds device paths of one machine. An existing config is copied on first start.

### Fixed

- The glow windows cover the whole monitor: the top row of pixels is no longer left to
  what is behind the window (a gray line over the black backing), and the glow is no
  longer drawn one pixel too low.
- The `test_pattern` window stays on top of the taskbar. The taskbar showed in the capture
  below the bottom bar, so Auto found no bars there (the sides differed) unless the zone
  preview was on. The Black bars help now mentions a taskbar at the edge of the screen.
- The glow and zone windows were opaque (black or white rectangles instead of a transparent
  layer); they are now really transparent and have no shadow.
- The settings window flashed white when the glow was resumed after a pause.
- A config file that can't be read, or that comes from a newer version, is no longer
  overwritten. An invalid config is reported in the settings window, with the path of its
  backup. A failed save is reported and retried.
- The startup error dialog had a stray indent.
- Where Windows doesn't limit the capture rate itself, the software limiter no longer drops
  frames by chance, and the last frame before a still picture is no longer lost, so the glow
  can't stay on stale colors.
- Changing the FPS restarts the capture once, after the last change; a capture that fails to
  start is retried with growing pauses and logged once.
- Duplicated outputs no longer flicker; a new manual output takes a free edge.
- Starting or stopping a capture no longer blocks the interface, even when the graphics
  driver hangs (for example during a GPU reset).
- A capture that ends by itself (for example after a driver reset) is started again,
  with growing pauses after repeated failures; one that hangs on the way out is left to stop in
  the background.
- The config file is flushed to disk before it replaces the old one, so a power loss right
  after a save can't leave it empty.

## [0.1.1] - 2026-10-02

### Added

- A message box with the error and the log path when the app fails to start (for example
  when no graphics adapter can be initialized); release builds have no console, so the
  failure used to be invisible.

### Changed

- The settings window uses the system fonts (Segoe UI, Consolas) instead of fonts bundled
  into the executable, which makes it about 1.4 MB smaller.
- Moved to Rust edition 2024; the minimum supported Rust version is now 1.95.

## [0.1.0] - 2026-10-02

First release.

### Added

- Ambient glow on neighbouring monitors from the edges of captured monitors, using
  Windows Graphics Capture.
- Support for any monitor layout: monitors on any side, different resolutions, vertical
  offsets, portrait orientation and mixed DPI scaling, with automatic adjacency detection.
- Settings window with a monitor map, a zones preview and hover help for every setting;
  tray icon with pause and quit.
- Overlay (transparent, click-through) and Dedicated (fades into black) output modes.
- Global zone count, capture depth and opacity settings with per-output overrides.
- Configurable capture frame rate.
- Physically based, uncapped glow falloff controlled by a spread setting.
- TOML config in `%APPDATA%\SideGlow\config.toml` with versioned migrations, and a log
  file in release builds.
- Repeatable benchmark: a full-screen test pattern example and `scripts/bench.ps1`.

### Fixed

- Glow windows no longer show Windows 11 rounded corners or the accent border, which hid
  a sliver along every edge.
- Glow and zone windows no longer randomly stop repainting when several are open
  (switched to immediate viewports).
- Mach banding next to bright objects: the glow mesh is subdivided and interpolated in
  linear light.

[Unreleased]: https://github.com/MangriMen/side-glow/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/MangriMen/side-glow/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/MangriMen/side-glow/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/MangriMen/side-glow/releases/tag/v0.1.0
