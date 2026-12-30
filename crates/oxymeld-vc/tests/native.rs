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

//! The Git back end with the names of files as this system has them.  The other tests compare with
//! the original, which is only possible on Linux.

use oxymeld_vc::{get_vcs, Action, Conflict, Plugin, State, Vc};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = env::temp_dir().join(format!("oxymeld native {}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    /// `name` has "/" also on Windows.
    fn path(&self, name: &str) -> PathBuf {
        name.split('/').fold(self.0.clone(), |path, part| path.join(part))
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str], succeeds: bool) {
        let options = ["user.name=Test", "user.email=test@example.com", "core.autocrlf=false"];
        let mut git = Command::new("git");
        git.args(options.iter().flat_map(|o| ["-c", o])).args(args).current_dir(&self.0);
        let output = git.output().unwrap();
        let text = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.success(), succeeds, "{args:?}: {text}");
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn content(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    fs::remove_file(path).unwrap();
    text
}

fn state(vc: &dyn Vc, path: &Path) -> State {
    vc.get_entry(path).state
}

#[test]
fn states_and_versions() {
    let folder = Folder::new();
    folder.git(&["init", "-q", "-b", "main"], true);
    folder.write(".gitignore", "*.o\n");
    folder.write("sub/deep er/a.txt", "one\n");
    folder.write("sub/ä 1.txt", "old\n");
    folder.write("sub/gone.txt", "gone\n");
    folder.write("same.txt", "same\n");
    folder.git(&["add", "."], true);
    folder.git(&["commit", "-qm", "first"], true);
    folder.write("sub/deep er/a.txt", "two\n");
    folder.write("sub/ä 1.txt", "new\n");
    folder.write("sub/new.txt", "new\n");
    folder.write("sub/x.o", "");
    fs::remove_file(folder.path("sub/gone.txt")).unwrap();

    // Both from the root and from a folder in it
    for location in [folder.0.clone(), folder.path("sub")] {
        assert!(get_vcs(&location).contains(&(Plugin::Git, true)));
        assert!(Plugin::Git.valid_repo(&location));
        let mut vc = Plugin::Git.open(&location).unwrap();
        assert_eq!(vc.root(), folder.0);
        vc.refresh_vc_state(None).unwrap();
        for (name, expected) in [
            ("sub/deep er/a.txt", State::Modified),
            ("sub/ä 1.txt", State::Modified),
            ("sub/gone.txt", State::Removed),
            ("sub/new.txt", State::None),
            ("sub/x.o", State::Ignored),
            ("same.txt", State::Normal),
        ] {
            assert_eq!(state(&*vc, &folder.path(name)), expected, "{name} from {location:?}");
        }
        let entries = vc.get_entries(&folder.path("sub")).unwrap();
        let mut names: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.state)).collect();
        names.sort();
        let expected = [
            ("deep er", State::Normal),
            ("gone.txt", State::Removed),
            ("new.txt", State::None),
            ("x.o", State::Ignored),
            ("ä 1.txt", State::Modified),
        ];
        assert_eq!(names, expected);

        let deep = folder.path("sub/deep er/a.txt");
        assert_eq!(content(&vc.get_path_for_repo_file(&deep, None).unwrap()), "one\n");
        let files = vc.get_files_to_commit(&[folder.path("sub")]).unwrap();
        let sub = Path::new("sub");
        let expected =
            [sub.join("deep er").join("a.txt"), sub.join("gone.txt"), sub.join("ä 1.txt")];
        assert_eq!(files, expected);

        // A single file
        folder.write("sub/deep er/a.txt", "one\n");
        vc.refresh_vc_state(Some(&deep)).unwrap();
        assert_eq!(state(&*vc, &deep), State::Normal);
        folder.write("sub/deep er/a.txt", "two\n");
    }
}

#[test]
fn conflicts() {
    let folder = Folder(env::temp_dir().join(format!("oxymeld conflict {}", std::process::id())));
    fs::create_dir_all(&folder.0).unwrap();
    folder.git(&["init", "-q", "-b", "main"], true);
    folder.write("d/f.txt", "base\n");
    folder.git(&["add", "."], true);
    folder.git(&["commit", "-qm", "base"], true);
    folder.git(&["switch", "-qc", "other"], true);
    folder.write("d/f.txt", "theirs\n");
    folder.git(&["commit", "-qam", "theirs"], true);
    folder.git(&["switch", "-q", "main"], true);
    folder.write("d/f.txt", "ours\n");
    folder.git(&["commit", "-qam", "ours"], true);
    folder.git(&["merge", "-q", "other"], false);

    let mut vc = Plugin::Git.open(&folder.path("d")).unwrap();
    vc.refresh_vc_state(None).unwrap();
    let file = folder.path("d/f.txt");
    assert_eq!(state(&*vc, &file), State::Conflict);
    let actions = vc.get_valid_actions(&[(file.clone(), State::Conflict)]);
    assert!(actions.contains(&Action::Resolve));
    for (side, expected) in [
        (Conflict::Local, "ours\n"),
        (Conflict::Base, "base\n"),
        (Conflict::Remote, "theirs\n"),
        (Conflict::Merged, "==== BASE ====\nbase\n==== BASE ====\n"),
    ] {
        let (path, is_temporary) = vc.get_path_for_conflict(&file, side).unwrap();
        assert!(is_temporary && path.extension().is_some_and(|e| e == "txt"));
        assert_eq!(content(&path), expected, "{side:?}");
    }
    assert!(vc.get_commit_message_prefill().is_some_and(|text| text.contains("Merge")));
}
