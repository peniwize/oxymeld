// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2011-2013, 2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/svn.py` of Meld 3.24.1.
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
//
// The texts of the other licences, which apply to the parts taken over, are in the folder LICENSES.

//! Subversion

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use oxymeld_core::i18n::tr;

use crate::process::{self, argv};
use crate::{file_arg, ospath, Conflict, Core, Plugin, Result, Runner, State, Vc, VcError};

#[derive(Clone)]
pub struct Subversion(Core);

impl Subversion {
    pub fn new(path: &Path) -> Result<Self> {
        Plugin::Subversion.new_core(path).map(Subversion)
    }

    fn conflict_error(&self, path: &Path, error: &str) -> VcError {
        VcError::InvalidPath { vc: self.name(), path: path.to_owned(), error: error.into() }
    }
}

/// Does the working copy that contains `path` have the format of Subversion 1.7 or later?
pub(crate) fn is_supported(path: &Path) -> bool {
    let Some(root) = Plugin::Subversion.is_in_repo(path).0 else {
        return false;
    };
    let vc_dir = root.join(Plugin::Subversion.vc_dir());
    // Trust the format file, then the entries file.
    let version = ["format", "entries"]
        .into_iter()
        .map(|name| vc_dir.join(name))
        .find(|file| file.exists())
        .and_then(|file| std::fs::read(file).ok())
        .and_then(|content| {
            let line = content.split(|&c| c == b'\n').next()?.to_vec();
            String::from_utf8(line).ok()?.trim().parse::<i64>().ok()
        });
    match version {
        None | Some(0) => vc_dir.join("wc.db").exists(),
        Some(version) => version >= 12,
    }
}

/// Protect a path that contains "@" from being split into a path and a "peg" revision
///
/// Python bug: commands for such files (e.g. `icon@2x.png`) fail.
fn peg_safe(mut path: OsString) -> OsString {
    if path.as_bytes().contains(&b'@') {
        path.push("@");
    }
    path
}

fn peg_safe_files(files: &[PathBuf]) -> Vec<PathBuf> {
    files.iter().map(|f| peg_safe(f.clone().into_os_string()).into()).collect()
}

