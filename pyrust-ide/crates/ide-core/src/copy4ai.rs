//! Clean-room native Rust "Copy for AI" bundler.
//!
//! Workflow inspired by Copy4AI (`https://github.com/LeonKohli/copy4ai`) by Leon Kohli
//! (GNU GPL v3.0; MIT up to v2.0.0). No source code from that repository is copied here.

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const DEFAULT_COPY4AI_MAX_FILE_BYTES: u64 = 1_024 * 1_024;
pub const DEFAULT_COPY4AI_MAX_TOTAL_BYTES: u64 = 12 * 1_024 * 1_024;
pub const DEFAULT_COPY4AI_MAX_TREE_DEPTH: usize = 8;
const MAX_WALK_DEPTH: usize = 32;
const BINARY_SNIFF_BYTES: usize = 8192;

pub const DEFAULT_IGNORED_DIRS: &[&str] = &[
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    "node_modules",
    "target",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".tox",
    ".eggs",
    ".idea",
    ".vscode",
];

pub const DEFAULT_IGNORED_EXTENSIONS: &[&str] = &["pyc", "pyo", "pyd"];

const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tiff", "tif", "heic", "avif",
    "mp3", "wav", "ogg", "flac", "m4a", "aac",
    "mp4", "avi", "mkv", "mov", "webm", "wmv",
    "zip", "tar", "gz", "bz2", "xz", "7z", "rar", "zst",
    "exe", "dll", "so", "dylib", "bin", "wasm", "class", "o", "a", "lib", "pdb",
    "pyc", "pyo", "pyd",
    "pt", "pth", "onnx", "safetensors", "ckpt", "pkl", "pickle", "npy", "npz",
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
    "ttf", "otf", "woff", "woff2",
    "db", "sqlite", "sqlite3",
];

#[derive(Debug, Clone)]
pub struct Copy4AiOptions {
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_tree_depth: usize,
    pub respect_gitignore: bool,
    pub ignore_dot_files: bool,
}

impl Default for Copy4AiOptions {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_COPY4AI_MAX_FILE_BYTES,
            max_total_bytes: DEFAULT_COPY4AI_MAX_TOTAL_BYTES,
            max_tree_depth: DEFAULT_COPY4AI_MAX_TREE_DEPTH,
            respect_gitignore: true,
            ignore_dot_files: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy4AiResult {
    pub output: String,
    pub file_count: usize,
    pub char_count: usize,
    pub estimated_tokens: usize,
    pub skipped_binary: usize,
    pub skipped_large: usize,
    pub truncated_by_cap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Copy4AiError {
    NoTargets,
    NoReadableFiles {
        skipped_binary: usize,
        skipped_large: usize,
    },
}

impl Copy4AiError {
    pub fn summary_en(&self) -> String {
        match self {
            Self::NoTargets => "No files or folders selected for Copy for AI.".to_owned(),
            Self::NoReadableFiles {
                skipped_binary,
                skipped_large,
            } => format!(
                "No text-readable files found to copy for AI (skipped {skipped_binary} binary, {skipped_large} oversized)."
            ),
        }
    }

    pub fn summary_fa(&self) -> String {
        match self {
            Self::NoTargets => "هیچ فایل یا پوشه‌ای برای کپی برای هوش مصنوعی انتخاب نشده است.".to_owned(),
            Self::NoReadableFiles {
                skipped_binary,
                skipped_large,
            } => format!(
                "هیچ فایل متنی قابل خواندنی یافت نشد ({skipped_binary} باینری و {skipped_large} حجیم رد شد)."
            ),
        }
    }
}

#[derive(Debug, Clone)]
struct CollectedFile {
    rel_path: String,
    content: String,
    note_only: bool,
}

#[derive(Default)]
struct TreeNode {
    dirs: BTreeMap<String, TreeNode>,
    files: BTreeSet<String>,
}

impl TreeNode {
    fn insert_path(&mut self, rel_path: &str) {
        let mut parts = rel_path.split('/').filter(|p| !p.is_empty()).peekable();
        let mut cur = self;
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                cur = cur.dirs.entry(part.to_owned()).or_default();
            } else {
                cur.files.insert(part.to_owned());
            }
        }
    }
}

/// Fast `~chars / 4` token estimate matching common LLM rough budgeting.
pub fn estimate_tokens(char_count: usize) -> usize {
    if char_count == 0 {
        0
    } else {
        char_count.div_ceil(4)
    }
}

