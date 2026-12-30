//! The user interface of Meld.

pub mod accelerators;
pub mod actiongutter;
pub mod app;
pub mod buffer;
pub mod bufferlines;
pub mod chunkmap;
pub mod conf;
pub mod diffgrid;
pub mod dirdiff;
pub mod externalhelpers;
pub mod filediff;
pub mod fileio;
pub mod gutterrendererchunk;
pub mod imagediff;
pub mod inlinematcher;
pub mod iohelpers;
pub mod linkmap;
pub mod melddoc;
pub mod menuhelpers;
pub mod misc;
pub mod newdifftab;
pub mod patchdialog;
pub mod preferences;
pub mod recent;
pub mod settings;
pub mod sourceview;
pub mod style;
pub mod subclass;
pub mod template;
pub mod tree;
pub mod treehelpers;
pub mod ui;
pub mod vcview;
pub mod window;
pub mod windowstate;

use gtk::{gio, glib};

/// Make the files compiled into the program available as `/org/gnome/meld/...`.
pub fn register_resources() -> Result<(), glib::Error> {
    static DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/meld.gresource"));
    // Copied, because GResource needs aligned data.
    gio::resources_register(&gio::Resource::from_data(&glib::Bytes::from(DATA))?);
    Ok(())
}
