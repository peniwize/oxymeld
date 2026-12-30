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

//! Git: comparison with the Python module

mod common;

use std::os::unix::ffi::OsStrExt;

use common::{assert_fixed, assert_same, open, quote, real_runner, states, Repo};
use oxymeld_vc::{Plugin, State};

/// A repository "r" with one commit
fn repo(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.sh(
        ".",
        r#"git init -q -b main r; cd r
        mkdir -p dir/deep other
        for f in same modified staged both deleted removed uncached mode kept.txt \
            dir/same dir/modified dir/deep/x.tar.gz other/y .hidden; do
            echo "$f" > "$f"
        done
        echo '*.o' > .gitignore; echo 'ignored/' >> .gitignore
        ln -s same link; ln -s dir dirlink; ln -s same totype
        git add -A; git commit -qm first"#,
    );
    repo
}

/// Operations that look at everything
fn look(repo: &Repo, files: &[&str]) -> Vec<String> {
    let mut ops = vec![op!("refresh"), op!("walk"), op!("prefill"), op!("summary")];
    for file in files {
        ops.push(op!("entry", repo.path(file)));
        ops.push(op!("repo_file", repo.path(file)));
    }
    ops
}

#[test]
fn working_tree_states() {
    let repo = repo("states");
    repo.sh(
        "r",
        r#"echo more >> modified; echo more >> dir/modified
        echo more >> staged; git add staged
        echo more >> both; git add both; echo again >> both
        rm deleted; git rm -q removed; chmod +x mode
        echo new > added; git add added; echo new > dir/added; git add dir/added; echo x >> dir/added
        git mv kept.txt renamed.txt
        echo u > unknown; mkdir newdir; echo u > newdir/u; mkdir empty
        echo o > x.o; mkdir ignored; echo i > ignored/i; echo o > dir/z.o
        rm link; ln -s modified link; rm totype; echo file > totype; rm dirlink"#,
    );
    let mut ops = look(
        &repo,
        &[
            "r/modified",
            "r/staged",
            "r/both",
            "r/deleted",
            "r/removed",
            "r/added",
            "r/unknown",
            "r/kept.txt",
            "r/renamed.txt",
            "r/dir/deep/x.tar.gz",
            "r/link",
            "r/.hidden",
            "r/dir",
            "r/none",
            "r/dir/",
            "r",
            "r/ignored/i",
        ],
    );
    ops.extend([
        op!("repo_file", repo.path("r/modified"), "HEAD"),
        op!("repo_file", repo.path("elsewhere")),
        op!("conflict", repo.path("elsewhere"), "1"),
        op!("conflict", repo.path("r/modified"), "2"),
        op!("to_commit", repo.path("r")),
        op!("to_commit", repo.path("r/dir")),
        op!("to_commit", repo.path("r/same"), repo.path("r/deleted"), repo.path("r/dir")),
        op!("to_commit"),
        op!("valid", repo.path("r")),
        op!("valid", repo.path("r/dir")),
        op!("valid", &repo.base),
        op!("installed"),
        op!("get_vcs", repo.path("r/dir")),
        op!("get_vcs", repo.path("r/dir/same")),
        op!("in_repo", repo.path("r/dir/same")),
        op!("in_repo", repo.path("r/dir/gone/x")),
        op!("in_repo", repo.path("r/")),
        op!("in_repo", "relative"),
        op!("in_repo", "/"),
    ]);
    assert_same(&repo, "git", &repo.path("r"), &ops);
    // A sub-folder, a file in it, a path with a slash at the end, and through a link
    let ops = look(&repo, &["r/dir/modified", "r/modified"]);
    for location in ["r/dir", "r/dir/modified", "r/dir/", "r/dir/deep", "r/other", "r/newdir"] {
        assert_same(&repo, "git", &repo.path(location), &ops);
    }
    std::os::unix::fs::symlink("r/dir", repo.path("to_dir")).unwrap();
    std::os::unix::fs::symlink("r", repo.path("to_r")).unwrap();
    assert_same(&repo, "git", &repo.path("to_dir"), &[op!("refresh"), op!("walk")]);
    let ops = look(&repo, &["to_r/dir/modified", "to_r/modified"]);
    assert_same(&repo, "git", &repo.path("to_r"), &ops);
}

