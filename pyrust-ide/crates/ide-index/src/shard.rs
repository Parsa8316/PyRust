use crate::schema::{ArchivedIndexShard, IndexShard};
use memmap2::{Mmap, MmapOptions};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::mem::align_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SHARD_MAGIC: [u8; 8] = *b"PYRSTIDX";
pub const SHARD_SCHEMA_VERSION: u32 = 2;
/// Multiple of 16 bytes so the archived root directly follows an OS page-aligned mmap safely.
pub const HEADER_SIZE: usize = 64;

const SHARD_EXT: &str = "pyidx";
const TMP_EXT: &str = "tmp";

static SHARD_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub enum ShardError {
    Io(io::Error),
    TooShort,
    BadMagic,
    BadVersion { found: u32, expected: u32 },
    LengthMismatch,
    Misaligned,
    ChecksumMismatch { found: u32, expected: u32 },
    ValidationFailed(String),
    RootMismatch,
    CorruptLayout,
}

impl std::fmt::Display for ShardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "shard I/O error: {e}"),
            Self::TooShort => write!(f, "shard file smaller than header"),
            Self::BadMagic => write!(f, "shard magic header mismatch"),
            Self::BadVersion { found, expected } => {
                write!(
                    f,
                    "shard schema version mismatch (found {found}, expected {expected})"
                )
            }
            Self::LengthMismatch => write!(f, "shard payload length mismatch"),
            Self::Misaligned => write!(f, "shard payload alignment invalid"),
            Self::ChecksumMismatch { found, expected } => {
                write!(
                    f,
                    "shard CRC32 mismatch (found {found:#x}, expected {expected:#x})"
                )
            }
            Self::ValidationFailed(msg) => write!(f, "shard bytecheck validation failed: {msg}"),
            Self::RootMismatch => write!(f, "shard root path does not match workspace"),
            Self::CorruptLayout => write!(f, "shard internal table layout inconsistent"),
        }
    }
}

/// Memory-mapped, fully validated read-only index shard.
pub struct MappedShard {
    path: PathBuf,
    mmap: Mmap,
    payload_len: usize,
}

