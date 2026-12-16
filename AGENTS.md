# AGENTS.md

Guidance for coding agents working in this repository.

## What this is

`pond-focus-gpui` is a Rust + GPUI rewrite of **Pond Focus**, a Pomodoro timer for
the Pond desktop. The original Qt/QML implementation lives in `../pond-focus` and is
the behavioral and visual reference. Product identity is `pond-focus` (binary, app id,
desktop entry, config directory) even though the package and repo are named
`pond-focus-gpui`.

## Stack

- Rust 2024 edition, current stable toolchain.
- GPUI **0.3.0**, pinned exactly (`=0.3.0`) in `Cargo.toml`, with `gpui_platform`
  features `font-kit`, `wayland`, `x11`. Do not bump GPUI without checking release
  notes, rebuilding, and verifying the window on niri.
- Linux/Wayland first (niri). A transparent, blurred, frameless window is the target.
- `serde` / `serde_json` for state, a Qt-compatible INI writer for settings.

## Layout

```
src/main.rs        platform app, window options, instance check, wiring
src/app.rs         PondFocus root entity: state, render composition, ticker, shortcuts
src/timer.rs       pure pomodoro state machine (no GPUI, injected clock)
src/storage.rs     settings.ini / state.json / stats.json, atomic writes
src/theme.rs       theme.json + Pond QML palette parser, live reload, fallback
src/alerts.rs      notification text, chime playback
src/instance.rs    Unix-socket single instance
src/assets.rs      embedded AssetSource (icons)
assets/            SVG icons, chime.wav, pond-focus.svg
packaging/         pond-focus.desktop, LICENSE-pond-shell
Makefile           build/run/test/install targets
```

Update this section if the structure changes.

## Commands

```sh
cargo run                 # debug build (first build is slow: GPUI + Vulkan/Wayland)
cargo build --release     # binary at target/release/pond-focus
cargo test                # timer, storage and theme unit tests
cargo clippy --all-targets
cargo fmt
make install              # PREFIX=~/.local by default; installs binary, desktop file, icon
```

No network access in tests. Tests must pass offline.

## Architecture rules

- `timer.rs` must stay UI-free. Never call GPUI from it. Take "now" as a parameter so
  transitions are deterministic in tests.
- `storage.rs` owns all file I/O. Callers pass plain structs; never scatter paths or
  `fs::write` calls through the UI.
- `theme.rs` owns all system file reads. It must degrade to the baked Wisteria palette
  when files are missing or unparsable.
- One root entity (`PondFocus`). Render sections are methods returning
  `impl IntoElement`; don't create an entity per widget.
- Embed runtime assets with `include_bytes!` through `assets.rs`; don't read them from
  the working directory.
- Keep `Cargo.lock` committed. Never edit it by hand.

## Behavioral contract (match the Qt app)

- Phases: focus, short break, long break. Defaults 25 / 5 / 15 minutes, long break
  every 4 focus sessions. Ranges 1–180, 1–60, 1–120, 1–12.
- Wall-clock countdown. Tick every 200 ms while running or in the grace window.
- On completion: increment the cycle and today's count only after focus; next phase is
  long break when cycle >= interval, otherwise short break; completing a long break
  resets the cycle to 0. Phase completion plays the alert, then either waits for a
  manual start or starts after a 5 s grace window when auto-advance is on.
- Pausing during grace cancels the countdown and waits for a manual start.
- Skip: focus → short break (does not count), short break → focus, long break → focus
  and reset the cycle. Skip always stops the timer and restores the full duration.
- Reset keeps the current phase and restores its full duration.
- Time display rounds up: `ceil(remaining_ms / 1000)`, formatted `MM:SS`.
- Today's footer: `Today · N pomodoro` / `Today · N pomodoros` (singular for 1).
- Auto-advance, sound and raise-on-complete default to on.

## Persistence compatibility (do not break)

- Config dir: `$XDG_CONFIG_HOME/pond-focus` or `~/.config/pond-focus`.
- `settings.ini` must remain Qt `QSettings`-compatible:

```ini
[durations]
focus=25
shortBreak=5
longBreak=15
interval=4

[behavior]
autoAdvance=true
sound=true
raiseOnComplete=true
```

- `state.json`: `phase` (focus/shortBreak/longBreak), `cycle`, `remainingMs`,
  `savedAt` (ISO-8601 UTC). Read old files without migration; never discard user data.
