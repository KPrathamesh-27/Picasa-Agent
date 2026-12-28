pub mod import;
pub use import::*;

use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufReader, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum FsError {
    #[error("root is not a directory: {0}")]
    NotDirectory(PathBuf),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub root_path: PathBuf,
    pub file_id: Uuid,
    pub size_bytes: u64,
    pub created_at: Option<SystemTime>,
    pub modified_at: Option<SystemTime>,
}
const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "heic", "heif", "raw", "cr2", "nef",
    "arw", "dng", "mp4", "mov", "mkv", "avi", "webm",
];
const DEFAULT_EXCLUDED_DIR_NAMES: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    ".git",
    "node_modules",
    "target",
];

#[derive(Debug, Clone)]
pub struct DiscoveryOptions {
    pub excluded_dir_names: Vec<String>,
    pub excluded_paths: Vec<PathBuf>,
}

impl Default for DiscoveryOptions {
    fn default() -> Self {
        Self {
            excluded_dir_names: DEFAULT_EXCLUDED_DIR_NAMES
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            excluded_paths: Vec::new(),
        }
    }
}

impl DiscoveryOptions {
    pub fn with_excluded_path(mut self, path: impl Into<PathBuf>) -> Self {
        let p = path.into();
        let canonical = fs::canonicalize(&p).unwrap_or(p);
        self.excluded_paths.push(canonical);
        self
    }

    fn is_excluded_dir(&self, path: &Path) -> bool {
        if self.excluded_paths.iter().any(|ex| path.starts_with(ex)) {
            return true;
        }
        path.file_name()
            .and_then(|n| n.to_str())
            .map(|name| {
                let lower = name.to_ascii_lowercase();
                self.excluded_dir_names
                    .iter()
                    .any(|ex| ex.to_ascii_lowercase() == lower)
            })
            .unwrap_or(false)
    }
}

pub fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .map(|x| EXTENSIONS.contains(&x.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}
pub fn canonical_root(path: &Path) -> Result<PathBuf, FsError> {
    let path = fs::canonicalize(path)?;
    if path.is_dir() {
        Ok(path)
    } else {
        Err(FsError::NotDirectory(path))
    }
}
pub fn roots_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

#[cfg(windows)]
pub fn drive_is_hdd(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct StoragePropertyQuery {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 1],
    }
    #[repr(C)]
    struct DeviceSeekPenaltyDescriptor {
        version: u32,
        size: u32,
        incurs_seek_penalty: u8,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const std::ffi::c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: isize,
        ) -> isize;
        fn DeviceIoControl(
            h_device: isize,
            dw_io_control_code: u32,
            lp_in_buffer: *const std::ffi::c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut std::ffi::c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut std::ffi::c_void,
        ) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    let s = path.to_string_lossy();
    let trimmed = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let Some(drive_letter) = trimmed.chars().next().filter(|c| c.is_ascii_alphabetic()) else {
        return false;
    };
    let volume = format!(r"\\.\{}:", drive_letter.to_ascii_uppercase());
    let wide: Vec<u16> = std::ffi::OsStr::new(&volume)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    const INVALID_HANDLE_VALUE: isize = -1;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;

    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let query = StoragePropertyQuery {
        property_id: 7, // StorageDeviceSeekPenaltyProperty
        query_type: 0,  // PropertyStandardQuery
        additional_parameters: [0],
    };
    let mut desc = DeviceSeekPenaltyDescriptor {
        version: 0,
        size: 0,
        incurs_seek_penalty: 0,
    };
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &query as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            &mut desc as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of::<DeviceSeekPenaltyDescriptor>() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    unsafe { CloseHandle(handle) };
    ok != 0 && desc.incurs_seek_penalty != 0
}

#[cfg(not(windows))]
pub fn drive_is_hdd(_path: &Path) -> bool {
    false
}
/// Streams a file in 256 KiB chunks and returns its lowercase hex SHA-256 digest.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

