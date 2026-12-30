// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2005 Aaron Bentley <aaron.bentley@utoronto.ca>
// SPDX-FileCopyrightText: 2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/bzr.py` of Meld 3.24.1.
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

//! Bazaar (or Breezy, which provides the same command)

use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use oxymeld_core::platform::{bytes, from_bytes};

use crate::process::{self, argv};
use crate::{file_arg, ospath, split_records, Conflict, Core, Plugin, Result, Runner, State, Vc};

#[derive(Clone)]
pub struct Bazaar {
    core: Core,
    /// Old paths of renamed files by new path
    old_names: HashMap<OsString, OsString>,
}

/// `bzr --no-aliases --no-plugins <args> <files>`
///
/// Python bug: "add" and "commit" have a list inside of the list, so that these commands raise an
/// error and never run.
fn bzr(args: &[&str], files: &[PathBuf]) -> Vec<OsString> {
    let mut command = argv!["bzr", "--no-aliases", "--no-plugins"];
    command.extend(args.iter().map(OsString::from));
    command.extend(files.iter().map(|f| f.clone().into_os_string()));
    command
}

/// Does a line start with three valid status columns?
///
/// The ranges look odd because Python makes a character class of the known characters, in which
/// "+-R" is a range (which includes "?", "C" and "P").
fn is_status_line(line: &[u8]) -> bool {
    match line {
        [first, second, third, ..] => {
            matches!(first, b' ' | b'+'..=b'R' | b'X')
                && matches!(second, b' ' | b'N' | b'D' | b'K' | b'M')
                && matches!(third, b' ' | b'*' | b'/' | b'@')
        }
        _ => false,
    }
}

/// Split at the last " => "
fn split_rename(name: &[u8]) -> Option<(&[u8], &[u8])> {
    const ARROW: &[u8] = b" => ";
    let at = name.windows(ARROW.len()).rposition(|w| w == ARROW)?;
    Some((&name[..at], &name[at + ARROW.len()..]))
}

/// The remark in `=== modified file 'name' (properties changed: -x to +x)`
fn property_change(line: &[u8]) -> Option<String> {
    let rest = line.strip_prefix(b"=== modified file '")?;
    let rest = rest.strip_suffix(b"\n").unwrap_or(rest);
    let at = rest.windows(2).rposition(|w| w == b"' ")?;
    Some(String::from_utf8_lossy(&rest[at + 2..]).into_owned())
}

/// Remove the "@" that bzr appends to the names of symbolic links
///
/// Python bug: the mark is taken for a part of the name, so the states of links are never shown.
fn strip_link_mark(path: OsString) -> OsString {
    let Some(stripped) = bytes(&path).strip_suffix(b"@") else {
        return path;
    };
    let stripped = from_bytes(stripped);
    // "@" can also be a part of the name; only the file system can tell.  For something deleted,
    // it is taken for the mark.
    if Path::new(&stripped).is_symlink() || !ospath::lexists(&path) {
        return stripped.to_owned();
    }
    path
}

impl Bazaar {
    pub fn new(path: &Path) -> Result<Self> {
        Ok(Bazaar { core: Plugin::Bazaar.new_core(path)?, old_names: HashMap::new() })
    }
}

