//! Names and places; the counterpart of `meld/conf.py`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const APPLICATION_NAME: &str = "Meld";
pub const APPLICATION_ID: &str = "org.gnome.Meld";
pub const SETTINGS_SCHEMA_ID: &str = "org.gnome.meld";
pub const RESOURCE_BASE: &str = "/org/gnome/meld";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Dirs {
    data: PathBuf,
    locale: PathBuf,
    uninstalled: bool,
}

fn dirs() -> &'static Dirs {
    static DIRS: OnceLock<Dirs> = OnceLock::new();
    DIRS.get_or_init(|| {
        // Relative to the program, so that it can be installed anywhere.
        let share = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.parent()?.join("share")))
            .filter(|share| share.join("meld/styles").is_dir());
        match share {
            Some(share) => Dirs {
                data: share.join("meld"),
                locale: share.join("locale"),
                uninstalled: false,
            },
            None => Dirs {
                data: Path::new(env!("OUT_DIR")).join("share"),
                locale: "/usr/share/locale".into(),
                uninstalled: true,
            },
        }
    })
}

/// The directory with the style schemes.
pub fn data_dir() -> &'static Path {
    &dirs().data
}

pub fn locale_dir() -> &'static Path {
    &dirs().locale
}

/// Whether the program runs from its build directory.
pub fn is_uninstalled() -> bool {
    dirs().uninstalled
}