struct TempFileGuard(Option<PathBuf>);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

/// Copies `src` to `dst` via a uniquely-named `.photoagent-tmp` staging file, verifies size
/// (and optional SHA-256), preserves `modified`/`accessed` (and Windows `created`) timestamps,
/// and atomically renames into place.
///
/// Deliberately NOT preserved: NTFS ACLs/alternate data streams and POSIX extended attributes.
/// When `allow_overwrite` is `false`, refuses to overwrite any existing destination (including
/// case-insensitive matches on Windows).
pub fn copy_file_verified(
    src: &Path,
    dst: &Path,
    verify_sha256: bool,
    preserve_times: bool,
    allow_overwrite: bool,
) -> std::io::Result<Option<String>> {
    if !allow_overwrite {
        if dst.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("Destination already exists: {}", dst.display()),
            ));
        }
        #[cfg(windows)]
        if let (Some(parent), Some(target_name)) =
            (dst.parent(), dst.file_name().and_then(|n| n.to_str()))
        {
            if parent.exists() {
                let target_lower = target_name.to_ascii_lowercase();
                for entry in fs::read_dir(parent)? {
                    if let Ok(e) = entry {
                        if e.file_name().to_string_lossy().to_ascii_lowercase() == target_lower {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::AlreadyExists,
                                format!(
                                    "Case-insensitive destination collision: {}",
                                    dst.display()
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.{}.photoagent-tmp",
        dst.file_name().and_then(|n| n.to_str()).unwrap_or("tmp"),
        Uuid::new_v4().simple()
    );
    let tmp_path = dst.with_file_name(tmp_name);
    let mut guard = TempFileGuard(Some(tmp_path.clone()));

    let src_meta = fs::metadata(src)?;
    let src_len = src_meta.len();
    fs::copy(src, &tmp_path)?;
    let tmp_len = fs::metadata(&tmp_path)?.len();
    if src_len != tmp_len {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Size mismatch after copy: expected {src_len}, got {tmp_len}"),
        ));
    }

    let hash = if verify_sha256 {
        let src_hash = sha256_file(src)?;
        let dst_hash = sha256_file(&tmp_path)?;
        if src_hash != dst_hash {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "SHA-256 verification mismatch",
            ));
        }
        Some(dst_hash)
    } else {
        None
    };

    if preserve_times {
        let mut times = fs::FileTimes::new();
        if let Ok(m) = src_meta.modified() {
            times = times.set_modified(m);
        }
        if let Ok(a) = src_meta.accessed() {
            times = times.set_accessed(a);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            if let Ok(c) = src_meta.created() {
                times = times.set_created(c);
            }
        }
        if let Ok(f) = fs::OpenOptions::new().write(true).open(&tmp_path) {
            let _ = f.set_times(times);
        }
    }

    if allow_overwrite && dst.exists() {
        let _ = fs::remove_file(dst);
    }
    fs::rename(&tmp_path, dst)?;
    guard.0 = None;
    Ok(hash)
}

/// Returns true if `path` is a symlink or (on Windows) a reparse point / junction.
pub fn is_reparse_point_or_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Checks whether `dst` exists, including case-insensitive / Unicode-normalized collisions on Windows.
pub fn destination_exists_ci(dst: &Path) -> std::io::Result<bool> {
    if dst.exists() {
        return Ok(true);
    }
    #[cfg(windows)]
    if let (Some(parent), Some(target_name)) =
        (dst.parent(), dst.file_name().and_then(|n| n.to_str()))
    {
        if parent.exists() {
            let target_lower = target_name.to_lowercase();
            for entry in fs::read_dir(parent)? {
                if let Ok(e) = entry {
                    if e.file_name().to_string_lossy().to_lowercase() == target_lower {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Validates that `src` and `dst` are safe move endpoints within `root`:
/// no `..` traversal, no symlinks/junctions/reparse points on `src`, `dst`, or ancestors,
/// and `dst` is not inside `src`.
pub fn validate_move_paths(root: &Path, src: &Path, dst: &Path) -> std::io::Result<()> {
    for p in [src, dst] {
        if p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Path traversal '..' not allowed: {}", p.display()),
            ));
        }
    }
    let norm_root = root
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&root.to_string_lossy())
        .to_lowercase();
    let norm_dst = dst
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&dst.to_string_lossy())
        .to_lowercase();
    if !norm_dst.starts_with(&norm_root) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Destination escapes library root: {}", dst.display()),
        ));
    }
    if dst.starts_with(src) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Destination cannot be inside source",
        ));
    }
    for check in [src, dst] {
        let mut cur = Some(check);
        while let Some(p) = cur {
            if p.as_os_str().is_empty() {
                break;
            }
            if is_reparse_point_or_symlink(p) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("Symlink/junction/reparse point blocked: {}", p.display()),
                ));
            }
            if p == root {
                break;
            }
            cur = p.parent();
        }
    }
    Ok(())
}

