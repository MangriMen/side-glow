# Contributing

## Building from source

You need Rust 1.95 or newer (stable) with the MSVC target.

```sh
cargo build --release   # target/release/SideGlow.exe
cargo test
```

## Architecture

| Module     | Responsibility                                                                 |
|------------|--------------------------------------------------------------------------------|
| `config`   | Serializable settings and their TOML storage                                   |
| `display`  | Monitor enumeration and the pure layout geometry (adjacency, segments)         |
| `capture`  | One capture session per source monitor, reading back and averaging the zones   |
| `colors`   | Color bus between capture threads and windows, smoothing, color math           |
| `ui`       | Glow and zone preview windows, the settings window and the tray icon           |
| `app`      | The root egui app: reconciles the config with the running sessions and windows |
| `platform` | Windows specifics: autostart, single instance, error dialog, monitors          |
| `i18n`     | English and Russian texts                                                      |

The root egui viewport is the settings window; it is usually hidden, but its `logic` pass
drives everything else. Glow and zone windows are immediate viewports rendered from that
pass; the color bus wakes it whenever capture publishes new colors, so nothing repaints
while the screen is static. (Deferred viewports are avoided on purpose: egui drops
repaint requests for unfocused ones, see egui
[#8466](https://github.com/emilk/egui/issues/8466) and
[#4945](https://github.com/emilk/egui/issues/4945).)

## Benchmark

`examples/test_pattern.rs` opens a full-screen pattern on the primary monitor: static, slow or
fast (video-like), and `letterbox`, `pillarbox`, `bars-cycle` and `bars-demo` for the black bars.
`scripts/bench.ps1` measures the CPU and GPU load of several SideGlow builds against it.
Leave the PC idle while it runs. A dialog asks for a confirmation before the first run
(`-NoConfirm` skips it).

Build the example, then run the benchmark:

```sh
cargo build --release --examples
```

```powershell
./scripts/bench.ps1 -Builds ([ordered]@{ old = 'path\to\old.exe'; new = 'target/release/SideGlow.exe' }) -Rounds 2
```

## Releasing

1. Update `version` in `Cargo.toml` (and `Cargo.lock`), and move the `[Unreleased]` entries
   of [CHANGELOG.md](CHANGELOG.md) under a new version heading.
2. Commit as `chore: release vX.Y.Z`, then tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. The release workflow builds `SideGlow.exe`, and publishes it with its SHA-256 checksum
   and the changelog entry as a GitHub release.
