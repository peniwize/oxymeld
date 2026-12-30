// SPDX-FileCopyrightText: 2012-2013, 2017-2018 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/recent.py` of Meld 3.24.1.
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

//! Recently used comparisons; a port of `meld/recent.py`.
//!
//! GTK's list of recent files is for single files.  So for each comparison there is a small file
//! that names its files, and that is what GTK is told about.

use crate::melddoc::DocImpl;
use glib::translate::*;
use gtk::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const MIME_TYPE: &str = "application/x-meld-comparison";
const SUFFIX: &str = ".meldcmp";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecentType {
    File,
    Folder,
    VersionControl,
    Merge,
}

impl RecentType {
    const ALL: [RecentType; 4] = [Self::File, Self::Folder, Self::VersionControl, Self::Merge];

    fn as_str(self) -> &'static str {
        match self {
            RecentType::File => "File",
            RecentType::Folder => "Folder",
            RecentType::VersionControl => "Version control",
            RecentType::Merge => "Merge",
        }
    }
}

/// The kind of a comparison and what it compares.
pub type Comparison = (RecentType, Vec<Option<gio::File>>);

pub struct RecentFiles {
    manager: gtk::RecentManager,
    dir: PathBuf,
    app_exec: String,
    /// The URIs of the files that describe the comparisons.
    stored: RefCell<HashMap<(RecentType, Vec<String>), String>>,
}

/// The list of recent comparisons of the user.
pub fn recent_comparisons() -> Rc<RecentFiles> {
    thread_local!(static RECENT: RefCell<Option<Rc<RecentFiles>>> = const { RefCell::new(None) });
    if let Some(recent) = RECENT.with_borrow(Clone::clone) {
        return recent;
    }
    let recent = RecentFiles::new();
    RECENT.set(Some(recent.clone()));
    recent
}

impl RecentFiles {
    fn new() -> Rc<Self> {
        let exe = std::env::current_exe().unwrap_or_else(|_| "oxymeld".into());
        let recent = Rc::new(RecentFiles {
            manager: gtk::RecentManager::default().unwrap_or_default(),
            dir: glib::user_data_dir().join("oxymeld"),
            app_exec: exe.to_string_lossy().into_owned(),
            stored: RefCell::default(),
        });
        if let Err(error) = std::fs::create_dir_all(&recent.dir) {
            glib::g_warning!("oxymeld", "Cannot create {}: {error}", recent.dir.display());
        }
        recent.clean();
        recent.update();
        let weak = Rc::downgrade(&recent);
        recent.manager.connect_changed(move |_| {
            if let Some(recent) = weak.upgrade() {
                recent.update();
            }
        });
        recent
    }

    /// Add the comparison shown in a tab.
    pub fn add(&self, tab: &dyn DocImpl) {
        if let Some((kind, files)) = tab.comparison() {
            // Comparisons with an empty pane are not worth remembering.
            if let Some(files) = files.into_iter().collect::<Option<Vec<_>>>() {
                self.add_comparison(kind, &files);
            }
        }
    }

    pub fn add_comparison(&self, kind: RecentType, files: &[gio::File]) {
        if files.is_empty() || files.iter().any(is_on_tmpfs) {
            return;
        }
        let uris: Vec<String> = files.iter().map(|f| f.uri().into()).collect();
        if uris.iter().any(String::is_empty) {
            return;
        }
        let names: Vec<String> = files.iter().map(|f| f.parse_name().into()).collect();

        // If the comparison is already registered, then add its file again.
        let known = self.stored.borrow().get(&(kind, uris.clone())).cloned();
        let uri = match known {
            Some(uri) => uri,
            None => match self.write(kind, &uris) {
                Ok(path) => gio::File::for_path(path).uri().into(),
                Err(error) => {
                    glib::g_warning!("oxymeld", "Cannot store a recent comparison: {error}");
                    return;
                }
            },
        };
        let display_name = if uris.len() > 1 {
            shorten_names(&names).join(" : ")
        } else {
            let home = std::env::var("HOME")
                .unwrap_or_else(|_| glib::home_dir().to_string_lossy().into_owned());
            let home = home.trim_end_matches('/');
            let path = match names[0].strip_prefix(home) {
                Some(rest) => format!("~{rest}"),
                None => names[0].clone(),
            };
            format!("{} {path}", tr("Version control:"))
        };
        let data = gtk::RecentData {
            display_name: Some(display_name),
            description: Some(format!("{} comparison\n{}", kind.as_str(), uris.join(", "))),
            mime_type: MIME_TYPE.to_owned(),
            app_name: "Oxymeld".to_owned(),
            app_exec: format!("{} --comparison-file %u", self.app_exec),
            groups: Vec::new(),
            is_private: true,
        };
        self.manager.add_full(&uri, &data);
    }