fn state_of(item: &[u8]) -> State {
    match item {
        b"added" => State::New,
        b"normal" => State::Normal,
        b"missing" => State::Missing,
        b"ignored" => State::Ignored,
        b"modified" => State::Modified,
        b"deleted" => State::Removed,
        b"conflicted" => State::Conflict,
        // "unversioned", and all that Meld does not know
        _ => State::None,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Status {
    path: Vec<u8>,
    item: Vec<u8>,
    revision: Option<Vec<u8>>,
}

fn unescape(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.iter().position(|&c| c == b'&') {
        out.extend_from_slice(&rest[..start]);
        rest = &rest[start..];
        let decoded = rest.iter().position(|&c| c == b';').and_then(|end| {
            let c = match std::str::from_utf8(&rest[1..end]).ok()? {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                name => {
                    let number = name.strip_prefix('#')?;
                    char::from_u32(match number.strip_prefix('x') {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    })?
                }
            };
            Some((c, end + 1))
        });
        let (c, len) = decoded.unwrap_or(('&', 1));
        out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        rest = &rest[len..];
    }
    out.extend_from_slice(rest);
    out
}

/// Read the output of `svn status --xml`
///
/// This reads just what svn writes. In contrast to an XML parser, it accepts output that is cut
/// off. Python bug: svn stops at a file name that is not UTF-8, and then the whole refresh fails,
/// as it does for a name with a control character.
fn parse_status(xml: &[u8]) -> Vec<Status> {
    let mut result = Vec::new();
    let mut path = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.iter().position(|&c| c == b'<') {
        rest = &rest[start + 1..];
        let is_delimiter = |c: &u8| c.is_ascii_whitespace() || matches!(c, b'>' | b'/');
        let name_end = rest.iter().position(is_delimiter).unwrap_or(rest.len());
        let name = &rest[..name_end];
        rest = &rest[name_end..];
        if name != b"entry" && name != b"wc-status" {
            continue;
        }
        // Attributes: name="value" ... >
        let mut attributes: Vec<(&[u8], Vec<u8>)> = Vec::new();
        loop {
            rest = rest.trim_ascii_start();
            let Some(equals) = rest.iter().position(|c| matches!(c, b'=' | b'>')) else {
                return result;
            };
            if rest[equals] == b'>' {
                break;
            }
            let key = rest[..equals].trim_ascii();
            rest = rest[equals + 1..].trim_ascii_start();
            let Some((&quote, value)) = rest.split_first() else {
                return result;
            };
            let Some(end) = value.iter().position(|&c| c == quote) else {
                return result;
            };
            attributes.push((key, unescape(&value[..end])));
            rest = &value[end + 1..];
        }
        let mut take = |key: &str| {
            let i = attributes.iter().position(|(k, _)| *k == key.as_bytes())?;
            Some(attributes.swap_remove(i).1)
        };
        if name == b"entry" {
            path = take("path").unwrap_or_default();
        } else if let Some(item) = take("item") {
            if !path.is_empty() && !item.is_empty() {
                result.push(Status { path: path.clone(), item, revision: take("revision") });
            }
        }
    }
    result
}

/// Files `<path>.r<revision>`, ordered by revision
///
/// Python bug: a glob pattern is made from the path without escaping its special characters,
/// matches other files (e.g. `a.rst` for `a`), and gives its results in no defined order, so the
/// lower and the higher revision can be confused.
fn revision_files(path: &OsStr, infix: &str) -> Vec<PathBuf> {
    let (folder, name) = ospath::split(path);
    let mut prefix = name.into_vec();
    prefix.extend_from_slice(infix.as_bytes());
    prefix.extend_from_slice(b".r");
    let mut found: Vec<(u64, OsString)> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|item| {
            let name = item.file_name();
            let rest = name.as_bytes().strip_prefix(&prefix[..])?;
            let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
            let revision = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
            Some((revision, name))
        })
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, name)| ospath::join(&folder, &name).into()).collect()
}

impl Vc for Subversion {
    fn plugin(&self) -> Plugin {
        Plugin::Subversion
    }
    fn boxed_clone(&self) -> Box<dyn Vc> {
        Box::new(self.clone())
    }
    fn core(&self) -> &Core {
        &self.0
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.0
    }

    fn commit(&self, runner: &Runner, files: &[PathBuf], message: &str) -> Result<()> {
        let command = argv!["svn", "commit", "-m", message];
        runner(&command, &peg_safe_files(files), true, self.root());
        Ok(())
    }
    fn update(&self, runner: &Runner) -> Result<()> {
        runner(&argv!["svn", "update"], &[], true, self.root());
        Ok(())
    }
    fn add(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        // Subversion before 1.7 needs to add folders from their immediate parent.
        let command = argv!["svn", "add"];
        for path in files.iter().filter(|f| f.is_dir()) {
            let parent = ospath::dirname(path.as_os_str());
            let path = peg_safe_files(std::slice::from_ref(path));
            runner(&command, &path, true, Path::new(&parent));
        }
        let files: Vec<PathBuf> = files.iter().filter(|f| f.is_file()).cloned().collect();
        if !files.is_empty() {
            runner(&command, &peg_safe_files(&files), true, self.location());
        }
        Ok(())
    }
    fn remove(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        let command = argv!["svn", "rm", "--force"];
        runner(&command, &peg_safe_files(files), true, self.root());
        Ok(())
    }
    fn revert(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        let command = argv!["svn", "revert"];
        runner(&command, &peg_safe_files(files), true, self.root());
        Ok(())
    }
    fn resolve(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        let command = argv!["svn", "resolve", "--accept=working"];
        runner(&command, &peg_safe_files(files), true, self.root());
        Ok(())
    }

