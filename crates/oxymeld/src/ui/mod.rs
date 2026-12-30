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

pub mod bufferselectors;
pub mod cellrenderers;
pub mod chooser;
pub mod filebutton;
pub mod fileicon;
pub mod findbar;
pub mod gtkutil;
//PORT pub mod historyentry;
//PORT pub mod listwidget;
pub mod msgarea;
pub mod pathlabel;
pub mod recentselector;
pub mod statusbar;
//PORT pub mod textwrap;
//PORT pub mod vcdialogs;
//PORT-STUBS-BEGIN
pub mod vcdialogs {
    use std::ffi::OsString;
    use std::path::PathBuf;
    pub fn common_folder(files: &[PathBuf]) -> OsString {
        files[0].parent().map(|p| p.as_os_str().to_owned()).unwrap_or_default()
    }
    pub fn describe_commit(_: &dyn oxymeld_vc::Vc, _: &[PathBuf]) -> String {
        String::new()
    }
    pub async fn ask_push(_: &impl gtk::prelude::IsA<gtk::Widget>) -> bool {
        true
    }
    pub async fn ask_commit(
        _: &impl gtk::prelude::IsA<gtk::Widget>,
        _: &str,
        _: Option<&str>,
    ) -> Option<String> {
        Some("message".to_owned())
    }
}
//PORT-STUBS-END
