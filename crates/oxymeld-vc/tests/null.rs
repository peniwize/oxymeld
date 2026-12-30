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

//! Folders without version control, and what the back ends have in common

mod common;

use common::{assert_same, Repo};
use oxymeld_vc::{Plugin, VcError};

#[test]
fn null() {
    let repo = Repo::new("null");
    repo.write("r/a.txt", "text\r\n").write("r/d/b", b"\xff\0");
    repo.sh("r", "ln -s a.txt link; ln -s d dlink; ln -s none broken; touch $'bad\\xff'");
    let a = repo.path("r/a.txt");
    let mut ops = vec![
        op!("refresh"),
        op!("refresh", &a),
        op!("walk"),
        op!("repo_file", &a),
        op!("repo_file", repo.path("r/d/b")),
        op!("entry", &a),
        op!("entry", repo.path("r/none")),
        op!("conflict", &a, "1"),
        op!("to_commit", &a),
        op!("summary"),
        op!("prefill"),
        op!("commit", "m", &a),
        op!("update"),
        op!("push"),
        op!("actions", &a, "2"),
        op!("get_vcs", repo.path("r")),
        op!("get_vcs", "none"),
        op!("in_repo", repo.path("r/d/b")),
    ];
    for action in ["add", "remove", "revert", "resolve", "unstage"] {
        ops.push(op!(action, &a));
    }
    for location in ["r", "r/a.txt", "r/none"] {
        assert_same(&repo, "null", &repo.path(location), &ops);
    }
    let vc = Plugin::Null.open(&repo.path("r")).unwrap();
    let error = vc.get_path_for_repo_file(&repo.path("r/none"), None);
    assert!(matches!(error, Err(VcError::Io(_))));
}

#[test]
fn not_in_a_repository() {
    let repo = Repo::new("nothing");
    repo.sh(".", "mkdir -p r/.git r/.hg r/.bzr r/.svn r/_darcs r/CVS r/sub; touch r/f");
    for name in ["git", "hg", "bzr", "svn", "darcs", "cvs"] {
        assert_same(&repo, name, &repo.base, &[]);
        for location in ["r", "r/sub", "r/f"] {
            let ops = [op!("get_vcs", repo.path(location))];
            assert_same(&repo, name, &repo.path(location), &ops);
        }
    }
}

/// Values of the path functions compared with Python's
#[test]
fn path_functions() {
    use oxymeld_vc::ospath;
    use std::ffi::OsStr;
    let repo = Repo::new("paths");
    let paths = [
        "",
        "/",
        "//",
        "///",
        "a",
        "/a",
        "//a",
        "///a",
        "a/",
        "/a/",
        "a//b",
        "/a/b/",
        "/a//b//",
        ".",
        "..",
        "./",
        "../a",
        "/..",
        "/../a",
        "a/..",
        "a/../..",
        "/a/./b/../c",
        ".a",
        "a.b",
        "a.b/",
        "a.b/c",
        ".a.b",
        "..a",
        "...",
        "a.",
        "a.tar.gz",
        "/x/.a",
        "/x/..b.c",
        "//a/../b",
        "é/ü.ö",
    ];
    let mut ours = String::new();
    for a in paths {
        let p = OsStr::new(a);
        let mut show = |value: std::ffi::OsString| {
            ours.push_str(value.to_str().unwrap());
            ours.push('\n');
        };
        show(ospath::dirname(p));
        show(ospath::basename(p));
        show(ospath::extension(p));
        show(ospath::normpath(p));
        show(ospath::abspath(p));
        for b in paths {
            show(ospath::join(p, OsStr::new(b)));
            if !a.is_empty() && !b.is_empty() {
                show(ospath::relpath(p, OsStr::new(b)));
            }
        }
    }
    repo.write("paths", paths.join("\n"));
    let script = "
import os.path as p, sys
paths = open(sys.argv[1]).read().split('\\n')
for a in paths:
    print(p.dirname(a), p.basename(a), p.splitext(a)[1], p.normpath(a), p.abspath(a), sep='\\n')
    for b in paths:
        print(p.join(a, b))
        if a and b:
            print(p.relpath(a, b))
";
    let output = std::process::Command::new("python3")
        .args(["-c", script])
        .arg(repo.path("paths"))
        .output()
        .unwrap();
    let expected = String::from_utf8(output.stdout).unwrap();
    for (i, (ours, python)) in ours.lines().zip(expected.lines()).enumerate() {
        assert_eq!(ours, python, "line {i}");
    }
    assert_eq!(ours, expected);
}
