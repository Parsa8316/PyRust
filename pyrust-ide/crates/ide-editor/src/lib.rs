mod document;
mod folding;
mod notebook;
mod syntax;

pub use document::{CursorState, Document};
pub use folding::{extract_python_folds, FoldKind, FoldRange, FoldState};
pub use notebook::{minimal_notebook_json, CellKind, CellOutput, NotebookCell, NotebookDocument};
pub use syntax::HighlightKind;

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const BINARY_EXTENSIONS: &[&str] = &[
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
    "pyc",
    "pyo",
    "pyd",
    "db",
    "sqlite",
    "sqlite3",
];

pub enum OpenDocument {
    Text(Document),
    Notebook(NotebookDocument),
}

impl OpenDocument {
    pub fn from_text(title: impl Into<String>, text: &str) -> Self {
        Self::Text(Document::from_text(title, text))
    }

    pub fn from_file(path: PathBuf) -> io::Result<Self> {
        if is_binary_file(&path)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Binary file skipped (not editable as text)",
            ));
        }

        if path.extension().and_then(|e| e.to_str()) == Some("ipynb") {
            return NotebookDocument::from_file(path).map(Self::Notebook);
        }

        Document::from_file(path).map(Self::Text)
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Text(d) => &d.title,
            Self::Notebook(n) => &n.title,
        }
    }

    pub fn tab_title(&self) -> String {
        match self {
            Self::Text(d) => d.tab_title(),
            Self::Notebook(n) => n.tab_title(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Text(d) => d.path.as_deref(),
            Self::Notebook(n) => n.path(),
        }
    }

    pub fn relocate_path(&mut self, old_base: &Path, new_base: &Path) -> bool {
        match self {
            Self::Text(d) => d.relocate_path(old_base, new_base),
            Self::Notebook(n) => n.relocate_path(old_base, new_base),
        }
    }

    pub fn is_dirty(&self) -> bool {
        match self {
            Self::Text(d) => d.is_dirty(),
            Self::Notebook(n) => n.is_dirty(),
        }
    }

    pub fn is_read_only(&self) -> bool {
        match self {
            Self::Text(d) => d.read_only,
            Self::Notebook(_) => false,
        }
    }

    pub fn version(&self) -> u64 {
        match self {
            Self::Text(d) => d.version,
            Self::Notebook(n) => n.version,
        }
    }

    pub fn save(&mut self) -> io::Result<PathBuf> {
        match self {
            Self::Text(d) => d.save(),
            Self::Notebook(n) => n.save(),
        }
    }

    pub fn save_as(&mut self, path: PathBuf) -> io::Result<PathBuf> {
        match self {
            Self::Text(d) => d.save_as(path),
            Self::Notebook(n) => n.save_as(path),
        }
    }

    pub fn language_label(&self) -> &'static str {
        match self {
            Self::Text(d) if d.is_python() => "Python",
            Self::Text(_) => "Plain Text",
            Self::Notebook(_) => "Jupyter Notebook",
        }
    }

    pub fn status_cursor_info(&self) -> String {
        match self {
            Self::Text(d) => {
                let (ln, col) = d.cursor_line_col();
                format!("Ln {}, Col {}", ln + 1, col + 1)
            }
            Self::Notebook(n) => n.status_summary(),
        }
    }
}

pub(crate) fn remap_path(current: &Path, old_base: &Path, new_base: &Path) -> Option<PathBuf> {
    let strip_verbatim = |p: &Path| -> PathBuf {
        #[cfg(windows)]
        {
            let s = p.to_string_lossy();
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
        p.to_path_buf()
    };
    let cur = strip_verbatim(current);
    let old = strip_verbatim(old_base);
    let new_b = strip_verbatim(new_base);
    if cur == old {
        return Some(new_b);
    }
    cur.strip_prefix(&old).ok().map(|rel| new_b.join(rel))
}

/// تشخیص سریع باینری بدون بارگذاری فایل حجیم در رم (فقط بررسی پسوند و ۴ کیلوبایت اول)
fn is_binary_file(path: &Path) -> io::Result<bool> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if BINARY_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
            return Ok(true);
        }
    }
    let mut file = File::open(path)?;
    let mut buf = [0u8; 4096];
    let n = file.read(&mut buf)?;
    Ok(buf[..n].contains(&0))
}
