// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.
//
// This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
// Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
// option) any later version.
//
// This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
// implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU General Public License
// for more details.
//
// You should have received a copy of the GNU General Public License along with this program.  If not, see
// <https://www.gnu.org/licenses/>.

//! The user interface of Oxymeld.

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
pub mod platform;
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

/// Make the files compiled into the program available as `/io/github/peniwize/Oxymeld/...`.
pub fn register_resources() -> Result<(), glib::Error> {
    static DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/oxymeld.gresource"));
    // Copied, because GResource needs aligned data.
    gio::resources_register(&gio::Resource::from_data(&glib::Bytes::from(DATA))?);
    Ok(())
}