    fn get_path_for_repo_file(&self, path: &Path, commit: Option<&str>) -> Result<PathBuf> {
        if commit.is_some() {
            return Err(VcError::NotImplemented);
        }
        let path = self.0.repo_relative(self.plugin(), path)?;
        let suffix = ospath::extension(&path);
        let args = argv!["svn", "cat", "-r", "BASE", file_arg(peg_safe(path))];
        let root = self.root().as_os_str();
        Ok(process::call_temp_output(&args, root, "", &suffix)?)
    }

    /// Subversion has two types of conflicts, each with files next to the conflicted one:
    /// a merge conflict has `.merge-left.r*`, `.working` and `.merge-right.r*`; an update
    /// conflict has `.r*` (lower), `.mine` and `.r*` (higher).
    ///
    /// These are the local, base and remote file respectively. This assignment is Python's: the
    /// user's own version would be better described as local, and the first one as base.
    fn get_path_for_conflict(&self, path: &Path, conflict: Conflict) -> Result<(PathBuf, bool)> {
        self.0.repo_relative(self.plugin(), path)?;
        if conflict == Conflict::Merged {
            return Ok((path.to_owned(), false));
        }

        let sibling = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            ospath::lexists(&name).then(|| PathBuf::from(name))
        };
        let (base, is_merge) = match (sibling(".working"), sibling(".mine")) {
            (Some(working), _) => (working, true),
            (None, Some(mine)) => (mine, false),
            (None, None) => {
                return Err(self.conflict_error(path, "No known conflict type found"));
            }
        };
        let revisions = |infix| revision_files(path.as_os_str(), infix);
        let file = match (conflict, is_merge) {
            (Conflict::Local, true) => revisions(".merge-left").into_iter().next(),
            (Conflict::Local, false) => revisions("").into_iter().next(),
            (Conflict::Remote, true) => revisions(".merge-right").into_iter().next(),
            (Conflict::Remote, false) => revisions("").pop(),
            _ => Some(base),
        };
        match file {
            Some(file) => Ok((file, false)),
            None => Err(self.conflict_error(path, "Conflict file does not exist")),
        }
    }

    fn update_states(&mut self, path: &OsStr) -> Result<()> {
        // The XML output is always UTF-8.
        let args = argv!["svn", "status", "-v", "--xml", peg_safe(path.to_owned())];
        let output = process::output(&args, Some(self.0.cwd()))?;
        let revision_label = tr("Rev %s");

        self.0.forget(&self.0.absolute(path));
        for status in parse_status(&output) {
            let path = self.0.absolute(&OsString::from_vec(status.path));
            let label = status.revision.map_or(String::new(), |revision| {
                revision_label.replace("%s", &String::from_utf8_lossy(&revision))
            });
            self.0.options.insert(path.clone(), label);
            self.0.set_state(path, state_of(&status.item));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_xml() {
        let xml = b"<?xml version=\"1.0\"?><status><target\n   path=\".\">\n<entry\n   path=\"a&amp;b&lt;&quot;&#10;&#x41;>\">\n\
            <wc-status\n props=\"none\" item=\"normal\"\n   revision=\"3\">\n<commit revision=\"1\"></commit></wc-status></entry>\
            <entry path=\"\"><wc-status item=\"added\"/></entry><entry path='u'><wc-status item='unversioned'/></entry>";
        let status = parse_status(xml);
        assert_eq!(status.len(), 2);
        assert_eq!(status[0].path, b"a&b<\"\nA>");
        assert_eq!(status[0].item, b"normal");
        assert_eq!(status[0].revision.as_deref(), Some(&b"3"[..]));
        assert_eq!(status[1].path, b"u");
        assert_eq!(status[1].revision, None);
        // Any truncation must be harmless.
        for end in 0..xml.len() {
            assert!(parse_status(&xml[..end]).len() <= 2);
        }
    }
}