#[test]
fn unusual_names() {
    let repo = repo("names");
    let names: [&[u8]; 14] = [
        b"sp ace.txt",
        b"dir/ lead",
        "\u{e9}t\u{e9}.txt".as_bytes(),
        "\u{65e5}\u{672c}".as_bytes(),
        b"quo\"te",
        b"new\nline",
        b"tab\tx",
        b"back\\slash",
        b"a[1]*?.c",
        b"-dash",
        b"a => b",
        b"%7c",
        b"ctl\x01\x7f",
        b"d\xc3\xa9/in ner",
    ];
    let path = |name: &[u8]| repo.path("r").join(std::ffi::OsStr::from_bytes(name));
    for name in names {
        repo.write(path(name), "1\n");
    }
    repo.sh("r", "git add -A; git commit -qm names");
    let mut ops = vec![op!("refresh"), op!("walk")];
    for (i, name) in names.iter().enumerate() {
        ops.push(op!("repo_file", path(name)));
        match i % 4 {
            0 => drop(repo.write(path(name), "2\n")),
            1 => std::fs::remove_file(path(name)).unwrap(),
            2 => {
                let mut other = name.to_vec();
                other.extend_from_slice(b".untracked");
                repo.write(path(&other), "3\n");
            }
            _ => {
                repo.write(path(name), "2\n").sh("r", "git add -A .");
            }
        }
        // Python fails for files that do not exist.
        if i % 4 != 1 {
            ops.push(op!("refresh", path(name)));
            ops.push(op!("entry", path(name)));
        }
    }
    assert_same(&repo, "git", &repo.path("r"), &ops);
    let mut vc = open(Plugin::Git, &repo.path("r"));
    vc.refresh_vc_state(Some(&path(b"dir/ lead"))).unwrap();
    assert_eq!(states(&*vc), ["dir/%20lead Removed Mode changed from 100644 to 000000"]);
}

#[test]
fn names_that_python_cannot_handle() {
    let repo = repo("badnames");
    let path = |name: &[u8]| repo.path("r").join(std::ffi::OsStr::from_bytes(name));
    repo.write(path(b"trail "), "1\n");
    repo.sh("r", "git add -A; git commit -qm x; echo 2 >> 'trail '");
    assert_fixed(
        &repo,
        "git",
        &repo.path("r"),
        &[op!("refresh"), op!("walk")],
        &[
            "-entry r/trail%20 | trail%20 | 2 | False |  |  | 01001",
            "+entry r/trail%20 | trail%20 | 7 | False |  | Modified | 10001",
        ],
    );
    // One such name, and Python shows no states at all.
    repo.write(path(b"bad\xff.txt"), "1\n");
    let found = common::differences(&repo, "git", &repo.path("r"), &[op!("refresh")]);
    assert_eq!(found, ["-error CRASH UnicodeDecodeError"]);
    let mut vc = open(Plugin::Git, &repo.path("r"));
    vc.refresh_vc_state(None).unwrap();
    assert_eq!(states(&*vc), ["bad%ff.txt None", "trail%20 Modified"]);
    let entries = vc.get_entries(&repo.path("r")).unwrap();
    assert!(entries.iter().any(|e| e.name == "bad\u{fffd}.txt (invalid encoding)"));

    repo.write(path("é\"".as_bytes()), "1\n").sh("r", "git config core.quotePath false");
    vc.refresh_vc_state(None).unwrap();
    assert_eq!(states(&*vc), ["%c3%a9\" None", "bad%ff.txt None", "trail%20 Modified"]);
}

