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

//! Comparison of this crate with the Python modules of Meld on real repositories.
//!
//! The Rust half of the protocol of `oracle.py`; both must print the same.
#![allow(dead_code)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use oxymeld_vc::{get_vcs, ospath, tempfile, Action, Conflict, Entry, Plugin, State, Vc, VcError};

pub struct Repo {
    /// A folder of its own for the test; deleted if the test succeeds
    pub base: PathBuf,
}

impl Repo {
    pub fn new(name: &str) -> Repo {
        static INIT: Once = Once::new();
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let tests = std::env::temp_dir().join(format!("oxymeld-vc-tests-{}", std::process::id()));
        INIT.call_once(|| {
            let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("home");
            fs::create_dir_all(&home).unwrap();
            // No configuration of the user may be used or changed, and no repository that the
            // temporary folder might be in.
            for name in ["LANGUAGE", "GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "CVSROOT"] {
                std::env::remove_var(name);
            }
            for (name, value) in [
                ("LC_ALL", "C.UTF-8"),
                ("TZ", "UTC"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_EDITOR", "true"),
                ("GIT_AUTHOR_NAME", "Test"),
                ("GIT_AUTHOR_EMAIL", "test@example.com"),
                ("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z"),
                ("GIT_COMMITTER_NAME", "Test"),
                ("GIT_COMMITTER_EMAIL", "test@example.com"),
                ("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z"),
                ("HGRCPATH", ""),
                ("HGUSER", "test"),
                ("HGPLAIN", "1"),
                ("BRZ_EMAIL", "Test <test@example.com>"),
                ("BZR_EMAIL", "Test <test@example.com>"),
                ("DARCS_EMAIL", "test@example.com"),
                ("EMAIL", "test@example.com"),
                ("PYTHONDONTWRITEBYTECODE", "1"),
            ] {
                std::env::set_var(name, value);
            }
            std::env::set_var("HOME", &home);
            std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
            std::env::set_var("GIT_CEILING_DIRECTORIES", &tests);
        });
        let id = COUNT.fetch_add(1, Ordering::Relaxed);
        let base = tests.join(format!("{name}-{id}"));
        fs::create_dir_all(&base).unwrap();
        Repo { base: base.canonicalize().unwrap() }
    }

    pub fn path(&self, name: impl AsRef<OsStr>) -> PathBuf {
        self.base.join(name.as_ref())
    }

    /// Run a shell script in a folder below the base; it must succeed.
    pub fn sh(&self, folder: &str, script: &str) -> &Self {
        let output = Command::new("bash")
            .args(["-euc", script])
            .current_dir(self.path(folder))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{script}\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        self
    }

    pub fn write(&self, name: impl AsRef<OsStr>, content: impl AsRef<[u8]>) -> &Self {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        self
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.base);
            // Only succeeds for the last test.
            let _ = fs::remove_dir(self.base.parent().unwrap());
        }
    }
}

pub fn quote(value: impl AsRef<OsStr>) -> String {
    quote_bytes(value.as_ref().as_bytes())
}

fn quote_bytes(value: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for &c in value {
        if (33..127).contains(&c) && !b"%|,".contains(&c) {
            out.push(c.into());
        } else {
            write!(out, "%{c:02x}").unwrap();
        }
    }
    out
}

fn unquote(text: &str) -> OsString {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
            let hex = std::str::from_utf8(&hex).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
        } else {
            out.push(c);
        }
    }
    OsString::from_vec(out)
}

/// An operation with arguments
#[macro_export]
macro_rules! op {
    ($op:expr $(, $arg:expr)* $(,)?) => {{
        #[allow(unused_mut)]
        let mut line = String::from($op);
        $(line.push(' '); line.push_str(&$crate::common::quote($arg));)*
        line
    }};
}

fn python_bool(value: bool) -> &'static str {
    if value {
        "True"
    } else {
        "False"
    }
}