/// Formats an unsigned integer with ASCII comma thousands separators (e.g. `4200` -> `"4,200"`).
pub fn format_thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Collects text files from `targets` relative to `workspace_root`, formats a concise
/// Unicode project tree plus fenced Markdown code blocks, and computes lightweight stats.
pub fn build_copy4ai_payload(
    workspace_root: &Path,
    targets: &[PathBuf],
    options: &Copy4AiOptions,
) -> Result<Copy4AiResult, Copy4AiError> {
    if targets.is_empty() {
        return Err(Copy4AiError::NoTargets);
    }

    let root = normalize_path(workspace_root);
    let mut file_paths: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut skipped_binary = 0_usize;
    let mut skipped_large = 0_usize;

    let root_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "workspace".to_owned());

    let mut visited_targets = Vec::new();
    for raw_target in targets {
        let target = normalize_path(raw_target);
        if !target.exists() {
            continue;
        }
        if visited_targets.iter().any(|existing: &PathBuf| target == *existing) {
            continue;
        }
        visited_targets.push(target);
    }

    for target in visited_targets {
        let Ok(meta) = fs::symlink_metadata(&target) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            let rel = to_relative_posix(&root, &target);
            file_paths.entry(rel).or_insert(target);
        } else if meta.is_dir() {
            let mut matchers = if options.respect_gitignore {
                load_ancestor_gitignores(&root, &target)
            } else {
                Vec::new()
            };
            collect_directory_files(
                &root,
                &target,
                0,
                options,
                &mut matchers,
                &mut file_paths,
            );
        }
    }

    let mut collected = Vec::new();
    let mut total_bytes = 0_usize;
    let mut file_count = 0_usize;
    let mut truncated_by_cap = false;

    for (rel_path, full_path) in file_paths {
        let Ok(meta) = fs::metadata(&full_path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }

        if has_binary_extension(&full_path) {
            skipped_binary += 1;
            continue;
        }

        let file_len = meta.len();
        if file_len > options.max_file_bytes {
            skipped_large += 1;
            let mb = file_len as f64 / (1_024.0 * 1_024.0);
            let limit_mb = options.max_file_bytes as f64 / (1_024.0 * 1_024.0);
            collected.push(CollectedFile {
                rel_path,
                content: format!("[File too large: {mb:.1} MB > {limit_mb:.1} MB]"),
                note_only: true,
            });
            continue;
        }

        let text = match read_utf8_text_file(&full_path) {
            Ok(Some(text)) => text,
            Ok(None) => {
                skipped_binary += 1;
                continue;
            }
            Err(_) => continue,
        };

        let next_total = total_bytes.saturating_add(text.len());
        if next_total as u64 > options.max_total_bytes {
            truncated_by_cap = true;
            break;
        }

        total_bytes = next_total;
        file_count += 1;
        collected.push(CollectedFile {
            rel_path,
            content: text,
            note_only: false,
        });
    }

    if file_count == 0 {
        return Err(Copy4AiError::NoReadableFiles {
            skipped_binary,
            skipped_large,
        });
    }

    let tree_text = render_project_tree(&root_label, &collected, options.max_tree_depth);
    let output = format_markdown_bundle(&tree_text, &collected, truncated_by_cap);
    let char_count = output.chars().count();
    let estimated_tokens = estimate_tokens(char_count);

    Ok(Copy4AiResult {
        output,
        file_count,
        char_count,
        estimated_tokens,
        skipped_binary,
        skipped_large,
        truncated_by_cap,
    })
}

fn collect_directory_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    options: &Copy4AiOptions,
    matchers: &mut Vec<Gitignore>,
    out: &mut BTreeMap<String, PathBuf>,
) {
    if depth > MAX_WALK_DEPTH {
        return;
    }

    let mut pushed_matcher = false;
    if options.respect_gitignore {
        let gi_path = dir.join(".gitignore");
        if gi_path.is_file() {
            // Avoid duplicating a matcher already loaded by `load_ancestor_gitignores`.
            let already_loaded = matchers.iter().any(|m| m.path() == dir);
            if !already_loaded {
                let mut builder = GitignoreBuilder::new(dir);
                if builder.add(&gi_path).is_none() {
                    if let Ok(gi) = builder.build() {
                        matchers.push(gi);
                        pushed_matcher = true;
                    }
                }
            }
        }
    }

    if let Ok(read_dir) = fs::read_dir(dir) {
        let mut entries = Vec::new();
        for item in read_dir.flatten() {
            entries.push(item);
        }
        entries.sort_by(|a, b| {
            a.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .cmp(&b.file_name().to_string_lossy().to_ascii_lowercase())
        });

        for entry in entries {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = ft.is_dir();

            if is_default_excluded(&name, &path, is_dir, options.ignore_dot_files) {
                continue;
            }
            if options.respect_gitignore && is_ignored_by_chain(matchers, &path, is_dir) {
                continue;
            }

            if is_dir {
                collect_directory_files(root, &path, depth + 1, options, matchers, out);
            } else if ft.is_file() {
                let rel = to_relative_posix(root, &path);
                out.entry(rel).or_insert(path);
            }
        }
    }

    if pushed_matcher {
        matchers.pop();
    }
}