/// Returns free bytes available to the caller on the volume containing `path`.
pub fn available_disk_bytes(path: &Path) -> std::io::Result<u64> {
    let mut probe = path;
    while !probe.exists() {
        match probe.parent() {
            Some(p) if !p.as_os_str().is_empty() => probe = p,
            _ => break,
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(
                lp_directory_name: *const u16,
                lp_free_bytes_available_to_caller: *mut u64,
                lp_total_number_of_bytes: *mut u64,
                lp_total_number_of_free_bytes: *mut u64,
            ) -> i32;
        }
        let wide: Vec<u16> = probe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok != 0 {
            return Ok(avail);
        }
        return Err(std::io::Error::last_os_error());
    }
    #[cfg(not(windows))]
    {
        let _ = probe;
        Ok(u64::MAX)
    }
}

/// Stages `src` to a unique `.photoagent-tmp` sibling of `dst`, verifies size and SHA-256,
/// preserves timestamps, fsyncs the staged file, and returns `(tmp_path, sha256)` without
/// committing `dst` or deleting `src` yet.
pub fn stage_copy_verified(src: &Path, dst: &Path) -> std::io::Result<(PathBuf, String)> {
    if destination_exists_ci(dst)? {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("Destination already exists: {}", dst.display()),
        ));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.{}.photoagent-tmp",
        dst.file_name().and_then(|n| n.to_str()).unwrap_or("tmp"),
        Uuid::new_v4().simple()
    );
    let tmp_path = dst.with_file_name(tmp_name);
    let mut guard = TempFileGuard(Some(tmp_path.clone()));

    let src_meta = fs::metadata(src)?;
    let src_len = src_meta.len();
    fs::copy(src, &tmp_path)?;
    let tmp_len = fs::metadata(&tmp_path)?.len();
    if src_len != tmp_len {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Size mismatch after copy: expected {src_len}, got {tmp_len}"),
        ));
    }

    let src_hash = sha256_file(src)?;
    let dst_hash = sha256_file(&tmp_path)?;
    if src_hash != dst_hash {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "SHA-256 verification mismatch",
        ));
    }

    let mut times = fs::FileTimes::new();
    if let Ok(m) = src_meta.modified() {
        times = times.set_modified(m);
    }
    if let Ok(a) = src_meta.accessed() {
        times = times.set_accessed(a);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        if let Ok(c) = src_meta.created() {
            times = times.set_created(c);
        }
    }
    if let Ok(f) = fs::OpenOptions::new().write(true).open(&tmp_path) {
        let _ = f.set_times(times);
        let _ = f.sync_all();
    }

    guard.0 = None;
    Ok((tmp_path, dst_hash))
}