fn show_file(path: &Path, is_temp: bool, suffix: &OsStr) -> String {
    let content = quote_bytes(&fs::read(path).unwrap());
    if !is_temp {
        return format!("file {} {content}", quote(path));
    }
    let mode = path.metadata().unwrap().permissions().mode() & 0o7777;
    fs::remove_file(path).unwrap();
    assert_eq!(path.parent().unwrap(), tempfile::temp_dir());
    let name = path.file_name().unwrap().as_bytes();
    let name = name.strip_suffix(suffix.as_bytes()).unwrap();
    let (prefix, random) = name.split_at(name.len() - 8);
    assert!(random.iter().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_')));
    let prefix = quote_bytes(prefix);
    format!("temp {prefix}*{} {mode:o} {content}", quote(suffix))
}

fn show_entry(e: &Entry) -> String {
    format!(
        "entry {} | {} | {} | {} | {} | {}",
        quote(&e.path),
        quote(&e.name),
        e.state as u8,
        python_bool(e.isdir),
        quote(&e.options),
        quote(e.get_status()),
    )
}

fn walk(vc: &dyn Vc, folder: &Path, out: &mut Vec<String>) -> Result<(), VcError> {
    for e in vc.get_entries(folder)? {
        let flags = [e.is_modified(), e.is_normal(), e.is_nonvc(), e.is_ignored(), e.is_present()]
            .map(|flag| if flag { '1' } else { '0' });
        out.push(format!("{} | {}", show_entry(&e), String::from_iter(flags)));
        if e.isdir && e.state != State::Ignored {
            walk(vc, &e.path, out)?;
        }
    }
    Ok(())
}

fn run_op(
    vc: &mut dyn Vc,
    plugin: Plugin,
    line: &str,
    out: &mut Vec<String>,
) -> Result<(), VcError> {
    let mut words = line.split_whitespace();
    let op = words.next().unwrap();
    let args: Vec<PathBuf> = words.map(|w| unquote(w).into()).collect();
    let runs = std::cell::RefCell::new(Vec::new());
    let runner = |command: &[OsString], files: &[PathBuf], refresh: bool, dir: &Path| {
        let command: Vec<String> = command.iter().map(quote).collect();
        let files: Vec<String> = files.iter().map(quote).collect();
        runs.borrow_mut().push(format!(
            "run {} | {} | {} | {}",
            command.join(" "),
            files.join(" "),
            python_bool(refresh),
            quote(dir)
        ));
    };
    match op {
        "refresh" => vc.refresh_vc_state(args.first().map(PathBuf::as_path))?,
        "walk" => {
            let mut lines = Vec::new();
            walk(vc, vc.location(), &mut lines)?;
            lines.sort();
            out.append(&mut lines);
        }
        "entry" => out.push(show_entry(&vc.get_entry(&args[0]))),
        "repo_file" => {
            let commit = args.get(1).map(|c| c.to_str().unwrap());
            let path = vc.get_path_for_repo_file(&args[0], commit)?;
            out.push(show_file(&path, true, &ospath::extension(args[0].as_os_str())));
        }
        "conflict" => {
            let side = match args[1].to_str().unwrap() {
                "0" => Conflict::Merged,
                "1" => Conflict::Base,
                "2" => Conflict::Local,
                _ => Conflict::Remote,
            };
            let (path, is_temp) = vc.get_path_for_conflict(&args[0], side)?;
            out.push(show_file(&path, is_temp, &ospath::extension(args[0].as_os_str())));
        }
        "commit" => vc.commit(&runner, &args[1..], args[0].to_str().unwrap())?,
        "update" => vc.update(&runner)?,
        "push" => vc.push(&runner)?,
        "add" => vc.add(&runner, &args)?,
        "remove" => vc.remove(&runner, &args)?,
        "revert" => vc.revert(&runner, &args)?,
        "resolve" => vc.resolve(&runner, &args)?,
        "unstage" => vc.unstage(&runner, &args)?,
        "prefill" => out.push(match vc.get_commit_message_prefill() {
            None => "none".into(),
            Some(message) => format!("message {}", quote(message)).trim_end().into(),
        }),
        "summary" => out.push(format!("summary {}", quote(vc.get_commits_to_push_summary()?))),
        "to_commit" => {
            for file in vc.get_files_to_commit(&args)? {
                out.push(format!("commits {}", quote(file)));
            }
        }
        "actions" => {
            let states: Vec<(PathBuf, State)> = args
                .chunks(2)
                .map(|pair| {
                    let number = pair[1].to_str().unwrap().parse().unwrap();
                    (pair[0].clone(), State::from_number(number).unwrap())
                })
                .collect();
            let mut actions: Vec<String> = vc
                .get_valid_actions(&states)
                .into_iter()
                .map(|a: Action| format!("{a:?}").to_lowercase())
                .collect();
            actions.sort();
            out.push(format!("actions {}", actions.join(" ")));
        }
        "valid" => out.push(format!("valid {}", python_bool(plugin.valid_repo(&args[0])))),
        "installed" => out.push(format!("installed {}", python_bool(plugin.is_installed()))),
        "get_vcs" => {
            for (found, enabled) in get_vcs(&args[0]) {
                out.push(format!("vcs {} {}", found.name(), python_bool(enabled)));
            }
        }
        "in_repo" => {
            let (root, location) = plugin.is_in_repo(&args[0]);
            let root = root.map_or("none".into(), quote);
            out.push(format!("root {root} {}", quote(location)));
        }
        _ => panic!("unknown operation {op}"),
    }
    out.append(&mut runs.into_inner());
    Ok(())
}

fn run_rust(name: &str, location: &Path, ops: &[String]) -> Vec<String> {
    let plugin = match name {
        "git" => Plugin::Git,
        "hg" => Plugin::Mercurial,
        "bzr" => Plugin::Bazaar,
        "svn" => Plugin::Subversion,
        "darcs" => Plugin::Darcs,
        "cvs" => Plugin::Cvs,
        _ => Plugin::Null,
    };
    let mut out = Vec::new();
    let mut vc = match plugin.open(location) {
        Ok(vc) => vc,
        Err(VcError::NotInRepository) => return vec!["NotInRepository".into()],
        Err(e) => panic!("{e}"),
    };
    out.push(format!(
        "open {} {} {} {}",
        quote(vc.name()),
        plugin.cmd().unwrap_or_default(),
        quote(vc.root()),
        quote(vc.location())
    ));
    for line in ops {
        out.push(format!("# {line}"));
        if let Err(e) = run_op(&mut *vc, plugin, line, &mut out) {
            out.push(match e {
                VcError::InvalidPath { .. } => {
                    format!("error InvalidPath {}", quote(e.to_string()))
                }
                VcError::NotImplemented => "error NotImplemented".into(),
                VcError::Unsupported(_) => "error Unsupported".into(),
                other => format!("error {other:?}"),
            });
        }
    }
    out
}

fn run_python(name: &str, location: &Path, ops: &[String]) -> Vec<String> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(tests.join("tests/common/oracle.py"))
        .arg(tests.join("../../reference/meld-3.24.1"))
        .arg(name)
        .arg(location)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = ops.join("\n");
    input.push('\n');
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| line.trim_end().to_owned())
        .collect()
}

