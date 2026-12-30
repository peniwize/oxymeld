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

//! Bazaar: comparison with the Python module

mod common;

use common::{assert_same, differences, open, states, Repo};
use oxymeld_vc::{Conflict, Plugin};

/// Upstream's `test/testbzr.sh`: the child branch has local changes and conflicts.
fn upstream(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.sh(
        ".",
        r#"bzr init -q bzrtest1; cd bzrtest1
        for f in normal renamed modified deleted exec conflict conflict2; do echo $f > $f.txt; done
        mkdir normal-dir renamed-dir modified-dir deleted-dir exec-dir
        echo subfile > renamed-dir/subfile
        bzr add -q *; bzr commit -q -m "Initial commit"; cd ..
        bzr branch -q bzrtest1 bzrtest2
        cd bzrtest1; echo "parent change" | tee -a conflict.txt >> conflict2.txt
        bzr commit -q -m "Parent change"
        cd ../bzrtest2; echo "child change" | tee -a conflict.txt >> conflict2.txt
        bzr commit -q -m "Child change"; bzr merge -q || true
        echo new > new.txt; mkdir new-dir; echo new-dir-file > new-dir/new-dir-file.txt
        bzr add -q ./new.txt; bzr add -q ./new-dir
        bzr rm -q deleted.txt; bzr rm -q deleted-dir
        bzr mv -q renamed.txt renamed-new.txt; bzr mv -q renamed-dir renamed-new-dir
        echo modified >> modified.txt; chmod +x exec.txt; chmod g-x exec-dir
        bzr mv -q conflict2.txt conflict2-moved.txt"#,
    );
    repo
}

#[test]
fn upstream_scenario() {
    let repo = upstream("bzr-upstream");
    let root = repo.path("bzrtest2");
    let mut ops = vec![op!("refresh"), op!("walk"), op!("prefill"), op!("summary")];
    for file in ["modified.txt", "deleted.txt", "renamed-new.txt", "new.txt", "normal.txt"] {
        ops.push(op!("repo_file", root.join(file)));
        ops.push(op!("entry", root.join(file)));
    }
    for side in ["0", "1", "2", "3"] {
        ops.push(op!("conflict", root.join("conflict.txt"), side));
        ops.push(op!("conflict", root.join("conflict2-moved.txt"), side));
    }
    ops.extend([
        op!("repo_file", root.join("conflict.txt"), "1"),
        op!("repo_file", repo.path("outside")),
        op!("conflict", repo.path("outside"), "1"),
        op!("to_commit", &root),
        op!("to_commit", root.join("new-dir"), root.join("normal.txt")),
        op!("valid", &root),
        op!("installed"),
        op!("get_vcs", root.join("new-dir")),
        op!("refresh", root.join("modified.txt")),
        op!("walk"),
    ]);
    // Python shows unversioned files as normal; here these are the files that bzr made for the
    // conflicts. Each is listed by both of the "walk" operations.
    let names = ["conflict", "conflict2"]
        .into_iter()
        .flat_map(|name| ["BASE", "OTHER", "THIS"].map(|side| format!("{name}.txt.{side}")));
    let mut python: Vec<String> = Vec::new();
    let mut fixed: Vec<String> = Vec::new();
    for name in names {
        let entry = format!("entry bzrtest2/{name} | {name}");
        python.push(format!("-{entry} | 2 | False |  |  | 01001"));
        fixed.push(format!("+{entry} | 1 | False |  | Unversioned | 00101"));
    }
    let once = [python, fixed].concat();
    assert_eq!(differences(&repo, "bzr", &root, &ops), [once.clone(), once].concat());
    let ops = [op!("refresh"), op!("walk"), op!("repo_file", root.join("renamed-new-dir/subfile"))];
    assert_same(&repo, "bzr", &root.join("renamed-new-dir"), &ops);
}

#[test]
fn actions() {
    let repo = Repo::new("bzr-actions");
    repo.sh(".", "bzr init -q r; cd r; echo a > a");
    let [a, b] = ["r/a", "r/gone"].map(|f| repo.path(f));
    let mut ops = vec![op!("update"), op!("push"), op!("unstage", &a)];
    for action in ["remove", "revert", "resolve"] {
        ops.push(op!(action, &a, &b));
        ops.push(op!(action));
    }
    assert_same(&repo, "bzr", &repo.path("r"), &ops);
    // Both fail in Python, because the command is a list inside of a list.
    let ops = [op!("add", &a, &b), op!("commit", "msg", &a)];
    let found = differences(&repo, "bzr", &repo.path("r"), &ops);
    assert_eq!(
        found,
        [
            "-error CRASH TypeError",
            "+run bzr --no-aliases --no-plugins add | r/a r/gone | True | r",
            "-error CRASH TypeError",
            "+run bzr --no-aliases --no-plugins commit -m msg |  | True | r",
        ]
    );
}

#[test]
fn python_bugs() {
    let repo = Repo::new("bzr-bugs");
    repo.sh(
        ".",
        r#"bzr init -q r; cd r; for f in a b kind at@ old 'sp ' f2/x f/y; do
        mkdir -p "$(dirname "$f")"; echo 1 > "$f"; done; ln -s a link; ln -s a gone
        bzr add -q; bzr commit -qm 1
        rm link gone; ln -s b link; ln -s a unknown; echo 2 >> at@; echo 2 >> 'sp '
        bzr mv -q old renamed; echo new > old; bzr add -q old; echo 2 >> f2/x; echo 2 >> f/y"#,
    );
    let root = repo.path("r");
    let mut vc = open(Plugin::Bazaar, &root);
    vc.refresh_vc_state(None).unwrap();
    let mut expected = vec![
        "at@ Modified",
        "f/y Modified",
        "f2/x Modified",
        "gone Removed",
        "link Modified",
        "old New",
        "renamed Renamed old ➡ renamed",
        "sp%20 Modified",
        "unknown None",
    ];
    assert_eq!(states(&*vc), expected);
    let files = vc.get_files_to_commit(&[root.join("f")]).unwrap();
    assert_eq!(files, [std::path::Path::new("f/y")]);
    // Python does not know the links, loses "old", and also commits "f2".
    let found = differences(&repo, "bzr", &root, &[op!("refresh"), op!("walk")]);
    assert!(found.iter().any(|l| l.starts_with("+entry r/link | link | 7")));

    // Python cannot refresh at all if a file has become a link.
    repo.sh("r", "rm kind; ln -s a kind");
    let found = differences(&repo, "bzr", &root, &[op!("refresh")]);
    assert_eq!(found, ["-error CRASH ValueError"]);
    vc.refresh_vc_state(None).unwrap();
    expected.insert(4, "kind Modified");
    assert_eq!(states(&*vc), expected);
    repo.sh("r", "bzr commit -qm 2");
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert_eq!(states(&*vc), ["unknown None"]);
    let missing = vc.get_path_for_conflict(&root.join("a"), Conflict::Base).unwrap();
    assert_eq!(missing, (root.join("a.BASE"), false));
}
