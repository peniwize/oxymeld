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

//! CVS: comparison with the Python module

mod common;

use common::{assert_fixed, assert_same, differences, open, real_runner, states, Repo};
use oxymeld_vc::Plugin;

fn repo(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.sh(
        ".",
        r#"mkdir root import; cvs -d "$PWD/root" init; cd import; mkdir -p dir/deep
        for f in same modified removed dir/same dir/modified dir/deep/x.tar.gz 'a: b' é; do
            echo "$f" > "$f"; done
        cvs -Q -d "$PWD/../root" import -m import r vendor release; cd ..
        cvs -Q -d "$PWD/root" checkout r; cd r
        echo 1 >> modified; echo 1 >> dir/modified; echo n > new; cvs -Q add new
        echo u > unknown; rm removed; cvs -Q remove removed
        # CVS does not notice a change in the second of the checkout.
        touch -d 2001-01-01 modified dir/modified"#,
    );
    repo
}

#[test]
fn working_tree_states() {
    let repo = repo("cvs-states");
    let mut ops = vec![op!("refresh"), op!("walk"), op!("prefill"), op!("summary")];
    for file in ["modified", "removed", "new", "unknown", "a: b", "é", "dir/deep/x.tar.gz"] {
        let path = repo.path("r").join(file);
        ops.push(op!("repo_file", &path));
        ops.push(op!("refresh", &path));
        ops.push(op!("entry", &path));
    }
    ops.extend([
        op!("repo_file", repo.path("r/modified"), "1"),
        op!("repo_file", repo.path("outside")),
        op!("conflict", repo.path("r/modified"), "1"),
        op!("to_commit", repo.path("r")),
        op!("valid", &repo.base),
        op!("installed"),
        op!("get_vcs", repo.path("r/dir")),
        op!("in_repo", repo.path("r/dir/deep/x.tar.gz")),
    ]);
    assert_same(&repo, "cvs", &repo.path("r"), &ops);
    let ops = [op!("refresh"), op!("walk"), op!("repo_file", repo.path("r/dir/modified"))];
    assert_same(&repo, "cvs", &repo.path("r/dir"), &ops);
}

#[test]
fn actions() {
    let repo = repo("cvs-actions");
    repo.sh("r", "mkdir -p x/y; echo 1 > x/y/z");
    let [a, b, c] = ["r/same", "r/gone", "r/x/y/z"].map(|f| repo.path(f));
    let mut ops = vec![op!("commit", "msg", &a), op!("update"), op!("push")];
    for action in ["add", "remove", "revert", "resolve", "unstage"] {
        ops.push(op!(action, &a, &b, &c, repo.path("r/x")));
        ops.push(op!(action));
    }
    assert_same(&repo, "cvs", &repo.path("r"), &ops);
}

#[test]
fn python_bugs() {
    let repo = repo("cvs-bugs");
    let root = repo.path("r");
    // CVS 1.11 has no "ls", with which Python tests the repository.
    if differences(&repo, "cvs", &root, &[op!("valid", &root)]).is_empty() {
        eprintln!("this CVS has the command \"ls\"");
    }
    assert!(Plugin::Cvs.valid_repo(&root));

    let mut vc = open(Plugin::Cvs, &root);
    vc.refresh_vc_state(None).unwrap();
    let expected = ["dir/modified Modified", "modified Modified", "new New", "unknown None"];
    assert_eq!(states(&*vc), expected);
    // Refreshing a sub-folder asks for files of the same name in the location.
    vc.refresh_vc_state(Some(&repo.path("r/dir"))).unwrap();
    assert_eq!(states(&*vc), expected);
    vc.commit(&real_runner, &[repo.path("r/dir")], "x").unwrap();
    vc.refresh_vc_state(Some(&repo.path("r/dir"))).unwrap();
    assert_eq!(states(&*vc), expected[1..]);

    // Names that start with "-", folders with names that end with "CVS"
    repo.sh("r", "mkdir myCVS; echo 1 > myCVS/f; echo 1 > ./-dash; echo 1 > $'bad\\xff'");
    vc.refresh_vc_state(None).unwrap();
    let expected = [
        "-dash None",
        "bad%ff None",
        "modified Modified",
        "myCVS/f None",
        "new New",
        "unknown None",
    ];
    assert_eq!(states(&*vc), expected);
}

#[test]
fn long_command_line() {
    let repo = repo("cvs-many");
    let long = "n".repeat(200);
    for i in 0..3000 {
        repo.write(format!("r/dir/{long}{i}"), "");
    }
    let mut vc = open(Plugin::Cvs, &repo.path("r"));
    vc.refresh_vc_state(None).unwrap();
    assert_eq!(states(&*vc).len(), 3004);
}

#[test]
fn single_file_after_a_change() {
    let repo = repo("cvs-single");
    let path = repo.path("r/modified");
    let ops = [op!("refresh"), op!("entry", &path)];
    assert_fixed(&repo, "cvs", &repo.path("r"), &ops, &[]);
}