impl MappedShard {
    pub fn open_and_validate(path: &Path, expected_root: Option<&str>) -> Result<Self, ShardError> {
        let file = File::open(path).map_err(ShardError::Io)?;
        let file_len = file.metadata().map_err(ShardError::Io)?.len();
        if file_len < HEADER_SIZE as u64 {
            return Err(ShardError::TooShort);
        }

        // SAFETY: Shards written by `write_shard` use unique versioned filenames, are finalized
        // via atomic rename before mapping, and are never overwritten or deleted while mapped.
        let mmap = unsafe { MmapOptions::new().map(&file) }.map_err(ShardError::Io)?;
        if mmap.len() < HEADER_SIZE {
            return Err(ShardError::TooShort);
        }

        if mmap[0..8] != SHARD_MAGIC {
            return Err(ShardError::BadMagic);
        }

        let version = u32::from_le_bytes(mmap[8..12].try_into().map_err(|_| ShardError::TooShort)?);
        if version != SHARD_SCHEMA_VERSION {
            return Err(ShardError::BadVersion {
                found: version,
                expected: SHARD_SCHEMA_VERSION,
            });
        }

        let expected_crc =
            u32::from_le_bytes(mmap[12..16].try_into().map_err(|_| ShardError::TooShort)?);
        let payload_len_u64 =
            u64::from_le_bytes(mmap[16..24].try_into().map_err(|_| ShardError::TooShort)?);
        let payload_len =
            usize::try_from(payload_len_u64).map_err(|_| ShardError::LengthMismatch)?;
        let total_expected = HEADER_SIZE
            .checked_add(payload_len)
            .ok_or(ShardError::LengthMismatch)?;
        if total_expected != mmap.len() {
            return Err(ShardError::LengthMismatch);
        }

        let payload = &mmap[HEADER_SIZE..total_expected];
        let align = align_of::<ArchivedIndexShard>();
        if !(payload.as_ptr() as usize).is_multiple_of(align) {
            return Err(ShardError::Misaligned);
        }

        let actual_crc = crc32fast::hash(payload);
        if actual_crc != expected_crc {
            return Err(ShardError::ChecksumMismatch {
                found: actual_crc,
                expected: expected_crc,
            });
        }

        let archived = rkyv::access::<ArchivedIndexShard, rkyv::rancor::Error>(payload)
            .map_err(|e| ShardError::ValidationFailed(e.to_string()))?;

        if let Some(root) = expected_root {
            if archived.root_path.as_str() != root {
                return Err(ShardError::RootMismatch);
            }
        }

        if archived.strings.offsets.is_empty()
            || archived.file_symbol_ranges.len() != archived.files.len()
            || archived.file_reexport_ranges.len() != archived.files.len()
            || archived.file_all_ranges.len() != archived.files.len()
        {
            return Err(ShardError::CorruptLayout);
        }

        Ok(Self {
            path: path.to_path_buf(),
            mmap,
            payload_len,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn archived(&self) -> &ArchivedIndexShard {
        let end = HEADER_SIZE + self.payload_len;
        let payload = &self.mmap[HEADER_SIZE..end];
        // SAFETY: `open_and_validate` verified header, exact length, alignment, CRC32 checksum,
        // and `rkyv::access` bytecheck validation. The mapped file is immutable and never mutated
        // in place while this `MappedShard` is alive.
        unsafe { rkyv::access_unchecked::<ArchivedIndexShard>(payload) }
    }
}

/// Serializes `shard` into a new versioned filename in `cache_dir` (never overwriting in place).
pub fn write_shard(cache_dir: &Path, ws_hash: u64, shard: &IndexShard) -> io::Result<PathBuf> {
    let prefix = format!("shard-{ws_hash:016x}-");
    write_named_shard(cache_dir, &prefix, shard)
}

/// Serializes `shard` under `cache_dir` with a unique versioned filename starting with `prefix`.
pub fn write_named_shard(
    cache_dir: &Path,
    prefix: &str,
    shard: &IndexShard,
) -> io::Result<PathBuf> {
    fs::create_dir_all(cache_dir)?;

    let payload = rkyv::to_bytes::<rkyv::rancor::Error>(shard)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let crc = crc32fast::hash(&payload);
    let payload_len = payload.len() as u64;

    let mut header = [0u8; HEADER_SIZE];
    header[0..8].copy_from_slice(&SHARD_MAGIC);
    header[8..12].copy_from_slice(&SHARD_SCHEMA_VERSION.to_le_bytes());
    header[12..16].copy_from_slice(&crc.to_le_bytes());
    header[16..24].copy_from_slice(&payload_len.to_le_bytes());

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = SHARD_SEQ.fetch_add(1, Ordering::Relaxed);

    let stem = format!("{prefix}{nanos:016x}-{seq:06x}");
    let tmp_path = cache_dir.join(format!("{stem}.{TMP_EXT}"));
    let final_path = cache_dir.join(format!("{stem}.{SHARD_EXT}"));

    {
        let file = File::create(&tmp_path)?;
        let mut writer = BufWriter::new(file);
        writer.write_all(&header)?;
        writer.write_all(&payload)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
    }

    fs::rename(&tmp_path, &final_path)?;
    Ok(final_path)
}

/// Lists cached shard paths matching `prefix` sorted newest-first by filename generation key.
pub fn list_named_shards(cache_dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(prefix) && name.ends_with(&format!(".{SHARD_EXT}")) {
                Some(e.path())
            } else {
                None
            }
        })
        .collect();
    paths.sort_by(|a, b| b.cmp(a));
    paths
}

/// Lists cached shard paths for `ws_hash` sorted newest-first by filename generation key.
pub fn list_workspace_shards(cache_dir: &Path, ws_hash: u64) -> Vec<PathBuf> {
    let prefix = format!("shard-{ws_hash:016x}-");
    list_named_shards(cache_dir, &prefix)
}

/// Removes old shard generations and leftover `.tmp` files matching `prefix` after unmapping.
pub fn cleanup_named_shards(cache_dir: &Path, prefix: &str, keep_path: Option<&Path>) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(prefix) {
            continue;
        }
        let path = entry.path();
        if keep_path.is_some_and(|keep| keep == path) {
            continue;
        }
        if name.ends_with(&format!(".{SHARD_EXT}")) || name.ends_with(&format!(".{TMP_EXT}")) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Removes old shard generations and leftover `.tmp` files for `ws_hash` after unmapping.
pub fn cleanup_old_shards(cache_dir: &Path, ws_hash: u64, keep_path: Option<&Path>) {
    let prefix = format!("shard-{ws_hash:016x}-");
    cleanup_named_shards(cache_dir, &prefix, keep_path);
}

pub fn normalize_root_string(root: &Path) -> String {
    let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let text = canonical.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    let text = text
        .strip_prefix("//?/")
        .unwrap_or(&text)
        .to_ascii_lowercase();
    text.trim_end_matches('/').to_owned()
}

/// Stable FNV-1a 64-bit hash of the normalized workspace root path.
pub fn workspace_cache_hash(normalized_root: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in normalized_root.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn default_cache_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(base).join("pyrust-ide").join("index");
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
            return PathBuf::from(xdg).join("pyrust-ide").join("index");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".cache")
                .join("pyrust-ide")
                .join("index");
        }
    }
    std::env::temp_dir().join("pyrust-ide-index")
}

/// Shared user-level cache directory for Cold World (`stdlib` + per-package) shards.
pub fn default_cold_cache_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(base)
            .join("PyRustIDE")
            .join("cache")
            .join("cold");
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("pyrust-ide")
            .join("cold");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
            return PathBuf::from(xdg).join("pyrust-ide").join("cold");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".cache")
                .join("pyrust-ide")
                .join("cold");
        }
    }
    std::env::temp_dir().join("pyrust-ide-cold")
}
