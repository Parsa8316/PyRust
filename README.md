# PyRust IDE

PyRust IDE is a lightweight, native Python IDE written in Rust (`eframe` / `egui`), focused on fast startup, low RAM usage, near-zero idle CPU, and PyCharm-style developer ergonomics.

## Key Features

- **Virtualized Code Editor:** Custom `ropey` + `tree-sitter-python` editor with incremental parsing, pixel-accurate `Galley` layout, code folding, auto-indent, undo/redo coalescing, and Git gutter diffs.
- **Python Intelligence & Cold World Indexing:** Pure-Rust 3-layer diagnostics (`E001`, `E101`-`E104`, `F821`, `E201`-`E203`, `W101`, `W201`-`W206`, `# noqa`), autocomplete, Go to Definition, disk-backed `rkyv` + `memmap2` stdlib/package shards, and optional auto-detected **[Pyrefly](https://pyrefly.org/)** LSP integration (`pyrefly lsp`) with seamless built-in fallback.
- **Project Explorer & Quick Open (`Ctrl+P`):** Lazy-loaded project tree with vector/SVG icon pack support, New File/Folder, Rename, Delete, Cut/Copy/Paste, drag-and-drop move, and fuzzy file/symbol/outline navigation.
- **Pure-Rust Search & Replace (`Ctrl+Shift+F` / `Ctrl+Shift+R`):** Powered by `ripgrep`'s `ignore` and `grep-*` library crates (no external `rg` binary required).
- **Integrated Git (`gix` + CLI):** Pure-Rust status, diff, log, gutter bars, stage/unstage, commit, stash, branch workflows, and optional `gh` publish modal.
- **Python Environments, Packages & Notebooks:** PEP 405 `.venv`, Conda, Poetry, and `uv` detection, deadlock-free streaming package manager (`pip` / `uv`), New Project Wizard (Pure Python, Django, FastAPI, Flask, Data Science), and pure-stdlib `.ipynb` notebook kernel.
- **Graphical Debugger & Embedded Terminal:** Stdio DAP client supporting both `debugpy` and a built-in stdlib `bdb` adapter, plus an interactive PTY terminal (`PowerShell`, `CMD`, `bash`/`zsh`).
- **Personalization:** Live theme switching (5 built-in themes + custom JSON import), UI font size and coding font controls, optional Persian UI/font pack download, and persistent workspace session restore.

## CLI Usage

```powershell
# Launch with last workspace (or current directory)
pyrust.exe

# Open a specific project directory
pyrust.exe .
pyrust.exe "C:\path\to\project"

# Open a specific file directly
pyrust.exe "C:\path\to\script.py"
```

## Building from Source

```powershell
# Debug check & test suite
cargo check --workspace --manifest-path pyrust-ide\Cargo.toml
cargo test --workspace --manifest-path pyrust-ide\Cargo.toml

# Run GUI in dev mode
cargo run -p ide-ui --manifest-path pyrust-ide\Cargo.toml

# Build optimized portable Windows release archive (dist\PyRust-IDE-win64.zip)
.\scripts\build-release.ps1
```

## Workspace Crates (`pyrust-ide/crates/`)

- `ide-core` — Shared contracts, settings/session persistence, fuzzy matcher, localization, and pack management
- `ide-debug` — DAP client over stdio (`debugpy` + stdlib `bdb` adapter)
- `ide-editor` — `Document` (`ropey` + `tree-sitter-python`), folding, `NotebookDocument`, and binary file guard
- `ide-git` — Pure-Rust `gix` read/diff engine + hidden CLI actions
- `ide-index` — Disk-backed Hot/Cold symbol shards (`rkyv` + `memmap2`)
- `ide-python` — Native Python analyzer, diagnostics, completion, and navigation
- `ide-runtime` — Interpreter discovery, `.venv` creation, `ScriptRunner`, `PackageManager`, and `NotebookKernel`
- `ide-search` — Pure-Rust project-wide search & replace engine (`ignore` + `grep-*`)
- `ide-terminal` — Embedded interactive PTY terminal (`portable-pty` + `vt100`)
- `ide-ui` — `eframe` / `egui` / `egui_dock` desktop shell (`pyrust.exe`)

## Acknowledgements & Credits

- **[Pyrefly](https://pyrefly.org/)** ([GitHub](https://github.com/facebook/pyrefly)) by Meta Platforms, Inc. and affiliates — optional MIT-licensed Python type checker and LSP backend (`pip install pyrefly`). PyRust IDE auto-detects `pyrefly` and falls back to its built-in `ide-python` engine when not installed.
- **[Copy for AI (Copy4AI)](https://github.com/LeonKohli/copy4ai)** by Leon Kohli — inspiration for PyRust IDE's native Rust **Copy for AI** Project Explorer workflow (original project licensed under GNU GPL v3.0; MIT up to v2.0.0). PyRust IDE implements this feature cleanly from scratch in Rust (`ide-core/src/copy4ai.rs`) using `ignore` (MIT / Unlicense) without copying GPL-3.0 source code.

## Third-Party Licenses

See [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for attributions and licenses covering core Rust dependencies, the optional downloadable `Vazirmatn` font, feature acknowledgements, and user-imported icon packs.
