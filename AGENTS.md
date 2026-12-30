# AGENTS.md — PyRust IDE (`pyrust-ide`)

## 1. Project Mission & Non-Goals
`pyrust-ide` is a lightweight, high-performance, low-memory Python IDE written in Rust, modeled after PyCharm's core developer workflow.

- **RAM Budget Targets:**
  - Idle / small project: `< 120 MB`
  - Medium Python workspace (e.g., Django/FastAPI + `.venv`): `250–500 MB`
- **Explicit Non-Goals (DO NOT ADD unless explicitly requested):**
  - No built-in AI chat, LLM agents, or inline AI completion engines.
  - No Electron, WebView, Chromium, or embedded browser UI.
  - No Node.js-based or heavy external LSP servers (e.g., Pyright) for core Python intelligence.
  - No hacky Persian/RTL/BiDi workarounds in `egui` (intentionally deferred until a proper text shaping backend like `cosmic-text` is introduced).

---

## 2. Workspace Architecture & Crate Boundaries

```text
pyrust-ide/
├── Cargo.toml                  # Workspace manifest & pinned shared dependencies
└── crates/
    ├── ide-core/               # Shared BackendCommand / BackendEvent contracts & workspace types
    ├── ide-debug/              # Graphical Python debugger (DAP client over stdio: debugpy + built-in stdlib bdb adapter)
    ├── ide-editor/             # Document (ropey + tree-sitter-python), NotebookDocument (.ipynb), OpenDocument, binary guard
    ├── ide-git/                # Pure-Rust Git read/status/diff/log engine (gix) + safe Windows-hidden git CLI actions + GitWorker
    ├── ide-runtime/            # Python interpreter discovery, async .venv creation, ScriptRunner, NotebookKernel
    ├── ide-search/             # Pure-Rust project-wide search & replace engine (ignore + grep-*) + SearchWorker
    ├── ide-terminal/           # Embedded interactive PTY terminal (portable-pty + vt100)
    ├── ide-index/              # Disk-backed symbol index (rkyv + memmap2)
    ├── ide-python/             # Native Python analyzer (tree-sitter + incremental workspace/cold queries)
    └── ide-ui/                 # Binary crate (`pyrust.exe`): eframe + egui + egui_dock UI shell

Strict Dependency Rules
UI Isolation: ide-core, ide-debug, ide-editor, ide-git, ide-runtime, ide-search, ide-terminal, ide-index, and ide-python MUST NEVER depend on egui, eframe, egui_dock, or rfd. Keep all UI logic inside crates/ide-ui.

Single UI Entry Point: ide-ui coordinates user actions, forwards work over crossbeam-channel, and receives lightweight events + repaint triggers (RepaintFn).

Workspace Members: Before adding code to ide-index or ide-python, uncomment them in the root Cargo.toml [workspace].members and add their path entries to [workspace.dependencies].

3. Non-Negotiable Performance & Memory Invariants
A. Reactive UI (Zero Idle CPU)
egui runs in event-driven mode (eframe). NEVER call ctx.request_repaint() or ctx.request_repaint_after(...) unconditionally inside eframe::App::update().

Narrow Exception — Focused-Only Caret Blinking: An editor (`show_code_editor` / `show_inline_code_editor`) may schedule a single `ctx.request_repaint_after(...)` timer (for only the remaining time until the next `~530 ms` toggle) ONLY while BOTH that editor has keyboard focus AND the OS window is focused (`ctx.input(|i| i.focused)`). When unfocused, zero repaints are scheduled (0% idle CPU).

Background workers must hold a RepaintFn (Arc<dyn Fn() + Send + Sync>) or cloned egui::Context and trigger a repaint only when pushing a new event/update.

Never block the UI thread on disk scans, process execution, parsing, or channel .recv(). Always use non-blocking .try_recv() in update().

B. Viewport Virtualization & Editor Rules
NEVER replace the custom code editor (crates/ide-ui/src/editor_view.rs) with egui::TextEdit.

Keep line rendering virtualized via egui::ScrollArea::show_rows(...).

Syntax highlighting (tree-sitter-python in crates/ide-editor/src/syntax.rs) must:

Perform incremental reparsing via tree.edit(&InputEdit) reading directly from ropey::Rope chunks (zero full-file String copies).

Query highlight captures only for the visible viewport byte range (capped against minified single-line files).

Keep undo/redo word-coalescing and auto-indent intact in crates/ide-editor/src/document.rs.

C. Zero-Copy I/O & Binary File Protection
Read/write text documents directly via Rope::from_reader / Rope::write_to.

Never load binary files (.pt, .pth, .zip, .pdf, .docx, etc.) into memory; preserve is_binary_file() (extension check + first 4 KB null-byte sniff) in crates/ide-editor/src/lib.rs.

ProjectTree (crates/ide-ui/src/project_tree.rs) must stay lazy-loaded (HashMap<PathBuf, Arc<[TreeEntry]>>) and ignore .venv, venv, __pycache__, .git, target, .idea, node_modules, and *.pyc by default.

Preserve raw JSON metadata (raw_root / raw_cell) in NotebookDocument so saving .ipynb never strips Jupyter metadata (ExecuteTime, id, kernelspec).

D. Immediate Resource Cleanup
Open documents are stored in HashMap<u64, OpenDocument> keyed by stable doc_id.

Closing an editor tab must immediately drop its OpenDocument (freeing Rope + tree-sitter tree) and shut down/remove its NotebookKernel if it is a .ipynb tab.

PyRustApp::on_exit must stop any active ScriptRunner child process and shut down all running NotebookKernel processes.

E. Hot vs. Cold World Architecture (for ide-index & ide-python)
When implementing ide-index and ide-python, follow this split strictly:

Cold World (stdlib, .pyi stubs, site-packages):

Parse once into compact immutable per-package shards on disk (rkyv + memmap2), shared across projects.

Include a magic header, schema version, and checksum in every shard; rebuild gracefully on mismatch/corruption rather than panicking or invoking UB in unsafe mmap code.

Windows mmap safety: Never overwrite an active memory-mapped file in place. Write to a new versioned/hashed shard filename and delete old shards only after unmapping.

Use u32 IDs + String Interning (NameId, FileId, SymbolId). Store doc_span: Option<(u32, u32)> instead of raw docstring text.

Hot World (Active Workspace Source Files):

Use ruff_python_parser + incremental salsa queries with early cutoff (module_summary separates signature changes from body edits).

Run type inference and diagnostics lazily (only for open files / cursor position) with 150–250 ms debounce after edits.

4. Pinned Dependencies & Compatibility Rules
Keep egui ecosystem strictly aligned: eframe = "0.29", egui = "0.29", egui_dock = "0.14". Do not upgrade any one of these independently or bump major versions without explicit user approval.

Keep tree-sitter aligned: tree-sitter = "0.24", tree-sitter-python = "0.23", streaming-iterator = "0.1".

Always declare shared dependencies in the root Cargo.toml under [workspace.dependencies] and reference them with .workspace = true in member crates.

Do not introduce heavy dependencies (e.g., tokio full runtime) unless genuinely required; prefer std threads + crossbeam-channel + rayon (only for one-shot cold indexing).

5. Platform & Windows Conventions
Primary development runs on Windows (x86_64-pc-windows-msvc) while keeping Linux/macOS support intact.

Subprocess spawning: Always use hidden_command (sets CREATE_NO_WINDOW = 0x0800_0000 on Windows) so background Python/env probes never flash console windows.

Python execution env: Always pass PYTHONUNBUFFERED=1, PYTHONUTF8=1, and PYTHONIOENCODING=utf-8 to child Python processes.

Windows Store stubs: Skip \windowsapps\python shims during interpreter discovery.

Paths: Always handle paths containing spaces and non-ASCII characters via PathBuf / OsStr arguments (never shell-concatenate raw path strings).

Notebook kernel: Keep ide-runtime/src/kernel.rs pure standard-library Python (no ipykernel or jupyter dependency required) using the __PYRUST_CELL_RESULT__: JSON-line protocol.

6. Rust Coding Conventions
Avoid E0499 borrow conflicts cleanly by scoping &mut borrows of self.documents inside a block and returning extracted data/errors before calling &mut self helpers.

Explicitly suffix float literals where egui triggers fallback warnings (e.g., Stroke::new(1.0_f32, ...)).

Keep the build zero-warning (no unused imports, dead code, or deprecation spam).

Make minimal, focused changes per task; do not refactor unrelated modules unless asked.

7. Verification Commands
Before reporting any task complete, run and ensure all pass cleanly:

Bash
cargo check --workspace
cargo test --workspace
For manual smoke-testing of the GUI (uses [profile.dev.package."*"] opt-level = 2 for smooth dev FPS):

Bash
cargo run -p ide-ui
When touching ide-ui, verify that:

Idle CPU stays near 0% (no accidental repaint loops).

Opening/closing tabs frees documents and stops notebook kernels.

No compiler warnings were introduced.


---

### دو نکته کوتاه قبل از شروع کار با Codex
1. اگر هنوز مخزن گیت نساخته‌اید، الان بهترین زمان است که داخل پوشه `pyrust-ide` یک `git init` بزنید (با یک `.gitignore` شامل `/target`) و کل وضعیت فعلی + `AGENTS.md` را کامیت کنید تا همیشه بتوانید تغییرات Codex را دقیق بررسی یا در صورت نیاز برگردانید.
2. وقتی به Codex تسک می‌دهید، آخر پرامپت یادآوری کنید که فقط روی همان فاز مشخص کار کند و در پایان `cargo check --workspace` و `cargo test --workspace` را اجرا کند.

دوست دارید همین الان پرامپت آماده و مهندسی‌شده برای فاز بعدی (**پیاده‌سازی `ide-index` و `ide-python` برای ایندکس کردن کلاس‌ها/توابع و Autocomplete + Go to Definition**) را بنویسم تا مستقیم به Codex بدهید؟