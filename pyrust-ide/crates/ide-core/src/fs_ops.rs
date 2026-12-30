use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const WINDOWS_ILLEGAL_CHARS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Validates a single file or folder name safely across Windows, macOS, and Linux.
pub fn validate_entry_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Name cannot be empty.".to_owned());
    }
    if name == "." || name == ".." {
        return Err("Name cannot be '.' or '..'.".to_owned());
    }
    if name.contains('/') || name.contains('\\') {
        return Err("Name cannot contain path separators ('/' or '\\').".to_owned());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("Name cannot end with a dot or space.".to_owned());
    }
    if name
        .chars()
        .any(|ch| ch.is_control() || WINDOWS_ILLEGAL_CHARS.contains(&ch))
    {
        return Err("Name contains invalid characters (< > : \" | ? *).".to_owned());
    }

    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&upper.as_str()) {
        return Err(format!("'{name}' is a reserved Windows device name."));
    }

    Ok(())
}

/// Creates a new empty file inside `parent_dir`, failing if an entry already exists there.
pub fn create_file(parent_dir: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    if !parent_dir.is_dir() {
        return Err(format!(
            "Target directory does not exist: {}",
            parent_dir.display()
        ));
    }
    let target = parent_dir.join(name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("'{name}' already exists.")
            } else {
                format!("Failed to create '{name}': {e}")
            }
        })?;
    Ok(target)
}

/// Creates a new directory inside `parent_dir`, failing if an entry already exists there.
pub fn create_folder(parent_dir: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    if !parent_dir.is_dir() {
        return Err(format!(
            "Target directory does not exist: {}",
            parent_dir.display()
        ));
    }
    let target = parent_dir.join(name);
    if target.symlink_metadata().is_ok() {
        return Err(format!("'{name}' already exists."));
    }
    fs::create_dir(&target).map_err(|e| format!("Failed to create folder '{name}': {e}"))?;
    Ok(target)
}

/// Renames a file or folder in place, supporting case-only renames safely on Windows.
pub fn rename_entry(old_path: &Path, new_name: &str) -> Result<PathBuf, String> {
    validate_entry_name(new_name)?;
    if old_path.symlink_metadata().is_err() {
        return Err(format!("Item does not exist: {}", old_path.display()));
    }
    let parent = old_path
        .parent()
        .ok_or_else(|| "Cannot rename a root path.".to_owned())?;
    let old_name = old_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Item has an invalid file name.".to_owned())?;
    let new_path = parent.join(new_name);
    if old_name == new_name {
        return Ok(new_path);
    }

    let is_case_only = old_name.to_lowercase() == new_name.to_lowercase();
    if is_case_only {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let mut temp_path = parent.join(format!(".__pyrust_rename_tmp_{pid}_{nonce}"));
        let mut attempt = 0u32;
        while temp_path.symlink_metadata().is_ok() {
            attempt += 1;
            temp_path = parent.join(format!(".__pyrust_rename_tmp_{pid}_{nonce}_{attempt}"));
        }
        fs::rename(old_path, &temp_path)
            .map_err(|e| format!("Failed to rename '{old_name}': {e}"))?;
        if let Err(e) = fs::rename(&temp_path, &new_path) {
            let _ = fs::rename(&temp_path, old_path);
            return Err(format!("Failed to rename '{old_name}' to '{new_name}': {e}"));
        }
        return Ok(new_path);
    }

    if new_path.symlink_metadata().is_ok() {
        return Err(format!("An item named '{new_name}' already exists."));
    }
    fs::rename(old_path, &new_path)
        .map_err(|e| format!("Failed to rename '{old_name}' to '{new_name}': {e}"))?;
    Ok(new_path)
}

