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

//! Subversion: comparison with the Python module

mod common;

use common::{assert_fixed, assert_same, open, real_runner, states, Repo};
use oxymeld_vc::Plugin;

/// Working copies "r" and "other" of one repository
fn repo(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.sh(
        ".",
        r#"svnadmin create repo; url="file://$PWD/repo"; svn -q checkout "$url" r; cd r; mkdir -p dir/deep other
        for f in same modified removed missing 'sp ace.txt' é 'a&b<"c' mode list dir/same \
            dir/modified dir/deep/x.tar.gz other/y conflict.txt; do echo "$f" > "$f"; done
        svn -q add --force .; svn -q commit -m first; svn -q update
        svn -q checkout "$url" ../other"#,
    );
    repo
}

#[test]
fn working_tree_states() {
    let repo = repo("svn-states");
    repo.sh("other", "echo x >> same; svn -q commit -m second");
    repo.sh(
        "r",
        r#"echo 1 >> modified; echo 1 >> dir/modified; svn -q rm removed; rm missing
        echo 1 >> 'sp ace.txt'; echo 1 >> é; echo 1 >> 'a&b<"c'; svn -q propset svn:executable x mode
        echo 1 >> list; svn -q changelist cl list; echo n > new; svn -q add new; echo u > unknown
        mkdir udir; echo u > udir/u; echo o > x.o; svn -q rm other; mkdir dir/new; svn -q add dir/new
        svn -q mv dir/same dir/moved; printf x > $'new\nline'"#,
    );
    let mut ops = vec![op!("refresh"), op!("walk"), op!("prefill"), op!("summary")];
    for file in [
        "modified",
        "removed",
        "missing",
        "sp ace.txt",
        "é",
        "a&b<\"c",
        "new",
        "unknown",
        "none",
        "dir/deep/x.tar.gz",
        "dir/moved",
    ] {
        let path = repo.path("r").join(file);
        ops.push(op!("repo_file", &path));
        ops.push(op!("refresh", &path));
        ops.push(op!("entry", &path));
    }
    ops.extend([
        op!("repo_file", repo.path("r/modified"), "1"),
        op!("repo_file", repo.path("outside")),
        op!("conflict", repo.path("r/modified"), "0"),
        op!("conflict", repo.path("r/modified"), "1"),
        op!("conflict", repo.path("outside"), "0"),
        op!("to_commit", repo.path("r")),
        op!("valid", repo.path("r")),
        op!("valid", repo.path("r/dir")),
        op!("valid", repo.path("r/udir")),
        op!("installed"),
        op!("get_vcs", repo.path("r/dir")),
    ]);
    assert_same(&repo, "svn", &repo.path("r"), &ops);
    let ops = [op!("refresh"), op!("walk"), op!("repo_file", repo.path("r/dir/modified"))];
    assert_same(&repo, "svn", &repo.path("r/dir"), &ops);
    // Other formats
    for format in ["8\n", "31\n", " 12 \n", "0\n"] {
        repo.write("r/.svn/format", format);
        assert_same(&repo, "svn", &repo.path("r"), &[op!("valid", repo.path("r"))]);
    }
}

#[test]
fn conflicts() {
    let repo = repo("svn-conflicts");
    // An update conflict
    repo.sh(
        "other",
        "for i in $(seq 9); do echo $i >> same; svn -q commit -m $i; done; \
         echo theirs >> conflict.txt; svn -q commit -m theirs",
    );
    repo.sh("r", "echo ours >> conflict.txt; svn -q update --accept postpone; ls conflict.txt.r11");
    let path = repo.path("r/conflict.txt");
    let ops = |path: &std::path::Path| {
        vec![
            op!("refresh"),
            op!("walk"),
            op!("conflict", path, "0"),
            op!("conflict", path, "1"),
            op!("repo_file", path),
        ]
    };
    assert_same(&repo, "svn", &repo.path("r"), &ops(&path));
    // Python takes the revisions in the order of the folder; ours is by number.
    let content = |side| {
        let vc = open(Plugin::Subversion, &repo.path("r"));
        let (file, is_temp) = vc.get_path_for_conflict(&path, side).unwrap();
        assert!(!is_temp);
        (
            file.file_name().unwrap().to_str().unwrap().to_owned(),
            std::fs::read_to_string(file).unwrap(),
        )
    };
    let text = |s: &str| s.to_owned();
    use oxymeld_vc::Conflict;
    assert_eq!(content(Conflict::Local), (text("conflict.txt.r1"), text("conflict.txt\n")));
    assert_eq!(
        content(Conflict::Remote),
        (text("conflict.txt.r11"), text("conflict.txt\ntheirs\n"))
    );
    repo.write("r/conflict.txt.rst", "");
    assert_eq!(content(Conflict::Remote).0, "conflict.txt.r11");

    // A merge conflict
    repo.sh(
        "other",
        r#"mkdir a; echo base > a/f.c; svn -q add a; svn -q commit -m 'add a'; svn -q update
        svn -q cp a b; svn -q commit -m 'copy'; echo ours > a/f.c; echo theirs > b/f.c
        svn -q commit -m both; svn -q update; cd a; svn -q merge --accept postpone "^/b" ."#,
    );
    let path = repo.path("other/a/f.c");
    let mut ops = ops(&path);
    ops.extend([
        op!("conflict", &path, "2"),
        op!("conflict", &path, "3"),
        op!("conflict", repo.path("other/same"), "2"),
    ]);
    assert_same(&repo, "svn", &repo.path("other"), &ops);
    let mut vc = open(Plugin::Subversion, &repo.path("other/a"));
    vc.resolve(&real_runner, std::slice::from_ref(&path)).unwrap();
    vc.refresh_vc_state(None).unwrap();
    assert_eq!(states(&*vc), ["f.c Modified Rev 14"]);
}