- `stats.json`: `{ "YYYY-MM-DD": count }` using the local date.
- Writes are atomic (temp file + rename). Reset counters is destructive and only runs
  after the two-step confirm in settings.

## Theme rules (read-only)

- Read `~/.config/pond-interface/theme.json` (`{"theme": "wisteria"}`).
- Read palettes only from `/usr/share/pond-interface/shell/themes/`; resolve the
  `Unthemed → Daylight → <Theme>` inheritance. Never write to those paths.
- Support `"#RRGGBB"`, `Qt.alpha`, `Qt.rgba`, property references and gradient stops.
  Unknown constructs fall back. Tokens used: `text`, `accent`, `panelSurface`,
  `panelBorder`, `panelGradient[0]`, `drawerRowHover`, `todayFill`, `controlFill`,
  `outline`.
- Derived values: tint = panel base RGB at 0.55 alpha (0.45 inactive); border alpha
  0.45 when inactive; pressed = text at 0.16; hover border = today fill at 0.45.
- Reload when theme.json or any file in the resolved chain changes (mtime poll is
  fine). Never require a restart.

## UI parity

- Window 360×520, minimum 320×480, radius 12, 1 px border, content opacity 1.0 active
  / 0.82 inactive, 180 ms recede transition.
- Fonts: embedded Geist (UI and labels/values) and Source Serif 4 (clock, 84 px).
  Both are bundled via `src/assets.rs` and their OFL notices live in
  `packaging/LICENSE-fonts`.
- Header 44 px; settings/close buttons 26 px; controls 40/56/40 with icons 18/24/18;
  progress track 260×4; session dots 6 px.
- Settings: margins 20, row height 42, labels 13 px, steppers 24 px buttons + 40×24
  value field, toggles 36×20, reset button height 26.
- Keyboard: Escape (cancel edit → close settings → quit), Space toggle, R reset,
  S skip. While a duration field is editing, it owns Escape, Enter, Up/Down, digits
  and Backspace.
- Match hover, pressed, disabled and edit states. GPUI has no implicit transitions;
  use `with_animation`/keyed animations or accept an instant style only for minor
  hover color changes.

## GPUI / Linux notes

- Window: `WindowBackgroundAppearance::Blurred` (falls back to transparent if the
  compositor lacks background effects), `WindowDecorations::Client`,
  `TitlebarOptions { appears_transparent: true }`, `app_id: "pond-focus"`.
- Call `window.set_client_corner_radii(Corners::all(px(12.)))` so compositor blur and
  shadows follow the card shape.
- Header drag: `window.start_window_move()`. Resize grip:
  `window.start_window_resize(ResizeEdge::BottomRight)`.
- Inactive look: `window.is_window_active()` + `cx.observe_window_activation(...)`.
- Ticker: `cx.spawn` + `cx.background_executor().timer(...)`; 200 ms active, slower
  polling for theme changes.
- Icons: `svg().path("icons/name.svg").text_color(color)`; keep the SVGs monochrome.
- Notifications: prefer `notify-send` with the unpacked app icon path for both
  `-n` (app icon) and `-i` (image path), plus a `desktop-entry` hint; fall back to
  the themed name `pond-focus`, then to `cx.show_system_notification`. Chime via
  `pw-play`, else `paplay`.
- Single instance: Qt-compatible local socket (`<tmp>/pond-focus-<uid>`), text protocol
  `show\n`. Verify against the Qt app before changing the path. Raise with
  `window.activate_window()`; Wayland may ignore focus requests by policy.
- Fonts are bundled: Geist and Source Serif 4 are embedded in the binary via
  `assets.rs` and installed as package data under `/usr/share/pond-focus/fonts/`.
  Keep their OFL notices in `packaging/LICENSE-fonts`.

## Licensing

The in-app icon geometry is adapted from the Pond shell assets
(pond-shell, BSD-3-Clause, Copyright (c) 2026 Butterfly Interaction Inc.). Keep
`packaging/LICENSE-pond-shell` and the attribution in `README.md`. New code is
Apache-2.0-compatible with GPUI; don't copy GPL assets.

## Do not

- Modify `../pond-focus`; it is reference only.
- Write to `/usr/share/pond-interface` or `~/.config/pond-interface`.
- Rename the app identity, config directory, socket name, or persisted file schemas.
- Add a system tray, multiple windows, or background daemons; the app is one window.
- Commit `target/`, build artifacts, or anything containing user timer data.