fn load_ancestor_gitignores(root: &Path, target_dir: &Path) -> Vec<Gitignore> {
    let mut dirs = Vec::new();
    let mut cur = target_dir.parent();
    while let Some(d) = cur {
        if d.starts_with(root) {
            dirs.push(d.to_path_buf());
        }
        if d == root {
            break;
        }
        cur = d.parent();
    }
    dirs.reverse();

    let mut matchers = Vec::new();
    for d in dirs {
        let gi_path = d.join(".gitignore");
        if gi_path.is_file() {
            let mut builder = GitignoreBuilder::new(&d);
            if builder.add(&gi_path).is_none() {
                if let Ok(gi) = builder.build() {
                    matchers.push(gi);
                }
            }
        }
    }
    matchers
}

fn is_ignored_by_chain(matchers: &[Gitignore], path: &Path, is_dir: bool) -> bool {
    let mut ignored = false;
    for matcher in matchers {
        match matcher.matched_path_or_any_parents(path, is_dir) {
            ignore::Match::Ignore(_) => ignored = true,
            ignore::Match::Whitelist(_) => ignored = false,
            ignore::Match::None => {}
        }
    }
    ignored
}

fn is_default_excluded(name: &str, path: &Path, is_dir: bool, ignore_dot_files: bool) -> bool {
    if name == ".git" {
        return true;
    }
    if ignore_dot_files && name.starts_with('.') {
        return true;
    }
    if is_dir {
        if DEFAULT_IGNORED_DIRS
            .iter()
            .any(|ignored| name.eq_ignore_ascii_case(ignored))
            || name.ends_with(".egg-info")
            || path.join("pyvenv.cfg").is_file()
        {
            return true;
        }
        return false;
    }
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if DEFAULT_IGNORED_EXTENSIONS
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
        {
            return true;
        }
    }
    false
}

fn has_binary_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            BINARY_EXTENSIONS
                .iter()
                .any(|b| ext.eq_ignore_ascii_case(b))
        })
}

fn read_utf8_text_file(path: &Path) -> std::io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut probe = [0_u8; BINARY_SNIFF_BYTES];
    let n = file.read(&mut probe)?;
    if probe[..n].contains(&0) {
        return Ok(None);
    }

    let mut bytes = Vec::with_capacity(n);
    bytes.extend_from_slice(&probe[..n]);
    file.read_to_end(&mut bytes)?;
    if bytes[n..].contains(&0) {
        return Ok(None);
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => Ok(None),
    }
}

fn render_project_tree(root_label: &str, files: &[CollectedFile], max_depth: usize) -> String {
    let mut tree = TreeNode::default();
    for file in files {
        tree.insert_path(&file.rel_path);
    }

    let mut out = String::new();
    out.push_str(root_label);
    out.push('/');
    out.push('\n');
    render_tree_node(&tree, "", 0, max_depth, &mut out);
    out
}

fn render_tree_node(
    node: &TreeNode,
    prefix: &str,
    depth: usize,
    max_depth: usize,
    out: &mut String,
) {
    if depth >= max_depth {
        return;
    }

    // Directories first, then files (case-insensitive alphabetical order).
    let mut dirs: Vec<(&String, &TreeNode)> = node.dirs.iter().collect();
    dirs.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    let mut files: Vec<&String> = node.files.iter().collect();
    files.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));

    let total = dirs.len() + files.len();
    let mut idx = 0_usize;

    for (name, child) in dirs {
        idx += 1;
        let is_last = idx == total;
        let connector = if is_last { "└── " } else { "├── " };
        let child_prefix = if is_last { "    " } else { "│   " };
        out.push_str(prefix);
        out.push_str(connector);
        out.push_str(name);
        out.push('/');
        out.push('\n');
        render_tree_node(
            child,
            &format!("{prefix}{child_prefix}"),
            depth + 1,
            max_depth,
            out,
        );
    }

    for name in files {
        idx += 1;
        let is_last = idx == total;
        let connector = if is_last { "└── " } else { "├── " };
        out.push_str(prefix);
        out.push_str(connector);
        out.push_str(name);
        out.push('\n');
    }
}