pub fn discover(
    root: &Path,
    on_file: impl FnMut(Candidate),
) -> Result<Vec<(PathBuf, String)>, FsError> {
    let (failures, _) =
        discover_with_options(root, &DiscoveryOptions::default(), || true, on_file)?;
    Ok(failures)
}
#[cfg(windows)]
fn filetime_to_system_time(ft: windows_sys::Win32::Foundation::FILETIME) -> Option<SystemTime> {
    const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;
    let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    if ticks < WINDOWS_TO_UNIX_EPOCH_100NS {
        return None;
    }
    let nanos = (ticks - WINDOWS_TO_UNIX_EPOCH_100NS).saturating_mul(100);
    UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))
}

#[cfg(windows)]
fn read_dir_fast(
    dir: &Path,
    root: &Path,
    options: &DiscoveryOptions,
    stack: &mut Vec<PathBuf>,
    failures: &mut Vec<(PathBuf, String)>,
    should_continue: &impl Fn() -> bool,
    on_file: &mut impl FnMut(Candidate),
) -> bool {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH,
        WIN32_FIND_DATAW,
    };

    let mut pattern: Vec<u16> = dir.as_os_str().encode_wide().collect();
    if !pattern.ends_with(&[b'\\' as u16, b'/' as u16]) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);

    let mut find_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FindExInfoBasic,
            &mut find_data as *mut _ as *mut _,
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        failures.push((
            dir.to_path_buf(),
            std::io::Error::last_os_error().to_string(),
        ));
        return false;
    }

    loop {
        if !should_continue() {
            unsafe { FindClose(handle) };
            return true;
        }
        let len = find_data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(find_data.cFileName.len());
        let name = std::ffi::OsString::from_wide(&find_data.cFileName[..len]);
        let name_str = name.to_string_lossy();
        if name_str != "." && name_str != ".." {
            let attrs = find_data.dwFileAttributes;
            let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
            let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
            if !is_reparse {
                let path = dir.join(&name);
                if is_dir {
                    if !options.is_excluded_dir(&path) {
                        stack.push(path);
                    }
                } else if supported(&path) {
                    let size_bytes = (u64::from(find_data.nFileSizeHigh) << 32)
                        | u64::from(find_data.nFileSizeLow);
                    let file_id =
                        Uuid::new_v5(&Uuid::NAMESPACE_URL, path.to_string_lossy().as_bytes());
                    on_file(Candidate {
                        path,
                        root_path: root.to_path_buf(),
                        file_id,
                        size_bytes,
                        created_at: filetime_to_system_time(find_data.ftCreationTime),
                        modified_at: filetime_to_system_time(find_data.ftLastWriteTime),
                    });
                }
            }
        }

        let next_ok = unsafe { FindNextFileW(handle, &mut find_data) };
        if next_ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_NO_MORE_FILES {
                failures.push((
                    dir.to_path_buf(),
                    std::io::Error::from_raw_os_error(err as i32).to_string(),
                ));
            }
            break;
        }
    }
    unsafe { FindClose(handle) };
    false
}

