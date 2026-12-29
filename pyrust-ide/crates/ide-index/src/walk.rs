use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const IGNORED_DIRS: &[&str] = &[
    ".venv",
    "venv",
    "__pycache__",
    ".git",
    "target",
    ".idea",
    "node_modules",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".eggs",
    ".vscode",
];

const PYTHON_EXTENSIONS: &[&str] = &["py", "pyi", "pyw"];
const MAX_INDEX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFingerprint {
    pub path: PathBuf,
    /// Normalized forward-slash path relative to workspace root.
    pub rel_path: String,
    pub module_name: String,
    pub mtime_secs: u64,
    pub size: u64,
}

pub fn should_ignore_dir(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

pub fn is_python_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PYTHON_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Iteratively walks `root` and collects Python source files (ignoring heavy/build dirs).
pub fn collect_python_files(root: &Path) -> Vec<FileFingerprint> {
    let mut results = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                let name = entry.file_name();
                if !should_ignore_dir(&name.to_string_lossy()) {
                    stack.push(path);
                }
                continue;
            }
            if !file_type.is_file() || !is_python_path(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size = meta.len();
            if size > MAX_INDEX_FILE_BYTES {
                continue;
            }
            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let rel_path = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let module_name = module_name_from_rel_path(&rel_path);

            results.push(FileFingerprint {
                path,
                rel_path,
                module_name,
                mtime_secs,
                size,
            });
        }
    }

    results.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    results
}

/// Computes a dotted Python module name from a forward-slash relative path.
pub fn module_name_from_rel_path(rel_path: &str) -> String {
    let without_ext = rel_path
        .strip_suffix(".pyi")
        .or_else(|| rel_path.strip_suffix(".pyw"))
        .or_else(|| rel_path.strip_suffix(".py"))
        .unwrap_or(rel_path);
    let trimmed = without_ext
        .strip_suffix("/__init__")
        .or_else(|| {
            if without_ext == "__init__" {
                Some("")
            } else {
                None
            }
        })
        .unwrap_or(without_ext);
    trimmed.trim_matches('/').replace('/', ".")
}

/// Reads a text file into UTF-8 `String` only if it does not contain NUL bytes in its first 4 KB.
pub fn read_text_if_non_binary(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut sniff = [0u8; BINARY_SNIFF_BYTES];
    let n = file.read(&mut sniff).ok()?;
    if sniff[..n].contains(&0) {
        return None;
    }
    let mut buf = Vec::with_capacity(n.saturating_add(1024));
    buf.extend_from_slice(&sniff[..n]);
    file.read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_INDEX_FILE_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}
