# SideGlow

[![CI](https://github.com/MangriMen/side-glow/actions/workflows/ci.yml/badge.svg)](https://github.com/MangriMen/side-glow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/MangriMen/side-glow)](https://github.com/MangriMen/side-glow/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Ambient light for multi-monitor setups on Windows. SideGlow captures the edges of your
main screen and lets the neighbouring monitors glow in the matching colors, like an
Ambilight TV.

![Three monitors: the main one shows a film frame, the monitors on both sides glow in its colors](docs/screenshots/hero.jpg)

<sub>In the screenshots of the monitors, the main monitor shows a frame of *Sintel* (© Blender Foundation,
[www.sintel.org](https://www.sintel.org), [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/));
the two side monitors only show the glow.</sub>

## How it looks

**Letterboxed video.** With **Black bars** on Auto, the glow is taken from the picture itself,
so the black bars don't dim it.

![The same setup with a letterboxed film frame: the side monitors glow in the colors of the picture, not in the black of the bars](docs/screenshots/letterbox.jpg)

**Glow on the bars.** This optional setting fills the black bars with the colors of the
picture's edges, as if the picture went on.

![The black bars above and below the picture are filled with the glow](docs/screenshots/bars-glow.jpg)

<sub>This glow is never in screenshots, because it would be taken for part of the picture. The
image above was made with a special build.</sub>

**Settings.** Pick the captured monitors on the map, and tune the backing, brightness, glow
spread and black bars.

<img src="docs/screenshots/settings.png" alt="The SideGlow settings window" width="320">

## Features

### Monitors

- Any monitor layout: monitors on the left, right, above or below, different resolutions,
  vertical offsets, portrait orientation and mixed DPI scaling.
- Automatic layout: every monitor that touches a captured monitor gets a glow. Click
  monitors in the settings map to choose which ones are captured.
- Several colors per edge (segments), with stretched or physically aligned mapping.

### Glow

- Physically based glow: brightness falls off like light from a real LED strip, so bright
  zones reach further than dim ones.
- Backing: **Transparent** (click-through, on top of your windows) or **Black** (the monitor
  is only used as a light and fades into black).
- Black is transparent: Transparent glows fade out where the captured color is black, so dark
  scenes and bars don't dim what is on the neighbouring monitor.
- Fade on hover (off by default): the glow of a monitor fades out completely while the cursor
  is on that monitor, with either backing.
- Global backing, fade on hover, segment, sampling depth and opacity settings, with per-output
  overrides.
- Frame-rate independent smoothing, linear-light color averaging, dithered gradients.

### Video with black bars

- Black bars: the sampled areas can stay inside the picture of a letterboxed or pillarboxed
  video, with the bars found automatically or set by hand (see
  [Black bars on Auto](#black-bars-on-auto)).
- Glow on the bars: an optional setting that fills the bars with the glow (see
  [How it looks](#how-it-looks)).

### Other

- English and Russian interface, chosen by the **Language** setting (Auto follows the display
  language of Windows).
- Low overhead: only the edge zones are read back from the GPU, and nothing is redrawn
  while the screen doesn't change.

## Requirements

Windows 10 version 2004 or newer (Windows Graphics Capture). On builds before Windows 11
24H2, SideGlow limits the capture rate in software instead of leaving it to the OS.

## Download

Grab `SideGlow.exe` from the [latest release](https://github.com/MangriMen/side-glow/releases/latest)
and run it. It is a single portable executable: no installer, nothing to unpack.

<details>
<summary>Verify the download</summary>

Compare the file against the published checksum:

```powershell
(Get-FileHash .\SideGlow.exe -Algorithm SHA256).Hash
Get-Content .\SideGlow.exe.sha256
```

</details>

## Usage

SideGlow lives in the system tray. Left-click the icon (or pick **Settings**) to open the
settings window. The tray menu can also pause the glow, open the config folder or the log,
or quit. Hover any setting for a
short explanation.

### Config file and log

Settings are saved automatically to `%LOCALAPPDATA%\SideGlow\config.toml`. You can also edit
it by hand while SideGlow is not running.

Release builds write a log to `%LOCALAPPDATA%\SideGlow\sideglow.log`; set `SIDEGLOW_LOG=debug`
for more detail.

`SideGlow.exe --config <path>` (or the `SIDEGLOW_CONFIG` variable) uses another config file,
with the log next to it. Such an instance can run alongside a regular one.

### Screenshots and recordings

By default the glow windows are excluded from screen capture (**Hide glow from
screenshots**), so they don't show up in screenshots or recordings and don't feed back into
the capture. The frames of **Show sampled areas** have a setting of their own for that.

### Black bars on Auto

With **Black bars** on Auto, SideGlow checks a few lines of the captured monitor four times a
second:

- It finds bars that are the same on both sides of the picture. Uneven ones (subtitles,
  player controls) are not taken for bars.
- Dark backgrounds around a window count as bars as well.
- A change takes about a second to apply.
- It checks only while the screen changes, so a still image or a paused video is not
  re-checked until something moves.
- It does not find a picture smaller than about 40% of the screen; use Manual for that.

## Building from source

You need Rust 1.95 or newer (stable) with the MSVC target.

```sh
cargo build --release   # target/release/SideGlow.exe
cargo test
```

For the architecture, the benchmark and the release procedure, see
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)

Ambilight is a trademark of TP Vision. SideGlow is not affiliated with or endorsed by Philips.