#[test]
fn conflicts() {
    let repo = Repo::new("conflicts");
    repo.sh(
        ".",
        r#"git init -q -b main r; cd r; mkdir d
        for f in uu.txt ud du same d/uu renamed sub.x; do seq -f "$f %g" 1 20 > $f; done
        git add -A; git commit -qm base
        git checkout -q -b other
        sed -i 's/.* 10$/theirs/; s/.* 20$/their end/' uu.txt d/uu du sub.x; git rm -q ud; echo theirs > aa
        git mv renamed renamed-theirs; ln -s theirs aal
        git add -A; git commit -qm other
        git checkout -q main
        sed -i 's/.* 10$/ours/; s/.* 2$/our two/' uu.txt d/uu ud sub.x; git rm -q du; echo ours > aa
        git mv renamed renamed-ours; ln -s ours aal
        git add -A; git commit -qm main
        ! git merge other >/dev/null 2>&1
        echo resolved > sub.x; git add sub.x; echo extra >> same; echo '# and' >> .git/MERGE_MSG
        git status --porcelain | grep -q '^UU uu.txt'; git status --porcelain | grep -q '^AA aa'
        git status --porcelain | grep -q '^DU du'; git status --porcelain | grep -q '^UD ud'
        git status --porcelain | grep -q '^DD renamed'; git status --porcelain | grep -q '^AU'
        git status --porcelain | grep -q '^UA'"#,
    );
    let files = [
        "r/uu.txt",
        "r/ud",
        "r/du",
        "r/aa",
        "r/aal",
        "r/d/uu",
        "r/renamed",
        "r/renamed-ours",
        "r/renamed-theirs",
        "r/same",
    ];
    let mut ops = look(&repo, &files);
    for file in files {
        for side in ["0", "1", "2", "3"] {
            ops.push(op!("conflict", repo.path(file), side));
        }
    }
    ops.push(op!("to_commit", repo.path("r")));
    assert_same(&repo, "git", &repo.path("r"), &ops);
    let ops = [
        op!("refresh"),
        op!("walk"),
        op!("conflict", repo.path("r/d/uu"), "0"),
        op!("conflict", repo.path("r/uu.txt"), "3"),
    ];
    assert_same(&repo, "git", &repo.path("r/d"), &ops);

    // The merged version has the ancestor for conflicts and the merge for the rest.
    let vc = open(Plugin::Git, &repo.path("r"));
    let (file, is_temp) =
        vc.get_path_for_conflict(&repo.path("r/uu.txt"), oxymeld_vc::Conflict::Merged).unwrap();
    assert!(is_temp);
    let content = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(file).unwrap();
    assert!(content.contains("our two\n") && content.contains("their end\n"));
    assert!(content.contains("==== BASE ====\nuu.txt 10\n==== BASE ====\n"), "{content}");
}

#[test]
fn other_operations_in_progress() {
    let repo = repo("progress");
    repo.sh(
        "r",
        r#"git checkout -q -b topic; echo topic > modified; git commit -qam "topic"
        git checkout -q main; echo main > modified; git commit -qam "main"
        ! git cherry-pick topic >/dev/null 2>&1"#,
    );
    let ops = look(&repo, &["r/modified"]);
    assert_same(&repo, "git", &repo.path("r"), &ops);
    repo.sh("r", "git cherry-pick --abort; git revert --no-commit HEAD; echo x > new");
    assert_same(&repo, "git", &repo.path("r"), &ops);
    repo.sh("r", "git reset -q --hard; printf 'a\\r\\n# b\\rc\\x0bd\\n\\n #e\\n' > .git/MERGE_MSG");
    assert_same(&repo, "git", &repo.path("r"), &ops);
    repo.sh("r", "git checkout -q --detach; echo x > same");
    assert_same(&repo, "git", &repo.path("r"), &ops);
    // Python cannot open the commit dialog in this case.
    repo.write("r/.git/MERGE_MSG", b"bad \xff\n# comment\nend\n");
    let found = common::differences(&repo, "git", &repo.path("r"), &[op!("prefill")]);
    assert_eq!(found, ["-error CRASH UnicodeDecodeError", "+message bad%20%ef%bf%bd%0aend"]);
}

#[test]
fn no_commits() {
    let repo = Repo::new("empty");
    repo.sh(".", "git init -q r; cd r; echo a > a; echo b > b; git add a; echo c >> a; echo z > z");
    let mut ops = look(&repo, &["r/a", "r/b"]);
    ops.push(op!("to_commit", repo.path("r")));
    ops.push(op!("valid", repo.path("r")));
    assert_same(&repo, "git", &repo.path("r"), &ops);
}