/// Deletes a file, symlink, or directory tree. Refuses to delete a filesystem root.
pub fn delete_entry(path: &Path) -> Result<(), String> {
    if path.parent().is_none() {
        return Err("Refusing to delete a filesystem root directory.".to_owned());
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Item does not exist ({}): {e}", path.display()))?;
    if meta.file_type().is_dir() {
        fs::remove_dir_all(path)
            .map_err(|e| format!("Failed to delete folder '{}': {e}", path.display()))
    } else {
        fs::remove_file(path)
            .map_err(|e| format!("Failed to delete file '{}': {e}", path.display()))
    }
}

/// Moves `src` into `target_dir`, refusing self/descendant moves, no-ops, and overwrites.
pub fn move_entry(src: &Path, target_dir: &Path) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(src)
        .map_err(|e| format!("Source does not exist ({}): {e}", src.display()))?;
    if !target_dir.is_dir() {
        return Err(format!(
            "Target directory does not exist: {}",
            target_dir.display()
        ));
    }
    if meta.file_type().is_dir() && is_same_or_descendant(src, target_dir) {
        return Err("Cannot move a folder into itself or one of its subfolders.".to_owned());
    }
    if src
        .parent()
        .is_some_and(|parent| paths_equivalent(parent, target_dir))
    {
        return Err("Item is already in the target folder.".to_owned());
    }
    let name = src
        .file_name()
        .ok_or_else(|| "Source has no file name.".to_owned())?;
    let dest = target_dir.join(name);
    if dest.symlink_metadata().is_ok() {
        return Err(format!(
            "An item named '{}' already exists in '{}'.",
            name.to_string_lossy(),
            target_dir.display()
        ));
    }
    fs::rename(src, &dest).map_err(|e| {
        format!(
            "Failed to move '{}' into '{}': {e}",
            src.display(),
            target_dir.display()
        )
    })?;
    Ok(dest)
}

/// Copies a file or directory recursively into `target_dir`.
///
/// On collision (such as pasting into the same folder or duplicating), generates a unique
/// sibling name like `stem_copy.ext`, `stem_copy_2.ext`, or `folder_copy`, `folder_copy_2`.
pub fn copy_entry(src: &Path, target_dir: &Path) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(src)
        .map_err(|e| format!("Source does not exist ({}): {e}", src.display()))?;
    if !target_dir.is_dir() {
        return Err(format!(
            "Target directory does not exist: {}",
            target_dir.display()
        ));
    }
    let is_dir = meta.file_type().is_dir();
    if is_dir && is_same_or_descendant(src, target_dir) {
        return Err("Cannot copy a folder into itself or one of its subfolders.".to_owned());
    }
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Source has an invalid file name.".to_owned())?;
    let dest = unique_copy_path(target_dir, name, is_dir);
    if is_dir {
        copy_dir_recursive(src, &dest)?;
    } else {
        fs::copy(src, &dest).map_err(|e| {
            format!(
                "Failed to copy '{}' to '{}': {e}",
                src.display(),
                dest.display()
            )
        })?;
    }
    Ok(dest)
}

/// Formats a Windows `explorer.exe /select,"..."` argument without verbatim prefixes or CRT over-quoting.
pub fn format_windows_explorer_select_arg(path: &Path) -> String {
    let cleaned = normalize_windows_display_path(path);
    format!("/select,\"{cleaned}\"")
}

fn normalize_windows_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let without_verbatim = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    };
    let mut cleaned = without_verbatim.replace('/', r"\");
    while cleaned.ends_with('\\') {
        let bytes = cleaned.as_bytes();
        let is_drive_root = bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
        let is_unc_root = cleaned == r"\\";
        if is_drive_root || is_unc_root {
            break;
        }
        cleaned.pop();
    }
    cleaned
}

/// Opens the OS file manager highlighting `path` (or its parent folder if unavailable).
pub fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };
        let target = if resolved.exists() {
            resolved
        } else {
            resolved
                .ancestors()
                .skip(1)
                .find(|ancestor| ancestor.exists())
                .map(Path::to_path_buf)
                .unwrap_or(resolved)
        };
        let select_arg = format_windows_explorer_select_arg(&target);
        // `explorer.exe` is a GUI subsystem binary, so do not pass CREATE_NO_WINDOW.
        // Use `raw_arg` so Windows CRT quoting does not wrap `/select,"..."` in outer quotes.
        Command::new("explorer.exe")
            .raw_arg(select_arg)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to launch File Explorer: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if path.exists() {
            cmd.arg("-R").arg(path);
        } else if let Some(parent) = path.parent() {
            cmd.arg(parent);
        } else {
            cmd.arg(path);
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to launch Finder: {e}"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to launch file manager: {e}"))
    }
}

