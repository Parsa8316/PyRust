use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const IGNORED_DIRS: &[&str] = &[
    ".venv",
    "venv",
    "env",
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
const PROJECT_EXTENSIONS: &[&str] = &[
    "py",
    "pyi",
    "pyw",
    "ipynb",
    "toml",
    "json",
    "yaml",
    "yml",
    "md",
    "txt",
    "cfg",
    "ini",
    "rs",
    "js",
    "ts",
    "jsx",
    "tsx",
    "html",
    "css",
    "scss",
    "sql",
    "sh",
    "bat",
    "ps1",
    "xml",
    "csv",
    "tsv",
    "env",
    "lock",
    "in",
    "go",
    "c",
    "h",
    "cpp",
    "hpp",
    "java",
    "kt",
    "rb",
    "php",
    "gitignore",
    "editorconfig",
];
const IGNORED_EXTENSIONS: &[&str] = &[
    "pyc",
    "pyo",
    "pyd",
    "pt",
    "pth",
    "onnx",
    "safetensors",
    "ckpt",
    "bin",
    "pkl",
    "pickle",
    "npy",
    "npz",
    "zip",
    "rar",
    "7z",
    "tar",
    "gz",
    "xz",
    "pdf",
    "docx",
    "doc",
    "xlsx",
    "xls",
    "pptx",
    "ppt",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "bmp",
    "ico",
    "mp4",
    "mp3",
    "wav",
    "exe",
    "dll",
    "so",
    "dylib",
    "db",
    "sqlite",
    "sqlite3",
];
const KNOWN_PROJECT_FILENAMES: &[&str] = &[
    "makefile",
    "dockerfile",
    "license",
    "readme",
    "procfile",
    "justfile",
    "pipfile",
    ".gitignore",
    ".editorconfig",
    ".env",
];
const MAX_INDEX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 4096;

#[derive(Debug, Clone, Default)]
pub struct WorkspaceScan {
    pub python_files: Vec<FileFingerprint>,
    /// Compact sorted forward-slash paths relative to workspace root.
    pub project_files: Vec<String>,
}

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

pub fn should_ignore_dir_path(dir: &Path, name: &str) -> bool {
    should_ignore_dir(name) || dir.join("pyvenv.cfg").is_file()
}

pub fn is_python_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PYTHON_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

pub fn is_project_file_path(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if IGNORED_EXTENSIONS.contains(&lower.as_str()) {
            return false;
        }
        if PROJECT_EXTENSIONS.contains(&lower.as_str()) {
            return true;
        }
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| KNOWN_PROJECT_FILENAMES.contains(&name.to_ascii_lowercase().as_str()))
}

pub fn should_ignore_rel_path(rel_path: &str) -> bool {
    rel_path
        .split('/')
        .rev()
        .skip(1)
        .any(should_ignore_dir)
}

/// Performs a single iterative walk of `root`, collecting both Python fingerprints and the
/// compact project file catalog for Quick Open.
pub fn scan_workspace(root: &Path) -> WorkspaceScan {
    let mut scan = WorkspaceScan::default();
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
                if !should_ignore_dir_path(&path, &name.to_string_lossy()) {
                    stack.push(path);
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let is_py = is_python_path(&path);
            let is_proj = is_py || is_project_file_path(&path);
            if !is_proj {
                continue;
            }

            let rel_path = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            scan.project_files.push(rel_path.clone());

            if !is_py {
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
            let module_name = module_name_from_rel_path(&rel_path);

            scan.python_files.push(FileFingerprint {
                path,
                rel_path,
                module_name,
                mtime_secs,
                size,
            });
        }
    }

    scan.python_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    scan.project_files.sort();
    scan
}

/// Iteratively walks `root` and collects Python source files (ignoring heavy/build dirs).
pub fn collect_python_files(root: &Path) -> Vec<FileFingerprint> {
    scan_workspace(root).python_files
}

/// Collects sorted relative paths of project files suitable for Quick Open.
pub fn collect_project_files(root: &Path) -> Vec<String> {
    scan_workspace(root).project_files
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
