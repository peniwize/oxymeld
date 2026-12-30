//! `tempfile.NamedTemporaryFile(delete=False)` with Python's names, directory and mode.
//!
//! The view later deletes these files, and only if they are directly in [`temp_dir`].

use std::collections::hash_map::RandomState;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::ospath;

const CHARACTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
const ATTEMPTS: usize = 10_000;

fn random_name() -> String {
    // Each RandomState has a different, randomly seeded key.
    let mut bits = RandomState::new().build_hasher().finish();
    let base = CHARACTERS.len() as u64;
    (0..8)
        .map(|_| {
            let c = CHARACTERS[(bits % base) as usize];
            bits /= base;
            char::from(c)
        })
        .collect()
}

fn create_new(path: &Path) -> io::Result<File> {
    // O_CREAT | O_EXCL never follows a symbolic link.
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn is_usable(dir: &Path) -> bool {
    for _ in 0..100 {
        let path = dir.join(random_name());
        match create_new(&path) {
            Ok(mut file) => {
                let written = file.write_all(b"blat").is_ok();
                return std::fs::remove_file(&path).is_ok() && written;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return false,
        }
    }
    false
}

/// Python's `tempfile.gettempdir()`: the first directory in which a file can be created
pub fn temp_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let from_env = ["TMPDIR", "TEMP", "TMP"]
            .into_iter()
            .filter_map(std::env::var_os)
            .filter(|v| !v.is_empty());
        let fixed = ["/tmp", "/var/tmp", "/usr/tmp", "."].map(OsString::from);
        from_env
            .chain(fixed)
            .map(|dir| PathBuf::from(ospath::abspath(&dir)))
            .find(|dir| is_usable(dir))
            .unwrap_or_else(|| "/tmp".into())
    })
}

/// Create a file that the caller must delete
pub fn create(prefix: &str, suffix: &OsStr) -> io::Result<(File, PathBuf)> {
    for _ in 0..ATTEMPTS {
        let mut name = OsString::from(prefix);
        name.push(random_name());
        name.push(suffix);
        let path = temp_dir().join(name);
        match create_new(&path) {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "No usable temporary file name found",
    ))
}
