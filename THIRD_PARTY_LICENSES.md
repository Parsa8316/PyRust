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

---

## Feature Inspirations & Acknowledgements

### Copy for AI (Copy4AI)
- **Project:** Copy for AI (formerly SnapSource)
- **Author / Copyright:** Copyright (C) 2024–2026 Leon Kohli
- **Source:** https://github.com/LeonKohli/copy4ai
- **License:** GNU General Public License v3.0 (GPL-3.0) — versions up to 2.0.0 were released under the MIT License.
- **Usage in PyRust IDE:** PyRust IDE includes an original, clean-room native Rust implementation (`crates/ide-core/src/copy4ai.rs`) inspired by the workflow and formatting concepts of Copy4AI (project tree header + fenced Markdown file blocks + ignore filtering + offline token estimation). No GPL-3.0 source code from Copy4AI is copied into or linked with PyRust IDE.

---

## Optional External Language Server Integration (Not Bundled)

### Pyrefly
- **Project:** Pyrefly (Python type checker and language server written in Rust)
- **Author / Copyright:** Copyright (c) Meta Platforms, Inc. and affiliates
- **Website:** https://pyrefly.org/
- **Repository:** https://github.com/facebook/pyrefly
- **License:** MIT License
- **Usage in PyRust IDE:** PyRust IDE optionally detects and launches a user-installed `pyrefly lsp` subprocess over stdio JSON-RPC (`crates/ide-python/src/pyrefly_lsp.rs`) for diagnostics, completions, hover, and Go to Definition. No Pyrefly binaries are bundled in the repository; when Pyrefly is absent or disabled, PyRust IDE falls back seamlessly to its built-in `ide-python` engine.

```text
MIT License

Copyright (c) Meta Platforms, Inc. and affiliates.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