#[test]
fn submodules_and_worktrees() {
    let repo = repo("sub");
    repo.sh(
        ".",
        r#"git init -q -b main s; cd s; echo 1 > f; git add -A; git commit -qm 1; cd ..
        cd r; git -c protocol.file.allow=always submodule --quiet add ../s sub; git commit -qm sub
        cd sub; echo 2 >> f; git commit -qam 2; echo 3 >> f; echo u > u; cd ..
        git worktree add -q ../w -b work; cd ../w; echo x >> same; echo n > n"#,
    );
    assert_same(
        &repo,
        "git",
        &repo.path("r"),
        &look(&repo, &["r/sub", "r/sub/f", "r/.gitmodules"]),
    );
    assert_same(&repo, "git", &repo.path("r/sub"), &look(&repo, &["r/sub/f"]));
    let mut ops = look(&repo, &["w/same"]);
    ops.push(op!("valid", repo.path("w")));
    ops.push(op!("get_vcs", repo.path("w")));
    assert_same(&repo, "git", &repo.path("w"), &ops);

    // A prepared message is now also found where ".git" is a file.
    repo.write("r/.git/worktrees/w/MERGE_MSG", "work\n# x\n")
        .write("r/.git/modules/sub/MERGE_MSG", "module\n");
    for (folder, message) in [("w", "+message work"), ("r/sub", "+message module")] {
        let ops = [op!("prefill")];
        assert_fixed(&repo, "git", &repo.path(folder), &ops, &["-none", message]);
    }
}

#[test]
fn unpushed_commits() {
    let repo = repo("push");
    repo.sh("r", "git clone -q . ../c");
    let ops = [op!("summary")];
    let check = |script: &str| {
        repo.sh("c", script);
        assert_same(&repo, "git", &repo.path("c"), &ops);
    };
    check("true");
    check("echo 1 >> same; git commit -qam 1");
    check("echo 2 >> same; git commit -qam 2; git branch none");
    check("git checkout -q -b b2 origin/main; echo 3 >> same; git commit -qam 3");
    // Behind, diverged, a local upstream, one that is gone, and a tag of the same name
    check("git branch -t behind origin/main; git branch -t local main; git tag b2");
    check("git branch -t gone origin/main; git config branch.gone.merge refs/heads/gone");
    repo.sh("r", "echo r >> other/y; git commit -qam r");
    check("git fetch -q");
    let vc = open(Plugin::Git, &repo.path("c"));
    assert_eq!(vc.get_commits_to_push_summary().unwrap(), "3 unpushed commits in 2 branches");
}

#[test]
fn actions() {
    let repo = repo("actions");
    let [same, dir, link, gone] = ["r/same", "r/dir", "r/broken", "r/gone"].map(|f| repo.path(f));
    std::os::unix::fs::symlink("nothing", &link).unwrap();
    let mut ops = vec![
        op!("commit", "a message\nwith \"lines\" é", &same, &dir),
        op!("commit", "m"),
        op!("update"),
        op!("push"),
    ];
    for action in ["add", "remove", "revert", "resolve", "unstage"] {
        ops.push(op!(action, &same, &dir, &link, &gone));
        ops.push(op!(action, &gone));
        ops.push(op!(action));
    }
    ops.push(op!("actions"));
    let root = repo.path("r");
    for state in State::ALL {
        let number = (state as u8).to_string();
        ops.push(op!("actions", &same, &number));
        ops.push(op!("actions", &root, &number, &same, "7"));
        ops.push(op!("actions", &dir, &number, &same, "9"));
        ops.push(op!("actions", &dir, &number, &same, "6"));
    }
    assert_same(&repo, "git", &repo.path("r/dir"), &ops);
}