#[test]
fn actions() {
    let repo = repo("svn-actions");
    let [a, b, dir] = ["r/dir/same", "r/gone", "r/dir/deep"].map(|f| repo.path(f));
    let mut ops = vec![
        op!("commit", "a message", &a, &b),
        op!("update"),
        op!("push"),
        op!("actions", &a, "9"),
    ];
    for action in ["add", "remove", "revert", "resolve", "unstage"] {
        ops.push(op!(action, &a, &b, &dir));
        ops.push(op!(action, &dir));
        ops.push(op!(action));
    }
    assert_same(&repo, "svn", &repo.path("r/dir"), &ops);
}

#[test]
fn python_bugs() {
    let repo = repo("svn-bugs");
    let root = repo.path("r");
    // "@" separates a revision; "-" starts an option.
    repo.sh(
        "r",
        "echo 1 > i@2.png; echo 1 > ./-dash; svn -q add i@2.png@ ./-dash; svn -q commit -m 2",
    );
    let icon = repo.path("r/i@2.png");
    let ops = [op!("repo_file", &icon), op!("repo_file", repo.path("r/-dash"))];
    assert_fixed(
        &repo,
        "svn",
        &root,
        &ops,
        &[
            "-temp meld-tmp*.png 600",
            "+temp meld-tmp*.png 600 1%0a",
            "-temp meld-tmp* 600",
            "+temp meld-tmp* 600 1%0a",
        ],
    );
    let mut vc = open(Plugin::Subversion, &root);
    repo.write("r/i@2.png", "2").write("r/n@w", "1").write("r/d@r/f", "1");
    vc.refresh_vc_state(None).unwrap();
    let relevant = |vc: &dyn oxymeld_vc::Vc| states(vc);
    assert_eq!(relevant(&*vc), ["d@r None", "i@2.png Modified Rev 2", "n@w None"]);
    vc.add(&real_runner, &[repo.path("r/n@w"), repo.path("r/d@r")]).unwrap();
    vc.revert(&real_runner, std::slice::from_ref(&icon)).unwrap();
    // Python would still show "Modified" after this.
    vc.refresh_vc_state(Some(&icon)).unwrap();
    vc.refresh_vc_state(Some(&repo.path("r/d@r"))).unwrap();
    vc.refresh_vc_state(Some(&repo.path("r/n@w"))).unwrap();
    assert_eq!(relevant(&*vc), ["d@r New Rev -1", "d@r/f New Rev -1", "n@w New Rev -1"]);
    vc.commit(&real_runner, &[repo.path("r/n@w"), repo.path("r/d@r")], "x").unwrap();
    vc.remove(&real_runner, &[repo.path("r/n@w")]).unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert_eq!(relevant(&*vc), ["n@w Removed Rev 3"]);

    // The states before such a name are used; Python has none at all.
    repo.sh("r", r"printf 1 > $'zz\x01'");
    let found = common::differences(&repo, "svn", &root, &[op!("refresh")]);
    assert_eq!(found, ["-error CRASH ParseError"]);
    vc.refresh_vc_state(None).unwrap();
    assert_eq!(relevant(&*vc), ["n@w Removed Rev 3", "zz%01 None"]);
    repo.sh("r", r"printf 1 > $'dir/\xff'");
    vc.refresh_vc_state(None).unwrap();
}