    /// Read a stored comparison.
    pub fn read(&self, uri: &str) -> Result<(RecentType, Vec<gio::File>), String> {
        let path = gio::File::for_uri(uri).path().filter(|p| p.exists());
        let path = path.ok_or("Recent comparison file does not exist")?;
        let text = std::fs::read(path).map_err(|e| e.to_string())?;
        let text = String::from_utf8(text).map_err(|e| e.to_string())?;
        let (kind, uris) = parse(&text).ok_or("Invalid recent comparison file")?;
        Ok((kind, uris.iter().map(|u| gio::File::for_uri(u)).collect()))
    }

    /// Store a comparison in a new file with a random name.
    fn write(&self, kind: RecentType, uris: &[String]) -> std::io::Result<PathBuf> {
        loop {
            let name = glib::uuid_string_random().replace('-', "");
            let path = self.dir.join(format!("recent-{}{SUFFIX}", &name[..8]));
            let mut options = std::fs::OpenOptions::new();
            let mut file = match options.write(true).create_new(true).mode(0o600).open(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                other => other?,
            };
            let (kind, uris) = (kind.as_str(), uris.join(";"));
            write!(file, "[Comparison]\ntype = {kind}\nuris = {uris}\n\n")?;
            return Ok(path);
        }
    }

    fn items(&self) -> Vec<gtk::RecentInfo> {
        let mut items = self.manager.items();
        items.retain(|i| i.mime_type().is_some_and(|m| m == MIME_TYPE));
        items
    }

    /// Remove entries without a file and files without an entry.
    fn clean(&self) {
        let mut listed = Vec::new();
        for item in self.items() {
            let Some(uri) = item.uri() else { continue };
            if item.exists() {
                listed.extend(gio::File::for_uri(&uri).path());
            } else {
                let _ = self.manager.remove_item(&uri);
            }
        }
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let is_ours = Path::new(&entry.file_name()).to_string_lossy().ends_with(SUFFIX);
            if is_ours && !listed.contains(&path) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn update(&self) {
        let mut stored = HashMap::new();
        for item in self.items().into_iter().filter(|i| i.exists()) {
            let Some(uri) = item.uri() else { continue };
            if let Ok((kind, files)) = self.read(&uri) {
                let uris = files.iter().map(|f| f.uri().into()).collect();
                stored.insert((kind, uris), uri.into());
            }
        }
        self.stored.replace(stored);
    }
}

/// Parse a comparison file, which has the format of Python's `configparser`.
fn parse(text: &str) -> Option<(RecentType, Vec<String>)> {
    let mut section = None;
    let mut options: HashMap<String, String> = HashMap::new();
    let mut last: Option<String> = None;
    for line in text.lines() {
        let content = line.trim();
        if content.is_empty() || content.starts_with(['#', ';']) {
            continue;
        }
        let is_continuation = line.starts_with(char::is_whitespace);
        if let (true, Some(value)) =
            (is_continuation, last.as_ref().and_then(|k| options.get_mut(k)))
        {
            value.push('\n');
            value.push_str(content);
        } else if let Some(name) = content.strip_prefix('[').and_then(|c| c.split_once(']')) {
            section = Some(name.0.to_owned());
            last = None;
        } else {
            let (key, value) = content.split_once(['=', ':'])?;
            if section.as_ref()? == "Comparison" {
                let key = key.trim().to_lowercase();
                if options.insert(key.clone(), value.trim().to_owned()).is_some() {
                    return None;
                }
                last = Some(key);
            } else {
                last = None;
            }
        }
    }
    let kind = options.get("type")?;
    let kind = RecentType::ALL.into_iter().find(|t| t.as_str() == kind)?;
    Some((kind, options.get("uris")?.split(';').map(str::to_owned).collect()))
}

fn is_on_tmpfs(file: &gio::File) -> bool {
    let Some(path) = file.path() else { return false };
    unsafe {
        let mount = gio::ffi::g_unix_mount_for(path.to_glib_none().0, std::ptr::null_mut());
        if mount.is_null() {
            return false;
        }
        let kind: Option<String> = from_glib_none(gio::ffi::g_unix_mount_get_fs_type(mount));
        gio::ffi::g_unix_mount_free(mount);
        kind.is_some_and(|k| k == "tmpfs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_files() {
        let good = "[Comparison]\ntype = Version control\nuris = file:///a%3Bb;file:///c=d\n\n";
        let uris = vec!["file:///a%3Bb".to_owned(), "file:///c=d".to_owned()];
        assert_eq!(parse(good), Some((RecentType::VersionControl, uris)));
        assert!(parse("# x\n[other]\na=b\n[Comparison]\nTYPE: File\nuris: x\n").is_some());
        for bad in [
            "",
            "type = File\nuris = x\n",
            "[Comparison]\ntype = File\n",
            "[Comparison]\ntype = file\nuris = x\n",
            "[Comparison]\ntype = File\ntype = File\nuris = x\n",
            "[Comparison]\ntype = File\nuris = x\nnonsense\n",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
