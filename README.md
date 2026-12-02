# Seenly Desktop

Cross-platform desktop screen translator in the spirit of [Seenly](https://github.com/bropines/seenly) — a single standalone binary for **Windows**, **macOS**, and **Linux (X11 / Wayland)**.

Captures the screen on a global hotkey, sends it to Google Lens via [`chrome-lens-rs`](https://github.com/bropines/chrome-lens-rs), and renders translations **directly in place** over buttons, menus, comics, and dialogue boxes without touching game files or process memory.

## Features

- **One-key in-place translation:** `F8` (or `Alt + T`) translates the screen in place; pressing it again hides the overlay. `F9` refreshes the current screen immediately.
- **Click-through overlay:** mouse clicks pass right through the translated badges so you can interact with translated UI elements directly.
- **Anti-overlap layout & font scaling:** resolves vertical collisions between adjacent badges and lets you adjust background opacity and font size scale (`0.50`–`1.60`).
- **Mini-regions (10+ zones in 1 request):** interactively select specific screen regions (dialogue box, speaker name, skill descriptions) — they are stitched into a single compact collage and scanned in one Lens request.
- **Window binding (Windows):** automatically hides badges when the target game/app is minimized or unfocused (`Alt + Tab`) and restores them when you switch back.
- **Dictionaries (glossaries):** create, edit, export, and import term replacements (`.txt`, `.json`, or MORT `/s` format).
- **Fluent UI:** built with `egui 0.37` and [`pinus-egui-kit`](https://github.com/bropines/pinus-egui-kit) (system theme & accent, Mica backdrop, custom title bar, system tray).
- **Admin elevation (Windows):** embeds a `requireAdministrator` UAC manifest so global hotkeys work over elevated/borderless games.

## Building

```bash
# Windows (MSVC)
cargo +stable-x86_64-pc-windows-msvc build --release

# macOS / Linux
cargo build --release
```

On Linux, install the X11/Wayland/PipeWire development libraries first (see [`.github/workflows/build.yml`](.github/workflows/build.yml)).

## Testing

```bash
cargo test
```

## License

MIT