#[test]
fn partial_refresh_forgets_old_states() {
    let repo = repo("partial");
    let root = repo.path("r");
    repo.sh(
        "r",
        "echo 1 >> modified; echo 1 >> staged; git add staged; rm deleted; git rm -q --cached \
         uncached; echo 1 >> dir/modified; echo u > unknown",
    );
    let mut vc = open(Plugin::Git, &root);
    vc.refresh_vc_state(None).unwrap();
    let removed = "Mode changed from 100644 to 000000";
    let expected = [
        format!("deleted Removed {removed}"),
        "dir/modified Modified".into(),
        "modified Modified".into(),
        "staged Modified Staged".into(),
        format!("uncached None {removed}"),
        "unknown None".into(),
    ];
    assert_eq!(states(&*vc), expected);

    vc.unstage(&real_runner, &[repo.path("r/staged"), repo.path("r/uncached")]).unwrap();
    vc.revert(&real_runner, &[repo.path("r/deleted")]).unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    let expected =
        ["dir/modified Modified", "modified Modified", "staged Modified", "unknown None"];
    assert_eq!(states(&*vc), expected);

    // Files, one at a time
    vc.refresh_vc_state(Some(&repo.path("r/unknown"))).unwrap();
    assert_eq!(states(&*vc), expected);
    repo.write("r/modified", "modified\n").write("r/unknown", "u2\n");
    vc.refresh_vc_state(Some(&repo.path("r/modified"))).unwrap();
    assert_eq!(states(&*vc), ["dir/modified Modified", "staged Modified", "unknown None"]);
    vc.add(&real_runner, &[repo.path("r/unknown")]).unwrap();
    vc.refresh_vc_state(Some(&repo.path("r/unknown"))).unwrap();
    assert_eq!(vc.get_entry(&repo.path("r/unknown")).state, State::New);

    vc.commit(&real_runner, &[repo.path("r/dir")], "x").unwrap();
    vc.refresh_vc_state(Some(&repo.path("r/dir"))).unwrap();
    assert_eq!(states(&*vc)[..1], ["staged Modified"]);
    vc.remove(&real_runner, &[repo.path("r/dir")]).unwrap();
    vc.refresh_vc_state(Some(&root)).unwrap();
    assert!(states(&*vc).contains(&"staged Modified".to_owned()));
}

#[test]
fn python_bugs_with_states() {
    let repo = repo("bugs");
    repo.sh("r", "git rm -q --cached uncached; echo u > unknown");
    // The file is still there, and was listed twice.
    let ops = [
        op!("refresh"),
        op!("walk"),
        op!("refresh", repo.path("r/unknown")),
        op!("entry", repo.path("r/unknown")),
    ];
    assert_fixed(
        &repo,
        "git",
        &repo.path("r"),
        &ops,
        &[
            "-entry r/uncached | uncached | 1 | False | Mode%20changed%20from%20100644%20to%20000000 | Unversioned | 00101",
            "-entry r/unknown | unknown | 2 | False |  | ",
            "+entry r/unknown | unknown | 1 | False |  | Unversioned",
        ]
        .map(str::trim_end),
    );
    // Names for the commit dialog: relative to the root and readable
    repo.write("r/dir/\u{e9}", "1").sh("r", "git add dir");
    assert_fixed(
        &repo,
        "git",
        &repo.path("r/dir"),
        &[op!("to_commit", repo.path("r/dir"))],
        &["-commits \"\\303\\251\"", "+commits dir/%c3%a9"],
    );
}

#[test]
fn sha256_repository() {
    let repo = Repo::new("sha256");
    repo.sh(
        ".",
        "git init -q --object-format=sha256 r; cd r; echo 1 > a; echo 1 > b; git add -A; \
         git commit -qm 1; echo 2 >> a; echo 2 >> b; git add b; echo 3 >> b",
    );
    assert_fixed(
        &repo,
        "git",
        &repo.path("r"),
        &[op!("refresh"), op!("walk")],
        &[
            "-entry r/a | a | 7 | False | Staged | Modified | 10001",
            "-entry r/b | b | 7 | False | Staged | Modified | 10001",
            "+entry r/a | a | 7 | False |  | Modified | 10001",
            "+entry r/b | b | 7 | False | Partially%20staged | Modified | 10001",
        ],
    );
}

#[test]
fn folders_that_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let repo = repo("unreadable");
    let dir = repo.path("r/other");
    let mode = |mode| std::fs::set_permissions(&dir, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o000);
    let ops = [
        op!("refresh"),
        op!("walk"),
        op!("entry", repo.path("r/other/y")),
        op!("entry", repo.path("r/same/y")),
    ];
    let found = common::differences(&repo, "git", &repo.path("r"), &ops);
    mode(0o755);
    assert!(found.is_empty(), "{found:#?}");
    let vc = open(Plugin::Git, &repo.path("r"));
    assert!(vc.get_entries(&repo.path("r/none")).is_err());
    assert!(vc.get_entries(&repo.path("r/same")).is_err());
}