fn format_markdown_bundle(
    tree_text: &str,
    files: &[CollectedFile],
    truncated_by_cap: bool,
) -> String {
    let mut out = String::new();
    let tree_fence = markdown_fence_for(tree_text);
    out.push_str("# Project Tree\n\n");
    out.push_str(&tree_fence);
    out.push('\n');
    out.push_str(tree_text);
    if !tree_text.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&tree_fence);
    out.push_str("\n\n# File Contents\n\n");

    for file in files {
        out.push_str("## ");
        out.push_str(&file.rel_path);
        out.push_str("\n\n");
        if file.note_only {
            out.push_str(&file.content);
            out.push_str("\n\n");
            continue;
        }
        let lang = language_tag_for_path(&file.rel_path);
        let fence = markdown_fence_for(&file.content);
        out.push_str(&fence);
        out.push_str(lang);
        out.push('\n');
        out.push_str(&file.content);
        if !file.content.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
        out.push_str("\n\n");
    }

    if truncated_by_cap {
        out.push_str("> Note: Output truncated at the Copy for AI safety size cap.\n");
    }
    out
}

/// Returns a backtick fence strictly longer than any contiguous backtick run inside `content`.
pub fn markdown_fence_for(content: &str) -> String {
    let mut max_run = 0_usize;
    let mut current = 0_usize;
    for ch in content.chars() {
        if ch == '`' {
            current += 1;
            if current > max_run {
                max_run = current;
            }
        } else {
            current = 0;
        }
    }
    "`".repeat(max_run.max(2) + 1)
}

pub fn language_tag_for_path(rel_path: &str) -> &'static str {
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let lower_name = file_name.to_ascii_lowercase();
    match lower_name.as_str() {
        "dockerfile" => return "dockerfile",
        "makefile" => return "makefile",
        _ => {}
    }

    // Dotfiles such as `.env` or `.gitignore` have no extension tag.
    let Some((stem, ext)) = file_name.rsplit_once('.') else {
        return "";
    };
    if stem.is_empty() || ext.is_empty() {
        return "";
    }
    match ext.to_ascii_lowercase().as_str() {
        "py" | "pyi" | "pyw" => "python",
        "ipynb" | "json" | "jsonc" => "json",
        "rs" => "rust",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "jsx" => "jsx",
        "tsx" => "tsx",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" => "scss",
        "sass" => "sass",
        "less" => "less",
        "xml" | "svg" => "xml",
        "md" | "markdown" => "markdown",
        "sh" | "bash" | "zsh" => "bash",
        "ps1" => "powershell",
        "bat" | "cmd" => "bat",
        "sql" => "sql",
        "go" => "go",
        "java" => "java",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "rb" => "ruby",
        "php" => "php",
        "ini" | "cfg" => "ini",
        "txt" | "rst" => "text",
        _ => "",
    }
}

