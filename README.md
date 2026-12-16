# Pond Focus (GPUI)

A pomodoro timer for the Pond desktop, rewritten in Rust with
[GPUI](https://github.com/zed-industries/gpui). A flat translucent card over a
blurred desktop that recedes when the window is inactive, styled from Pond's own
theme files. Geist and Source Serif 4 are embedded in the binary, so no separate
font installation is needed.

This is the GPUI port of the Qt/QML app in `../pond-focus`; behavior, persisted
files and the desktop identity are intentionally the same.

## Build and run

```sh
cargo build --release --locked
cargo run
```

The binary is `target/release/pond-focus`.

## Install

```sh
make install            # ~/.local by default
make install PREFIX=/usr
```

Installs the binary, desktop entry, icons, licenses, and the bundled TTFs.
The app id and config directory are `pond-focus`, so it shares settings, timer
state and daily counts with the Qt app.

## Arch/Pond package

```sh
make dist           # dist/pond-focus-0.1.0.tar.gz
make package-arch   # builds packaging/pond-focus-0.1.0-1-x86_64.pkg.tar.zst
sudo pacman -U packaging/pond-focus-0.1.0-1-x86_64.pkg.tar.zst
```

The package installs into `/usr`. Remove any user-level `make install` first
(`make uninstall`) so `~/.local/bin/pond-focus` does not shadow the packaged
binary.

## Status

Working: frameless Pond-style blurred window, focus / short break / long break
phases with auto or manual advance, configurable durations, settings, daily
counts, desktop notification and chime on completion, single instance,
pause/resume across restarts, live Pond theme reload and a launcher entry.

## Notes

- No system files are touched by the app itself. It only reads
  `~/.config/pond-interface/theme.json` and the Pond theme QML files under
  `/usr/share/pond-interface/shell/themes/`.
- Runtime state lives in `~/.config/pond-focus/` (Qt-compatible `settings.ini`,
  `state.json`, `stats.json`); the chime and app icon are unpacked to
  `~/.cache/pond-focus/`.
- Geist and Source Serif 4 are embedded at build time and installed as package
  data under `/usr/share/pond-focus/fonts/`. Their OFL notices are in
  `packaging/LICENSE-fonts`.
- Icon geometry in `assets/icons/` is adapted from the Pond shell assets
  (pond-shell, BSD-3-Clause, Copyright (c) 2026 Butterfly Interaction Inc.).
  The license text is in `packaging/LICENSE-pond-shell`.

## License

Apache-2.0. See `LICENSE` for the full text.