/// Run the operations with both implementations and return the lines that only one of them has.
///
/// Each line starts with "-" (Python) or "+" (this crate) and has the base folder removed.
pub fn differences(repo: &Repo, name: &str, location: &Path, ops: &[String]) -> Vec<String> {
    let clean = |lines: Vec<String>| -> Vec<String> {
        let base = format!("{}/", quote(&repo.base));
        lines.iter().map(|line| line.trim_end().replace(&base, "")).collect()
    };
    let python = clean(run_python(name, location, ops));
    let rust = clean(run_rust(name, location, ops));
    if std::env::var_os("SHOW").is_some() {
        eprintln!("{}", rust.join("\n"));
    }

    // Compare per operation, as multisets: the order of the entries is not defined.
    let split = |lines: &[String]| -> Vec<Vec<String>> {
        let mut groups = vec![Vec::new()];
        for line in lines {
            if line.starts_with('#') {
                groups.push(Vec::new());
            }
            groups.last_mut().unwrap().push(line.clone());
        }
        groups
    };
    let (python, rust) = (split(&python), split(&rust));
    assert_eq!(python.len(), rust.len(), "{python:#?}\n{rust:#?}");
    let mut result = Vec::new();
    for (mut old, new) in python.into_iter().zip(rust) {
        assert_eq!(old[0], new[0]);
        let mut added = Vec::new();
        for line in new {
            match old.iter().position(|l| *l == line) {
                Some(i) => drop(old.remove(i)),
                None => added.push(format!("+{line}")),
            }
        }
        result.extend(old.into_iter().map(|line| format!("-{line}")));
        result.extend(added);
    }
    result
}

/// Both implementations must agree on everything.
#[track_caller]
pub fn assert_same(repo: &Repo, name: &str, location: &Path, ops: &[String]) {
    let found = differences(repo, name, location, ops);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The implementations must differ in exactly the given lines: those of a bug in Python.
#[track_caller]
pub fn assert_fixed(repo: &Repo, name: &str, location: &Path, ops: &[String], expected: &[&str]) {
    let found = differences(repo, name, location, ops);
    assert!(found == expected, "found:\n{}\nexpected:\n{}", found.join("\n"), expected.join("\n"));
}

/// Open a repository for tests that need no comparison
pub fn open(plugin: Plugin, location: &Path) -> Box<dyn Vc> {
    plugin.open(location).unwrap()
}

/// A runner that runs the command as the version control view does
pub fn real_runner(command: &[OsString], files: &[PathBuf], _refresh: bool, dir: &Path) {
    let files = files.iter().map(|f| ospath::relpath(f.as_os_str(), dir.as_os_str()));
    let output = Command::new(&command[0])
        .args(&command[1..])
        .args(files)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{command:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// "name state options" of all entries in the location, sorted, without those in the normal state
pub fn states(vc: &dyn Vc) -> Vec<String> {
    let mut entries = vec![vc.location().to_owned()];
    let mut out = Vec::new();
    while let Some(folder) = entries.pop() {
        for e in vc.get_entries(&folder).unwrap() {
            if e.state != State::Normal {
                let path = e.path.strip_prefix(vc.location()).unwrap();
                let line = format!("{} {:?} {}", quote(path), e.state, e.options);
                out.push(line.trim_end().to_owned());
            }
            if e.isdir && e.state != State::Ignored {
                entries.push(e.path);
            }
        }
    }
    out.sort();
    out
}