fn to_relative_posix(root: &Path, path: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(root) {
        let s = rel.to_string_lossy().replace('\\', "/");
        if !s.is_empty() {
            return s;
        }
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"))
}

fn normalize_path(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let s = resolved.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempWorkspace {
        root: PathBuf,
    }

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "pyrust_copy4ai_{label}_{}_{nonce}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
            let full = self.root.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&full, bytes).unwrap();
            full
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn tree_markdown_fences_and_token_estimate_format_cleanly() {
        let ws = TempWorkspace::new("format");
        ws.write("src/app.py", b"print('hi')\n");
        ws.write("src/utils/math.rs", b"pub fn add(a: i32, b: i32) -> i32 { a + b }\n");
        ws.write("README.md", b"# Demo\n\n```python\nprint(1)\n```\n");
        ws.write("config.toml", b"[pkg]\nname = \"demo\"\n");
        ws.write(".env", b"KEY=1\n");

        let res = build_copy4ai_payload(&ws.root, &[ws.root.clone()], &Copy4AiOptions::default())
            .expect("should succeed");

        assert_eq!(res.file_count, 5);
        assert_eq!(res.char_count, res.output.chars().count());
        assert_eq!(res.estimated_tokens, estimate_tokens(res.char_count));
        assert!(res.output.contains("# Project Tree"));
        assert!(res.output.contains("├── src/"));
        assert!(res.output.contains("│   ├── utils/"));
        assert!(res.output.contains("│   │   └── math.rs"));
        assert!(res.output.contains("## src/app.py\n\n```python\nprint('hi')\n```"));
        assert!(res.output.contains("## src/utils/math.rs\n\n```rust\n"));
        assert!(res.output.contains("## config.toml\n\n```toml\n"));
        // README contains triple backticks so outer fence must grow to 4 backticks.
        assert!(res.output.contains("## README.md\n\n````markdown\n"));
        // Dotfile `.env` should have no language tag.
        assert!(res.output.contains("## .env\n\n```\nKEY=1\n```"));
        assert_eq!(format_thousands(4200), "4,200");
        assert_eq!(format_thousands(1234567), "1,234,567");
        assert_eq!(format_thousands(99), "99");
    }

    #[test]
    fn respects_gitignore_default_exclusions_and_skips_binaries() {
        let ws = TempWorkspace::new("ignore");
        ws.write(".gitignore", b"secret.txt\nbuild/\n*.tmp\n");
        ws.write("main.py", b"x = 1\n");
        ws.write("secret.txt", b"should not appear");
        ws.write("build/out.py", b"ignored build");
        ws.write("scratch.tmp", b"ignored tmp");
        ws.write(".git/HEAD", b"ref: refs/heads/main\n");
        ws.write("__pycache__/main.cpython-312.pyc", b"\x00\x01\x02");
        ws.write(".venv/lib/site.py", b"venv");
        ws.write("node_modules/pkg/index.js", b"nm");
        ws.write("target/debug/app", b"bin");
        ws.write(".mypy_cache/cache.json", b"{}");
        ws.write(".pytest_cache/README.md", b"cache");
        ws.write("image.png", &[0x89, b'P', b'N', b'G', 0, 0]);
        ws.write("nul_bytes.dat", b"abc\x00def");
        ws.write("bad_utf8.txt", &[0xFF, 0xFE, 0xFD]);

        let res = build_copy4ai_payload(&ws.root, &[ws.root.clone()], &Copy4AiOptions::default())
            .expect("should include main.py and .gitignore");

        assert!(res.output.contains("## main.py"));
        assert!(res.output.contains("## .gitignore"));
        // `.gitignore` itself contains the literal rule `secret.txt`, so check sections/content.
        assert!(!res.output.contains("## secret.txt"));
        assert!(!res.output.contains("should not appear"));
        let tree_section = res.output.split("# File Contents").next().unwrap_or("");
        assert!(!tree_section.contains("secret.txt"));
        assert!(!tree_section.contains("build/"));
        assert!(!tree_section.contains("scratch.tmp"));
        assert!(!res.output.contains("build/out.py"));
        assert!(!res.output.contains("scratch.tmp"));
        assert!(!res.output.contains(".git/HEAD"));
        assert!(!res.output.contains("__pycache__"));
        assert!(!res.output.contains(".venv"));
        assert!(!res.output.contains("node_modules"));
        assert!(!res.output.contains("target/debug"));
        assert!(!res.output.contains(".mypy_cache"));
        assert!(!res.output.contains(".pytest_cache"));
        assert!(!res.output.contains("image.png"));
        assert!(!res.output.contains("nul_bytes.dat"));
        assert!(!res.output.contains("bad_utf8.txt"));
        assert_eq!(res.skipped_binary, 3);
    }

    #[test]
    fn returns_error_when_only_binary_files_and_supports_total_cap() {
        let ws = TempWorkspace::new("edge");
        let bin = ws.write("blob.bin", &[0, 1, 2, 3]);
        let err = build_copy4ai_payload(&ws.root, &[bin], &Copy4AiOptions::default())
            .expect_err("binary-only selection must fail cleanly");
        assert_eq!(
            err,
            Copy4AiError::NoReadableFiles {
                skipped_binary: 1,
                skipped_large: 0
            }
        );

        ws.write("a.txt", b"hello world\n");
        ws.write("b.txt", b"second file that exceeds cap\n");
        let opts = Copy4AiOptions {
            max_total_bytes: 20,
            ..Default::default()
        };
        let capped = build_copy4ai_payload(&ws.root, &[ws.root.clone()], &opts)
            .expect("first file fits cap");
        assert_eq!(capped.file_count, 1);
        assert!(capped.truncated_by_cap);
        assert!(capped.output.contains("## a.txt"));
        assert!(!capped.output.contains("## b.txt"));
    }
}