pub fn discover_with_options(
    root: &Path,
    options: &DiscoveryOptions,
    should_continue: impl Fn() -> bool,
    mut on_file: impl FnMut(Candidate),
) -> Result<(Vec<(PathBuf, String)>, bool), FsError> {
    let root = canonical_root(root)?;
    let mut failures = Vec::new();
    if options.is_excluded_dir(&root) {
        return Ok((failures, false));
    }
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        if !should_continue() {
            return Ok((failures, true));
        }
        #[cfg(windows)]
        {
            let cancelled = read_dir_fast(
                &dir,
                &root,
                options,
                &mut stack,
                &mut failures,
                &should_continue,
                &mut on_file,
            );
            if cancelled {
                return Ok((failures, true));
            }
        }
        #[cfg(not(windows))]
        match fs::read_dir(&dir) {
            Ok(entries) => {
                for entry in entries {
                    if !should_continue() {
                        return Ok((failures, true));
                    }
                    match entry {
                        Ok(entry) => {
                            let path = entry.path();
                            match entry.file_type() {
                                Ok(kind) if kind.is_symlink() => {}
                                Ok(kind) if kind.is_dir() => {
                                    if !options.is_excluded_dir(&path) {
                                        stack.push(path);
                                    }
                                }
                                Ok(kind) if kind.is_file() && supported(&path) => {
                                    let meta = fs::metadata(&path).ok();
                                    let file_id = Uuid::new_v5(
                                        &Uuid::NAMESPACE_URL,
                                        path.to_string_lossy().as_bytes(),
                                    );
                                    on_file(Candidate {
                                        path,
                                        root_path: root.clone(),
                                        file_id,
                                        size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                                        created_at: meta.as_ref().and_then(|m| m.created().ok()),
                                        modified_at: meta.as_ref().and_then(|m| m.modified().ok()),
                                    });
                                }
                                Ok(_) => {}
                                Err(error) => failures.push((path, error.to_string())),
                            }
                        }
                        Err(error) => failures.push((dir.clone(), error.to_string())),
                    }
                }
            }
            Err(error) => failures.push((dir, error.to_string())),
        }
    }
    Ok((failures, false))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_extensions_are_supported() {
        assert!(supported(Path::new("a.JPG")));
        assert!(!supported(Path::new("a.txt")));
    }
    #[test]
    fn detects_overlapping_roots() {
        assert!(roots_overlap(
            Path::new("D:/Photos"),
            Path::new("D:/Photos/2025")
        ));
    }
    #[test]
    fn skips_excluded_system_and_cache_directories() {
        let dir = tempfile::tempdir().unwrap();
        let kept_dir = dir.path().join("Trips");
        let git_dir = dir.path().join(".git");
        let cache_dir = dir.path().join("app_cache");
        fs::create_dir_all(&kept_dir).unwrap();
        fs::create_dir_all(&git_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();
        fs::write(kept_dir.join("ok.jpg"), b"x").unwrap();
        fs::write(git_dir.join("ignored.jpg"), b"x").unwrap();
        fs::write(cache_dir.join("cached.jpg"), b"x").unwrap();

        let opts = DiscoveryOptions::default().with_excluded_path(&cache_dir);
        let mut found = Vec::new();
        let (failures, cancelled) =
            discover_with_options(dir.path(), &opts, || true, |c| found.push(c.path)).unwrap();
        assert!(!cancelled);
        assert!(failures.is_empty());
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("ok.jpg"));
    }

    #[test]
    fn copy_file_verified_preserves_times_cleans_tmp_and_blocks_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("photo.jpg");
        fs::write(&src, b"hello-world-bytes").unwrap();
        let past = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let f = fs::OpenOptions::new().write(true).open(&src).unwrap();
        f.set_times(fs::FileTimes::new().set_modified(past))
            .unwrap();
        drop(f);

        let dst = dir.path().join("out/Photo.jpg");
        let hash = copy_file_verified(&src, &dst, true, true, false).unwrap();
        assert_eq!(hash, Some(sha256_file(&src).unwrap()));
        assert_eq!(fs::metadata(&dst).unwrap().modified().unwrap(), past);

        // No leftover .photoagent-tmp files
        let tmps: Vec<_> = fs::read_dir(dst.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".photoagent-tmp"))
            .collect();
        assert!(tmps.is_empty());

        // Refuses overwrite when allow_overwrite = false (including case-insensitive on Windows)
        let err = copy_file_verified(&src, &dst, true, true, false).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        #[cfg(windows)]
        {
            let ci_dst = dir.path().join("out/photo.jpg");
            let ci_err = copy_file_verified(&src, &ci_dst, true, true, false).unwrap_err();
            assert_eq!(ci_err.kind(), std::io::ErrorKind::AlreadyExists);
        }

        // Missing source cleans up without leaving any tmp file
        let missing = dir.path().join("missing.jpg");
        let fail_dst = dir.path().join("out/fail.jpg");
        assert!(copy_file_verified(&missing, &fail_dst, true, true, false).is_err());
        let tmps_after: Vec<_> = fs::read_dir(dst.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".photoagent-tmp"))
            .collect();
        assert!(tmps_after.is_empty());
    }
}