/// Returns `true` if `candidate` is the same path as `ancestor` or nested beneath it.
pub fn is_same_or_descendant(ancestor: &Path, candidate: &Path) -> bool {
    let anc = canonical_or_normalized(ancestor);
    let cand = canonical_or_normalized(candidate);
    if paths_equivalent(&anc, &cand) {
        return true;
    }
    cand.starts_with(&anc)
}

fn canonical_or_normalized(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_windows_verbatim(resolved)
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    let na = canonical_or_normalized(a);
    let nb = canonical_or_normalized(b);
    #[cfg(windows)]
    {
        na.to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        na == nb
    }
}

fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path
}

fn unique_copy_path(target_dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let direct = target_dir.join(name);
    if direct.symlink_metadata().is_err() {
        return direct;
    }

    let (stem, ext) = if is_dir {
        (name, "")
    } else {
        match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, e),
            _ => (name, ""),
        }
    };

    let format_candidate = |suffix: &str| {
        if ext.is_empty() {
            format!("{stem}_{suffix}")
        } else {
            format!("{stem}_{suffix}.{ext}")
        }
    };

    let first = target_dir.join(format_candidate("copy"));
    if first.symlink_metadata().is_err() {
        return first;
    }

    let mut idx = 2u32;
    loop {
        let cand = target_dir.join(format_candidate(&format!("copy_{idx}")));
        if cand.symlink_metadata().is_err() {
            return cand;
        }
        idx += 1;
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir(dst).map_err(|e| format!("Failed to create folder '{}': {e}", dst.display()))?;
    let entries = fs::read_dir(src)
        .map_err(|e| format!("Failed to read folder '{}': {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read directory entry: {e}"))?;
        let entry_path = entry.path();
        let entry_dest = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| format!("Failed to inspect '{}': {e}", entry_path.display()))?;
        if file_type.is_dir() {
            copy_dir_recursive(&entry_path, &entry_dest)?;
        } else {
            fs::copy(&entry_path, &entry_dest).map_err(|e| {
                format!(
                    "Failed to copy '{}' to '{}': {e}",
                    entry_path.display(),
                    entry_dest.display()
                )
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "pyrust_fs_ops_{label}_{}_{nonce}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn validates_entry_names_strictly() {
        assert!(validate_entry_name("main.py").is_ok());
        assert!(validate_entry_name(".gitignore").is_ok());
        assert!(validate_entry_name("my-module_2.py").is_ok());

        for bad in [
            "",
            "   ",
            ".",
            "..",
            "a/b.py",
            r"a\b.py",
            "bad.",
            "bad ",
            "a<b.py",
            "a>b.py",
            "a:b.py",
            "a\"b.py",
            "a|b.py",
            "a?b.py",
            "a*b.py",
            "CON",
            "con.txt",
            "PRN",
            "AUX",
            "nul.py",
            "COM1",
            "lpt9.dat",
        ] {
            assert!(
                validate_entry_name(bad).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn create_file_and_folder_reject_conflicts() {
        let tmp = TempDir::new("create");
        let file = create_file(&tmp.path, "alpha.py").expect("create file");
        assert!(file.is_file());
        assert!(create_file(&tmp.path, "alpha.py").is_err());

        let folder = create_folder(&tmp.path, "pkg").expect("create folder");
        assert!(folder.is_dir());
        assert!(create_folder(&tmp.path, "pkg").is_err());
        assert!(create_file(&tmp.path, "pkg").is_err());
    }

    #[test]
    fn rename_handles_conflicts_and_case_only_rename() {
        let tmp = TempDir::new("rename");
        let alpha = create_file(&tmp.path, "alpha.py").expect("create alpha");
        let _beta = create_file(&tmp.path, "beta.py").expect("create beta");

        assert!(rename_entry(&alpha, "beta.py").is_err());

        let renamed = rename_entry(&alpha, "Alpha.py").expect("case-only rename");
        assert_eq!(renamed.file_name().and_then(|n| n.to_str()), Some("Alpha.py"));
        let names: Vec<String> = fs::read_dir(&tmp.path)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"Alpha.py".to_owned()));
        assert!(!names.contains(&"alpha.py".to_owned()));
    }

    #[test]
    fn copy_entry_supports_recursive_dirs_and_auto_suffix() {
        let tmp = TempDir::new("copy");
        let f = create_file(&tmp.path, "main.py").unwrap();
        fs::write(&f, "print(1)\n").unwrap();

        let c1 = copy_entry(&f, &tmp.path).expect("first copy");
        let c2 = copy_entry(&f, &tmp.path).expect("second copy");
        assert_eq!(c1.file_name().and_then(|n| n.to_str()), Some("main_copy.py"));
        assert_eq!(
            c2.file_name().and_then(|n| n.to_str()),
            Some("main_copy_2.py")
        );
        assert_eq!(fs::read_to_string(&c2).unwrap(), "print(1)\n");

        let dotfile = create_file(&tmp.path, ".env").unwrap();
        let dot_copy = copy_entry(&dotfile, &tmp.path).expect("dotfile copy");
        assert_eq!(
            dot_copy.file_name().and_then(|n| n.to_str()),
            Some(".env_copy")
        );

        let dir = create_folder(&tmp.path, "pkg").unwrap();
        let nested = create_file(&dir, "sub.py").unwrap();
        fs::write(&nested, "X = 42\n").unwrap();

        assert!(copy_entry(&dir, &dir).is_err());
        let nested_dir = create_folder(&dir, "inner").unwrap();
        assert!(copy_entry(&dir, &nested_dir).is_err());

        let copied_dir = copy_entry(&dir, &tmp.path).expect("copy folder");
        assert_eq!(
            copied_dir.file_name().and_then(|n| n.to_str()),
            Some("pkg_copy")
        );
        assert_eq!(
            fs::read_to_string(copied_dir.join("sub.py")).unwrap(),
            "X = 42\n"
        );
    }

    #[test]
    fn move_and_delete_enforce_safety_guards() {
        let tmp = TempDir::new("move_delete");
        let src_dir = create_folder(&tmp.path, "src").unwrap();
        let child_dir = create_folder(&src_dir, "sub").unwrap();
        let other_dir = create_folder(&tmp.path, "dst").unwrap();
        let file = create_file(&src_dir, "mod.py").unwrap();
        fs::write(&file, "a = 1").unwrap();

        // Refuse moving directory into itself or descendant, and no-op same parent move.
        assert!(move_entry(&src_dir, &src_dir).is_err());
        assert!(move_entry(&src_dir, &child_dir).is_err());
        assert!(move_entry(&file, &src_dir).is_err());

        let conflict = create_file(&other_dir, "mod.py").unwrap();
        assert!(move_entry(&file, &other_dir).is_err());
        delete_entry(&conflict).expect("delete file");
        assert!(!conflict.exists());

        let moved = move_entry(&file, &other_dir).expect("move file");
        assert!(!file.exists());
        assert!(moved.is_file());
        assert_eq!(fs::read_to_string(&moved).unwrap(), "a = 1");

        delete_entry(&src_dir).expect("delete non-empty directory");
        assert!(!src_dir.exists());
    }

    #[test]
    fn formats_windows_explorer_select_arg_cleanly() {
        assert_eq!(
            format_windows_explorer_select_arg(Path::new(r"C:\Users\P A R S A\Desktop\main.py")),
            r#"/select,"C:\Users\P A R S A\Desktop\main.py""#
        );
        assert_eq!(
            format_windows_explorer_select_arg(Path::new(
                r"\\?\C:\Users\P A R S A\Desktop\main.py"
            )),
            r#"/select,"C:\Users\P A R S A\Desktop\main.py""#
        );
        assert_eq!(
            format_windows_explorer_select_arg(Path::new(
                r"\\?\UNC\fileserver\share\project\app.py"
            )),
            r#"/select,"\\fileserver\share\project\app.py""#
        );
        assert_eq!(
            format_windows_explorer_select_arg(Path::new("C:/Users/Alice/my proj/")),
            r#"/select,"C:\Users\Alice\my proj""#
        );
        assert_eq!(
            format_windows_explorer_select_arg(Path::new("C:/")),
            r#"/select,"C:\""#
        );
        assert_eq!(
            format_windows_explorer_select_arg(Path::new(r"\\?\C:\پروژه تست\فایل.py")),
            r#"/select,"C:\پروژه تست\فایل.py""#
        );
    }
}
