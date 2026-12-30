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

//! Mercurial: comparison with the Python module

mod common;

use common::{assert_same, open, real_runner, states, Repo};
use oxymeld_vc::Plugin;

fn repo(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.sh(
        ".",
        r#"hg init r; cd r; mkdir -p dir other
        for f in same modified removed missing 'sp ace.txt' é mode dir/same dir/modified other/x \
            copied moved; do echo "$f" > "$f"; done
        ln -s same link
        printf 'syntax: glob\n*.o\nignored/\n' > .hgignore
        hg -q add; hg commit -m first"#,
    );
    repo
}

const CHANGES: &str = r#"echo 1 >> modified; echo 1 >> dir/modified; hg -q rm removed; rm missing
    echo 1 >> 'sp ace.txt'; echo 1 >> é; chmod +x mode; rm link; ln -s x link
    echo n > new; hg add new; echo u > unknown; mkdir ignored udir; echo i > ignored/i; echo o > x.o
    echo u > udir/u"#;

#[test]
fn working_tree_states() {
    let repo = repo("hg-states");
    repo.sh("r", CHANGES);
    let mut ops = vec![op!("refresh"), op!("walk"), op!("prefill"), op!("summary")];
    for file in ["modified", "removed", "missing", "sp ace.txt", "é", "new", "dir/same", "none"] {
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
        op!("valid", repo.path("r/dir")),
        op!("installed"),
        op!("get_vcs", repo.path("r/dir")),
        op!("actions", repo.path("r/same"), "7"),
    ]);
    assert_same(&repo, "hg", &repo.path("r"), &ops);
    let ops = [op!("refresh"), op!("walk"), op!("repo_file", repo.path("r/dir/modified"))];
    assert_same(&repo, "hg", &repo.path("r/dir"), &ops);
}

#[test]
fn invalid_repository() {
    let repo = Repo::new("hg-invalid");
    repo.sh(".", "mkdir -p r/.hg; echo nonsense > r/.hg/requires");
    let ops = [op!("valid", repo.path("r")), op!("refresh"), op!("walk")];
    assert_same(&repo, "hg", &repo.path("r"), &ops);
}

#[test]
fn actions() {
    let repo = repo("hg-actions");
    let [a, b] = ["r/same", "r/gone"].map(|f| repo.path(f));
    let mut ops = vec![op!("commit", "a message", &a, &b), op!("update"), op!("push")];
    for action in ["add", "remove", "revert", "resolve", "unstage"] {
        ops.push(op!(action, &a, &b));
        ops.push(op!(action));
    }
    assert_same(&repo, "hg", &repo.path("r/dir"), &ops);
}

#[test]
fn python_bugs() {
    let repo = repo("hg-bugs");
    let root = repo.path("r");
    // Whether Python shows "copied" as normal or unversioned is random, so there is no comparison.
    repo.sh(
        "r",
        "hg cp copied copied2; hg mv moved moved2; echo t > 'trail '; echo n > $'new\\nline'; \
         echo b > $'bad\\xff'",
    );
    let mut vc = open(Plugin::Mercurial, &root);
    vc.refresh_vc_state(None).unwrap();
    assert_eq!(
        states(&*vc),
        [
            "bad%ff None",
            "copied2 New",
            "moved Removed",
            "moved2 New",
            "new%0aline None",
            "trail%20 None"
        ]
    );
    let found = common::differences(&repo, "hg", &root, &[op!("refresh")]);
    assert!(found.len() == 1 && found[0].starts_with("-error CRASH"), "{found:?}");

    // States after a refresh of the root, seen from a sub-folder, and after a commit
    let mut vc = open(Plugin::Mercurial, &repo.path("r/dir"));
    repo.write("r/dir/modified", "changed");
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert_eq!(states(&*vc), ["modified Modified"]);
    vc.commit(&real_runner, &[], "x").unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert!(states(&*vc).is_empty());
    vc.remove(&real_runner, &[repo.path("r/dir/modified")]).unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert_eq!(states(&*vc), ["modified Removed"]);
    vc.revert(&real_runner, &[repo.path("r/dir/modified")]).unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert!(states(&*vc).is_empty());
}

#[test]
fn name_that_looks_like_an_option() {
    let repo = Repo::new("hg-dash");
    repo.sh(".", "hg init r; cd r; echo 1 > ./-dash; hg -q add; hg commit -m 1; echo 2 > ./-dash");
    let ops = [op!("refresh"), op!("walk"), op!("repo_file", repo.path("r/-dash"))];
    // Python gives the help text of hg.
    let found = common::differences(&repo, "hg", &repo.path("r"), &ops);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("-temp meld-tmp* 600 hg%20cat%20[OPTION]"));
    assert_eq!(found[1], "+temp meld-tmp* 600 1%0a");
}
