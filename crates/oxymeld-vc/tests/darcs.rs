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

//! Darcs: comparison with the Python module

mod common;

use common::{assert_fixed, assert_same, open, real_runner, states, Repo};
use oxymeld_vc::Plugin;

/// Upstream's `test/testdarcs.sh`, with some unusual names
fn upstream(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.sh(
        ".",
        r#"mkdir t1; cd t1; darcs init -q
        for f in normal renamed modified deleted conflict conflict2; do echo $f > $f.txt; done
        mkdir normal-dir renamed-dir modified-dir deleted-dir
        echo subfile > renamed-dir/subfile; echo 1 > 'sp ace.txt'; echo 1 > é
        darcs add -q -r *; darcs record -q -a -m "First patch"; cd ..
        darcs clone -q t1 t2
        cd t1; echo "parent change" | tee -a conflict.txt >> conflict2.txt
        darcs record -q -a -m "Parent change"
        cd ../t2; echo "child change" | tee -a conflict.txt >> conflict2.txt
        darcs record -q -a -m "Child change"; darcs pull -q -a --allow-conflicts
        echo new > new.txt; mkdir new-dir; echo new-dir-file > new-dir/new-dir-file.txt
        darcs add -q ./new.txt; darcs add -q ./new-dir
        darcs remove -q deleted.txt; darcs remove -q deleted-dir
        darcs move -q renamed.txt renamed-new.txt; darcs move -q renamed-dir renamed-new-dir
        echo modified >> modified.txt; echo 2 >> 'sp ace.txt'; echo 2 >> é
        darcs move -q ./conflict2.txt ./conflict2-moved.txt"#,
    );
    repo
}

#[test]
fn upstream_scenario() {
    let repo = upstream("darcs-upstream");
    let root = repo.path("t2");
    let mut ops = vec![op!("refresh"), op!("walk"), op!("prefill"), op!("summary")];
    for file in [
        "modified.txt",
        "deleted.txt",
        "renamed-new.txt",
        "conflict2-moved.txt",
        "sp ace.txt",
        "é",
        "new.txt",
        "renamed-new-dir/subfile",
    ] {
        ops.push(op!("repo_file", root.join(file)));
        ops.push(op!("entry", root.join(file)));
    }
    ops.extend([
        op!("repo_file", root.join("modified.txt"), "1"),
        op!("repo_file", repo.path("outside")),
        op!("conflict", root.join("conflict.txt"), "1"),
        op!("to_commit", &root),
        op!("valid", &repo.base),
        op!("get_vcs", root.join("new-dir")),
        op!("refresh", root.join("modified.txt")),
        op!("walk"),
    ]);
    assert_same(&repo, "darcs", &root, &ops);
}

#[test]
fn actions() {
    let repo = Repo::new("darcs-actions");
    repo.sh(".", "mkdir r; cd r; darcs init -q; echo a > a");
    let [a, b] = ["r/a", "r/gone"].map(|f| repo.path(f));
    let mut ops = vec![op!("commit", "msg", &a), op!("update"), op!("push")];
    for action in ["add", "remove", "revert", "resolve", "unstage"] {
        ops.push(op!(action, &a, &b));
        ops.push(op!(action));
    }
    assert_same(&repo, "darcs", &repo.path("r"), &ops);
}

#[test]
fn python_bugs() {
    let repo = upstream("darcs-bugs");
    let root = repo.path("t2");
    // Python never accepts an installed darcs.
    let expected = ["-installed False", "+installed True"];
    assert_fixed(&repo, "darcs", &root, &[op!("installed")], &expected);
    // Newer versions do not have the option with which Python tests the repository.
    assert!(Plugin::Darcs.valid_repo(&root));
    assert!(!Plugin::Darcs.valid_repo(&repo.base));
    // Files that do not exist any more are not shown.
    repo.sh("t2", "rm normal.txt");
    assert_fixed(
        &repo,
        "darcs",
        &root,
        &[op!("refresh"), op!("walk")],
        &["+entry t2/normal.txt | normal.txt | 10 | False |  | Removed | 10000"],
    );
    // Nothing is found from a sub-folder.
    assert_fixed(
        &repo,
        "darcs",
        &root.join("new-dir"),
        &[op!("refresh"), op!("walk")],
        &[
            "-entry t2/new-dir/new-dir-file.txt | new-dir-file.txt | 2 | False |  |  | 01001",
            "+entry t2/new-dir/new-dir-file.txt | new-dir-file.txt | 1 | False |  | Unversioned | 00101",
        ],
    );
    // Names with newlines and names that are not UTF-8
    repo.sh("t2", "echo 1 > $'new\\nline'; echo 1 > $'bad\\xff'");
    let found = common::differences(&repo, "darcs", &root, &[op!("refresh")]);
    assert!(found.len() == 1 && found[0].starts_with("-error CRASH"), "{found:?}");
    let mut vc = open(Plugin::Darcs, &root);
    vc.refresh_vc_state(None).unwrap();
    let all = states(&*vc);
    for state in ["bad%ff None", "new%0aline None"] {
        assert!(all.contains(&state.to_owned()), "{all:?}");
    }
    vc.commit(&real_runner, &[], "all").unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert_eq!(
        states(&*vc),
        [
            "bad%ff None",
            "deleted-dir None",
            "deleted.txt None",
            "new%0aline None",
            "new-dir/new-dir-file.txt None"
        ]
    );
}
