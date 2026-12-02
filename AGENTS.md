# AGENTS.md

Guidance for coding agents working in `bropines/seenly-desktop`.

## Overview

`seenly-desktop` is a single-binary, cross-platform desktop screen translator (Windows, macOS, Linux X11/Wayland) built in Rust. It captures the screen (full screen or stitched mini-regions), sends one image to Google Lens via [`bropines/chrome-lens-rs`](https://github.com/bropines/chrome-lens-rs), and renders click-through translated badges directly over the original text without hooking or modifying target processes.

## Architecture

- `src/main.rs` — `eframe 0.37` + [`bropines/pinus-egui-kit`](https://github.com/bropines/pinus-egui-kit) Fluent UI (Mica backdrop, `chrome::frame` custom titlebar, system theme/accent, tray hide-on-close). Note: `eframe 0.37` uses `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame)` instead of `update`.
- `src/config.rs` — `AppConfig` persisted to `seenly_desktop_config.json` next to the binary; dictionary engine (`apply_dictionaries`, case-insensitive replacement, import/export for `.json`, `.txt`/`=`, `->`, TAB, `;`, and MORT `/s` format).
- `src/capture.rs` — Screen capture (`BitBlt` on Windows, `xcap` on macOS/Linux), `build_regions_collage` (stitches enabled mini-regions vertically into one PNG with `20px` padding), and `map_page_to_blocks` (maps Lens normalized coordinates back to full-screen coordinates).
- `src/overlay.rs` (`#[cfg(windows)]`) — Native Win32 `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW` + GDI+ `UpdateLayeredWindow` overlay, `RegisterHotKey` (`F8` / `Alt+T` / `F9`), `Shell_NotifyIconW` tray menu, `SetTimer` (`200ms`) foreground/minimize window-binding watcher, interactive region picker (`pick_wnd_proc`), and vertical overlap collision resolver.
- `src/overlay_unix.rs` (`#[cfg(not(windows))]`) — macOS / Linux X11 & Wayland backend using `global-hotkey` and deferred `egui` viewports (`with_mouse_passthrough(true)`).
- `build.rs` — Embeds `requireAdministrator` UAC manifest on Windows MSVC builds so global hotkeys work over elevated/borderless games.

## Build & Test

```powershell
# Windows (MSVC toolchain required; host default may be gnu)
cargo +stable-x86_64-pc-windows-msvc test
cargo +stable-x86_64-pc-windows-msvc build --release
```

```bash
# macOS / Linux
cargo test
cargo build --release
```

On Linux, `eframe` requires `x11` and `wayland` features (configured under `[target.'cfg(target_os = "linux")'.dependencies]` in `Cargo.toml`), and `xcap` requires `libgbm-dev`, `libpipewire-0.3-dev`, `libspa-0.2-dev`, `libxcb1-dev`, `libwayland-dev`.

## Invariants & Conventions

- **Never** inject DLLs, read/write game process memory, or modify game files. Screen capture + external overlay only.
- Keep `[patch.crates-io]` in `Cargo.toml` pinned to the same `pinus-egui-kit` revision as the `pinus-egui-kit` dependency.
- Keep unit tests in `src/config.rs` and `src/capture.rs` passing (`cargo test`), and verify `.github/workflows/build.yml` stays green across `windows-latest`, `macos-latest`, and `ubuntu-latest`.
