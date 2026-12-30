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
//PORT pub mod dirdiff;
pub mod externalhelpers;
pub mod filediff;
pub mod fileio;
pub mod gutterrendererchunk;
//PORT pub mod imagediff;
pub mod inlinematcher;
pub mod iohelpers;
pub mod linkmap;
pub mod melddoc;
pub mod menuhelpers;
pub mod misc;
//PORT pub mod newdifftab;
//PORT pub mod patchdialog;
pub mod platform;
//PORT pub mod preferences;
pub mod recent;
pub mod settings;
pub mod sourceview;
pub mod style;
pub mod subclass;
//PORT pub mod tree;
//PORT pub mod treehelpers;
pub mod ui;
//PORT pub mod vcview;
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

//PORT-STUBS-BEGIN
macro_rules! stub_doc {
    ($module:ident, $name:ident) => {
        pub mod $module {
            use gtk::subclass::prelude::*;
            use gtk::{gio, glib};
            mod imp {
                use super::*;
                #[derive(Default)]
                pub struct $name;
                #[glib::object_subclass]
                impl ObjectSubclass for $name {
                    const NAME: &'static str = stringify!($name);
                    type Type = super::$name;
                    type ParentType = gtk::Box;
                    type Interfaces = (crate::melddoc::MeldDoc,);
                }
                impl ObjectImpl for $name {}
                impl WidgetImpl for $name {}
                impl BoxImpl for $name {}
                impl crate::melddoc::DocImpl for $name {
                    fn base(&self) -> Option<&crate::melddoc::DocBase> {
                        None
                    }
                }
            }
            glib::wrapper! {
                pub struct $name(ObjectSubclass<imp::$name>)
                    @extends gtk::Box, gtk::Widget,
                    @implements crate::melddoc::MeldDoc, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
            }
            #[allow(unused)]
            impl $name {
                pub fn stub() -> Self { glib::Object::new() }
                pub fn set_folders(&self, _: &[gio::File]) {}
                pub fn set_files(&self, _: &[Option<gio::File>]) {}
                pub fn auto_compare(&self) {}
                pub fn set_location(&self, _: Option<&std::path::Path>) {}
                pub fn compare_single_file(&self, _: &std::path::Path) -> Result<(), String> { Ok(()) }
                pub fn can_resolve(&self) -> bool { false }
                pub fn resolve(&self, _: &std::path::Path) {}
            }
            pub fn files_are_images(_: &[Option<gio::File>]) -> bool { false }
            pub fn delete_temp_files() {}
        }
    };
}
stub_doc!(dirdiff, DirDiff);
stub_doc!(imagediff, ImageDiff);
stub_doc!(newdifftab, NewDiffTab);
stub_doc!(vcview, VcView);
impl dirdiff::DirDiff {
    pub fn new(_: usize) -> Self {
        Self::stub()
    }
}
impl imagediff::ImageDiff {
    pub fn new(_: usize) -> Self {
        Self::stub()
    }
}
impl vcview::VcView {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::stub()
    }
}
impl newdifftab::NewDiffTab {
    pub fn new(_: &window::MeldWindow) -> Self {
        Self::stub()
    }
}
pub mod preferences {
    pub fn show(_: Option<&gtk::Window>) {}
}
pub mod patchdialog {
    pub struct PatchDialog;
    impl PatchDialog {
        pub fn new(_: &crate::filediff::FileDiff) -> Self {
            PatchDialog
        }
        pub fn show(&self) {}
    }
}
//PORT-STUBS-END