impl Vc for Bazaar {
    fn plugin(&self) -> Plugin {
        Plugin::Bazaar
    }
    fn boxed_clone(&self) -> Box<dyn Vc> {
        Box::new(self.clone())
    }
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    // Apart from "add", the files are a part of the command itself or are not used, as in Python.
    fn add(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&bzr(&["add"], &[]), files, true, self.root());
        Ok(())
    }
    fn commit(&self, runner: &Runner, _files: &[PathBuf], message: &str) -> Result<()> {
        let command = bzr(&["commit", "-m", message], &[]);
        runner(&command, &[], true, self.root());
        Ok(())
    }
    fn revert(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&bzr(&["revert"], files), &[], true, self.root());
        Ok(())
    }
    fn push(&self, runner: &Runner) -> Result<()> {
        runner(&bzr(&["push"], &[]), &[], true, self.root());
        Ok(())
    }
    fn update(&self, runner: &Runner) -> Result<()> {
        runner(&bzr(&["pull"], &[]), &[], true, self.root());
        Ok(())
    }
    fn resolve(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&bzr(&["resolve"], files), &[], true, self.root());
        Ok(())
    }
    fn remove(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&bzr(&["rm"], files), &[], true, self.root());
        Ok(())
    }

    fn get_files_to_commit(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let root = self.root().as_os_str();
        let mut files = Vec::new();
        for folder in paths {
            let folder = folder.as_os_str();
            if !ospath::isdir(folder) {
                files.push(ospath::relpath(folder, root));
                continue;
            }
            let changed = self.core.states.iter().filter(|(path, state)| {
                // Python bug: "folder" also includes the files of "folder2".
                ospath::is_under(path, folder)
                    && matches!(
                        state,
                        State::Modified | State::Renamed | State::New | State::Removed
                    )
            });
            files.extend(changed.map(|(path, _)| ospath::relpath(path, root)));
        }
        files.sort_unstable();
        files.dedup();
        Ok(files.into_iter().map(PathBuf::from).collect())
    }

    fn get_path_for_repo_file(&self, path: &Path, commit: Option<&str>) -> Result<PathBuf> {
        let path = self.core.repo_relative(self.plugin(), path)?;
        let suffix = ospath::extension(&path);
        let mut args = argv!["bzr", "cat", file_arg(path)];
        if let Some(commit) = commit.filter(|c| !c.is_empty()) {
            args.push(format!("-r{commit}").into());
        }
        let root = self.root().as_os_str();
        Ok(process::call_temp_output(&args, root, "", &suffix)?)
    }

    fn get_path_for_conflict(&self, path: &Path, conflict: Conflict) -> Result<(PathBuf, bool)> {
        let mut path = path.as_os_str().to_owned();
        if conflict != Conflict::Merged {
            if let Some(old) = self.old_names.get(&path) {
                path.clone_from(old);
            }
        }
        self.core.repo_relative(self.plugin(), Path::new(&path))?;
        path.push(match conflict {
            Conflict::Base => ".BASE",
            Conflict::Remote => ".OTHER",
            Conflict::Local => ".THIS",
            Conflict::Merged => "",
        });
        // These files are bzr's own.
        Ok((path.into(), false))
    }

    /// This always covers the whole branch that contains the path.
    fn update_states(&mut self, path: &OsStr) -> Result<()> {
        let args = bzr(&["root"], &[PathBuf::from(path)]);
        let mut branch_root = process::output(&args, Some(self.core.cwd()))?;
        while branch_root.ends_with(b"\n") {
            branch_root.pop();
        }
        // On Windows it has "/" here.
        let branch_root = ospath::native(from_bytes(branch_root));
        let args = bzr(&["status", "-S", "--no-pending"], &[PathBuf::from(&branch_root)]);
        let output = process::output(&args, None)?;

        let mut states: HashMap<OsString, BTreeSet<State>> = HashMap::new();
        let mut remarks: HashMap<OsString, Vec<String>> = HashMap::new();
        let mut removed = Vec::new();
        // Old and new paths, in the order of the output
        let mut renames: Vec<(OsString, OsString)> = Vec::new();
        for record in split_records(&output, is_status_line) {
            if !is_status_line(&record) {
                continue;
            }
            let mut name = record.get(4..).unwrap_or_default();
            let mut found = BTreeSet::new();
            match record[0] {
                b'R' => found.insert(State::Renamed),
                b'?' => found.insert(State::None),
                b'C' => found.insert(State::Conflict),
                _ => false,
            };
            found.insert(match record[1] {
                b'N' => State::New,
                b'D' => State::Removed,
                b'M' => State::Modified,
                // Python bug: a change of the kind (e.g. from file to link) gives no state at
                // all, which is an error that stops the refresh.
                b'K' => State::Modified,
                // Python bug: this counts as the normal state also for unknown files, and is
                // then used because it is greater than the state for unversioned files.
                _ if record[0] == b'?' => State::None,
                _ => State::Normal,
            });
            let has_property_change = record[2] != b' ';
            if has_property_change {
                found.insert(State::Modified);
            }

            // A file can be listed twice, if it has a conflict and was renamed.
            let is_conflict = found.contains(&State::Conflict);
            if is_conflict {
                const TEXT: &[u8] = b"conflict in ";
                if let Some(at) = name.windows(TEXT.len()).position(|w| w == TEXT) {
                    name = &name[at + TEXT.len()..];
                }
            }
            let mut messages = Vec::new();
            let mut old_name = None;
            if record[0] == b'R' || record[1] == b'K' {
                if let Some((old, new)) = split_rename(name) {
                    name = new;
                    if record[0] == b'R' {
                        messages.push(format!(
                            "{} ➡ {}",
                            String::from_utf8_lossy(old),
                            String::from_utf8_lossy(new)
                        ));
                        old_name = Some(old);
                    }
                }
            }

            let absolute = |name: &[u8]| {
                let name = name.strip_suffix(b"/").unwrap_or(name);
                ospath::join(&branch_root, &ospath::native(from_bytes(name)))
            };
            let mut path = absolute(name);
            let marked = path.len();
            if !is_conflict {
                path = strip_link_mark(path);
            }
            if let Some(old) = old_name {
                let mut old = absolute(old);
                if path.len() < marked && bytes(&old).ends_with(b"@") {
                    old = from_bytes(&bytes(&old)[..old.len() - 1]);
                }
                renames.push((old, path.clone()));
            }
            if has_property_change {
                let line = process::first_line(&argv!["bzr", "diff", &path])?;
                messages.extend(property_change(&line));
            }
            if record[1] == b'D' {
                removed.push(path.clone());
            }
            states.entry(path.clone()).or_default().extend(found);
            remarks.entry(path).or_default().extend(messages);
        }

        self.old_names.clear();
        for (old, new) in renames {
            // A conflict is listed with the old name.
            // Python bug: this is done for all states, so that a new file which has the old name
            // of another one is not shown as new.
            if states.get(&old).is_some_and(|s| s.contains(&State::Conflict)) {
                let moved = states.remove(&old).unwrap_or_default();
                states.entry(new.clone()).or_default().extend(moved);
                let moved = remarks.remove(&old).unwrap_or_default();
                remarks.entry(new.clone()).or_default().extend(moved);
            }
            self.old_names.insert(new, old);
        }

        self.core.forget(&branch_root);
        for path in removed {
            self.core.set_state(path, State::Removed);
        }
        for (path, found) in states {
            if let Some(&state) = found.last() {
                self.core.states.insert(path, state);
            }
        }
        for (path, remarks) in remarks {
            self.core.options.insert(path, remarks.join(","));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing() {
        assert!(is_status_line(b"R   a => b"));
        assert!(is_status_line(b"-D  a"));
        assert!(is_status_line(b" M* a"));
        assert!(!is_status_line(b"working tree is out of date"));
        assert!(!is_status_line(b"R"));
        assert_eq!(split_rename(b"a => b => c"), Some((&b"a => b"[..], &b"c"[..])));
        assert_eq!(split_rename(b"a"), None);
        assert_eq!(
            property_change(b"=== modified file 'it's' (properties changed: -x to +x)\n"),
            Some("(properties changed: -x to +x)".into())
        );
        assert_eq!(property_change(b""), None);
    }
}
