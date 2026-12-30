# Third-Party Licenses & Attributions

PyRust IDE is built on open-source Rust libraries and supports user-imported third-party icon packs, themes, and fonts.

---

## Core Rust Dependencies

- **egui / eframe** (`0.29`) — MIT OR Apache-2.0
- **egui_dock** (`0.14`) — MIT
- **tree-sitter** (`0.24`) / **tree-sitter-python** (`0.23`) — MIT
- **ropey** (`1.6`) — MIT
- **resvg** (`0.45`, `usvg`, `tiny-skia`) — Apache-2.0 OR MIT (used only in `ide-ui` for lazy SVG icon rasterization)
- **zip** (`9.10`, pure-Rust `deflate`) — MIT (used in `ide-core` for safe `.zip` icon pack extraction)
- **gix** (`gitoxide`) — Apache-2.0 OR MIT
- **ignore / grep-*** (`ripgrep` crates) — Unlicense OR MIT
- **portable-pty / vt100** — MIT
- **rkyv / memmap2 / crc32fast / rayon / serde / serde_json / crossbeam-channel / rfd** — MIT / Apache-2.0

---

## Optional Downloadable Font Pack

### Vazirmatn Font
- **Author:** Saber Rastikerdar
- **License:** SIL Open Font License 1.1 (OFL-1.1)
- **Source:** https://github.com/rastikerdar/vazirmatn
- **Usage:** Downloaded on demand into the user's local `packs/fonts/Vazirmatn-Regular.ttf` folder via OS `curl` when the user clicks *Download Persian Pack* in Settings.

---

## User-Imported Third-Party Icon Packs (Not Bundled)

PyRust IDE does **not** bundle proprietary or third-party icon packs in its repository or binary. Users may optionally import packs into their local config directory (`packs/icons/<pack_name>/`).

### Attribution Template — `vscode-icons`
When importing `vscode-icons` (e.g., `vscode-icons-master.zip`), PyRust IDE preserves its `LICENSE` / `README.md` alongside a generated `pack.json` containing the following attribution:

- **Pack:** `vscode-icons`
- **Copyright:** The vscode-icons Contributors
- **Source Code License:** MIT License
- **Icons License:** Creative Commons Attribution-ShareAlike 4.0 International (CC BY-SA 4.0) — https://creativecommons.org/licenses/by-sa/4.0/
- **Source:** https://github.com/vscode-icons/vscode-icons
- **Trademarks / Branded Icons:** Branded product/language logos included inside third-party icon packs remain subject to their respective owners' copyrights and trademarks.