#[test]
fn many_files() {
    // Untracked, modified, ignored and deleted files, 20000 each
    let repo = Repo::new("many");
    repo.sh(".", "git init -q r; echo '*.o' > r/.gitignore");
    for i in 0..200 {
        for j in 0..200 {
            repo.write(format!("r/d{i}/f{j}"), "1");
        }
    }
    repo.sh("r", "git add -A; git commit -qm 1");
    for i in 0..200 {
        for j in 0..100 {
            repo.write(format!("r/d{i}/f{j}"), "22");
            std::fs::remove_file(repo.path(format!("r/d{i}/f{}", j + 100))).unwrap();
            repo.write(format!("r/d{i}/u{j}"), "1");
            repo.write(format!("r/d{i}/{j}.o"), "1");
        }
    }
    let mut vc = open(Plugin::Git, &repo.path("r"));
    let start = std::time::Instant::now();
    vc.refresh_vc_state(None).unwrap();
    let refreshed = start.elapsed();
    let count = states(&*vc).len();
    eprintln!("refresh {refreshed:?}, list {:?}", start.elapsed() - refreshed);
    assert_eq!(count, 80_000);
}

/// Random changes, compared after each few
#[test]
fn random_changes() {
    let repo = repo("random");
    let mut seed = 12345_u64;
    let mut random = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let files = [
        "same",
        "a b",
        "dir/same",
        "dir/é",
        "dir/deep/x.tar.gz",
        "other/y",
        "x.o",
        "new/f",
        "new/g.o",
    ];
    for _ in 0..12 {
        let mut script = String::new();
        for _ in 0..8 {
            let file = files[random(files.len() as u64) as usize];
            let number = random(100);
            script += &match random(9) {
                0..=2 => format!("mkdir -p \"$(dirname '{file}')\"; echo {number} >> '{file}'\n"),
                3 => format!("rm -f '{file}'\n"),
                4 => format!("git add -A '{file}' || true\n"),
                5 => format!("git rm -qf '{file}' || true\n"),
                6 => format!("[ ! -e '{file}' ] || chmod +x '{file}'\n"),
                7 => format!("[ ! -e '{file}' ] || {{ rm '{file}'; ln -s {number} '{file}'; }}\n"),
                _ => "git commit -qm x || true\n".into(),
            };
        }
        repo.sh("r", &script);
        let ops = [
            op!("refresh"),
            op!("walk"),
            op!("to_commit", repo.path("r/dir/same"), repo.path("r/other")),
        ];
        let mut found = common::differences(&repo, "git", &repo.path("r"), &ops);
        // Python lists a file that was removed from the index and still exists twice.
        found.retain(|line| {
            let duplicate = files.iter().any(|f| {
                line.starts_with(&format!("-entry r/{} | ", quote(f)))
                    && repo.path("r").join(f).symlink_metadata().is_ok()
            });
            !duplicate || line.contains(" | 10 | ")
        });
        assert!(found.is_empty(), "{script}\n{}", found.join("\n"));
    }
}

#[test]
fn base_from_diff3_equals_python() {
    // All combinations of a few kinds of lines, compared in one Python process
    let lines = ["<<<<<<< a\n", "||||||| b\r\n", "=======\n", ">>>>>>> c\n", "x\n", ">>>>>>>"];
    let mut cases = vec![String::new()];
    let mut start = 0;
    for _ in 0..6 {
        let end = cases.len();
        for i in start..end {
            for line in lines {
                cases.push(format!("{}{line}", cases[i]));
            }
        }
        start = end;
    }
    let repo = Repo::new("diff3");
    repo.write("in", cases.join("\0"));
    let reference = concat!(env!("CARGO_MANIFEST_DIR"), "/../../reference/meld-3.24.1");
    repo.sh(
        ".",
        &format!(
            "python3 -W ignore -c '
import sys; sys.path.insert(0, {:?})
from meld.vc._vc import base_from_diff3
cases = open(\"in\", \"rb\").read().split(b\"\\0\")
open(\"out\", \"wb\").write(b\"\\0\".join(map(base_from_diff3, cases)))'",
            reference
        ),
    );
    let expected = std::fs::read(repo.path("out")).unwrap();
    let mut changed = 0;
    for (case, expected) in cases.iter().zip(expected.split(|&c| c == 0)) {
        let result = oxymeld_vc::git::base_from_diff3(case.as_bytes());
        assert_eq!(result, expected, "{case:?}");
        changed += usize::from(result != case.as_bytes());
    }
    assert!(changed > 100, "{changed} of {}", cases.len());
    assert_eq!(quote("a b"), "a%20b");
}
