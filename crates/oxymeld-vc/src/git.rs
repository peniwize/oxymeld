// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2005 Aaron Bentley <aaron.bentley@utoronto.ca>
// SPDX-FileCopyrightText: 2007 José Fonseca <j_r_fonseca@yahoo.co.uk>
// SPDX-FileCopyrightText: 2010-2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/git.py` of Meld 3.24.1.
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

//! Git

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use oxymeld_core::i18n::{ntr, tr};

use crate::process::{self, argv};
use crate::{
    base_valid_actions, lines, ospath, tempfile, Action, Conflict, Core, Plugin, Result, Runner,
    State, Vc, VcError,
};

#[derive(Clone)]
pub struct Git(Core);

/// One line of the raw output of `git diff-index` or `git diff-files`
#[derive(Debug, PartialEq, Eq)]
struct RawDiff {
    old_mode: String,
    new_mode: String,
    new_sha: Vec<u8>,
    status: u8,
    name: OsString,
}

/// Parse `:100644 100755 <sha> <sha> M\tname`
fn parse_raw_diff(line: &[u8]) -> Option<RawDiff> {
    let tab = line.iter().position(|&c| c == b'\t')?;
    let mut fields = line[..tab].strip_prefix(b":")?.split(|&c| c == b' ');
    let mut mode = || {
        let mode = std::str::from_utf8(fields.next()?).ok()?;
        mode.bytes().all(|c| c.is_ascii_digit()).then(|| mode.to_owned())
    };
    let (old_mode, new_mode) = (mode()?, mode()?);
    let _old_sha = fields.next()?;
    let new_sha = fields.next()?.to_vec();
    let [status] = fields.next()? else {
        return None;
    };
    Some(RawDiff { old_mode, new_mode, new_sha, status: *status, name: unquote(&line[tab + 1..]) })
}

/// Undo the quoting that git applies to unusual file names
///
/// Python bug: names with spaces at an end lose these, a name that is not UTF-8 is an error that
/// stops the whole refresh, and so may be a quoted name if `core.quotePath` is off.
fn unquote(name: &[u8]) -> OsString {
    let inner = match name {
        [b'"', inner @ .., b'"'] => inner,
        _ => return OsStr::from_bytes(name).to_owned(),
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut rest = inner.iter().copied().peekable();
    while let Some(c) = rest.next() {
        if c != b'\\' {
            out.push(c);
            continue;
        }
        let Some(escaped) = rest.next() else {
            break;
        };
        out.push(match escaped {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            b'0'..=b'7' => {
                let mut value = u32::from(escaped - b'0');
                for _ in 0..2 {
                    if let Some(digit) = rest.next_if(|d| (b'0'..=b'7').contains(d)) {
                        value = value * 8 + u32::from(digit - b'0');
                    }
                }
                value as u8
            }
            other => other,
        });
    }
    OsString::from_vec(out)
}

pub(crate) fn is_installed() -> bool {
    process::output(&argv!["git", "--version"], None)
        .is_ok_and(|output| output.starts_with(b"git version"))
}

/// Replace every conflict in the output of `git merge-file --diff3` by its base part
///
/// This is `base_from_diff3` of `_vc.py`, which uses a regular expression.
pub fn base_from_diff3(merged: &[u8]) -> Vec<u8> {
    const MARK: &[u8] = b"==== BASE ====\n";
    // Start of the first line at or after `from` that starts with seven times `marker`
    let find = |from: usize, marker: u8| {
        let mut start = from;
        while start < merged.len() {
            if merged[start..].starts_with(&[marker; 7]) {
                return Some(start);
            }
            start = next_line(merged, start)?;
        }
        None
    };
    let mut out = Vec::with_capacity(merged.len());
    let mut done = 0;
    // Without a complete conflict from here on there is none further on either.
    while let Some((start, base, base_end, end)) = (|| {
        let start = find(done, b'<')?;
        let base = next_line(merged, find(next_line(merged, start)?, b'|')?)?;
        let base_end = find(base, b'=')?;
        let end = next_line(merged, find(next_line(merged, base_end)?, b'>')?)?;
        Some((start, base, base_end, end))
    })() {
        out.extend_from_slice(&merged[done..start]);
        out.extend_from_slice(MARK);
        out.extend_from_slice(&merged[base..base_end]);
        out.extend_from_slice(MARK);
        done = end;
    }
    out.extend_from_slice(&merged[done..]);
    out
}

/// The position after the next newline
fn next_line(text: &[u8], from: usize) -> Option<usize> {
    let newline = text[from..].iter().position(|&c| c == b'\n')?;
    Some(from + newline + 1)
}

/// Python's `str.splitlines()`
fn split_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let is_break = |c: char| {
            matches!(
                c,
                '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'
                    ..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
            )
        };
        let Some((at, c)) = rest.char_indices().find(|&(_, c)| is_break(c)) else {
            out.push(rest);
            break;
        };
        out.push(&rest[..at]);
        rest = &rest[at + c.len_utf8()..];
        if c == '\r' {
            rest = rest.strip_prefix('\n').unwrap_or(rest);
        }
    }
    out
}

impl Git {
    pub fn new(path: &Path) -> Result<Self> {
        Plugin::Git.new_core(path).map(Git)
    }

    /// Run git in the location and return its output
    fn run(&self, args: &[&OsStr]) -> std::io::Result<Vec<u8>> {
        let mut argv = argv!["git"];
        argv.extend(args.iter().map(OsString::from));
        process::output(&argv, Some(self.0.cwd()))
    }

    /// The unpushed commits of all local branches that have an upstream branch
    pub fn get_commits_to_push(&self) -> Result<Vec<(String, Vec<String>)>> {
        let refs = self.run(
            &[
                "for-each-ref",
                "--format=%(refname:short) %(upstream:short) %(upstream:trackshort)",
                "refs/heads",
            ]
            .map(OsStr::new),
        )?;
        let mut result = Vec::new();
        for line in lines(&refs) {
            let words: Vec<&[u8]> =
                line.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty()).collect();
            // Branches without upstream, or with one that is gone, have fewer words.
            let [branch, remote, track] = words[..] else {
                continue;
            };
            let mut commits = Vec::new();
            // "=" and "<" mean that there is nothing to push. Not asking for the commits in
            // these cases makes a repository with many branches much faster.
            if track.contains(&b'>') {
                let branch = OsStr::from_bytes(branch);
                let mut exclude = OsString::from("^");
                exclude.push(OsStr::from_bytes(remote));
                let output = self.run(&["rev-list".as_ref(), branch, &exclude, "--".as_ref()])?;
                commits.extend(lines(&output).map(|c| String::from_utf8_lossy(c).into_owned()));
            }
            result.push((String::from_utf8_lossy(branch).into_owned(), commits));
        }
        Ok(result)
    }

    fn update_index(&self) -> Result<()> {
        // Update the index to avoid reading stale status information.
        let args = argv!["git", "update-index", "--refresh"];
        process::run_with_limit(&args, self.0.cwd(), Duration::from_secs(5))?;
        Ok(())
    }

    /// Run a command that lists differences for a path
    fn raw_diff(&self, command: &[&str], path: &OsStr) -> std::io::Result<Vec<RawDiff>> {
        let mut args: Vec<&OsStr> = command.iter().map(OsStr::new).collect();
        // Python bug: git refuses a path that does not exist, because it could also be meant as
        // a revision, so nothing is found out about a deleted file.
        if path != "./" && !ospath::lexists(path) {
            args.push(OsStr::new("--"));
        }
        args.push(path);
        let output = self.run(&args)?;
        Ok(lines(&output).filter_map(parse_raw_diff).collect())
    }

    /// Status differences between the index and HEAD
    fn staged(&self, path: &OsStr) -> std::io::Result<Vec<RawDiff>> {
        self.raw_diff(&["diff-index", "--cached", "HEAD", "--relative"], path)
    }

    /// Status differences between the index and the files on disk
    fn unstaged(&self, path: &OsStr) -> std::io::Result<Vec<RawDiff>> {
        self.raw_diff(&["diff-files", "-0", "--relative"], path)
    }

    /// Untracked files; if `ignored`, those that are ignored, with folders not expanded
    fn others(&self, ignored: bool, path: &OsStr) -> std::io::Result<Vec<OsString>> {
        let args: &[&str] = if ignored {
            &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory"]
        } else {
            &["ls-files", "--others", "--exclude-standard"]
        };
        let mut args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        args.push(path);
        Ok(lines(&self.run(&args)?).map(unquote).collect())
    }

    /// Get a file with the common ancestor in place of every conflict
    ///
    /// This merges again to get diff3-style conflicts, and so has the merged result wherever
    /// there is no conflict.
    fn remerge_with_ancestor(&self, sides: &[PathBuf; 3], suffix: &OsStr) -> Result<PathBuf> {
        let [command, stdout, style] = ["merge-file", "-p", "--diff3"].map(OsStr::new);
        let [local, base, remote] = sides.each_ref().map(|p| p.as_os_str());
        let merged = self.run(&[command, stdout, style, local, base, remote])?;
        let prefix = format!("meld-tmp-{}-", Conflict::Merged as u8);
        let (mut file, path) = tempfile::create(&prefix, suffix)?;
        std::io::Write::write_all(&mut file, &base_from_diff3(&merged))?;
        Ok(path)
    }

    /// The folder with the state of a merge
    ///
    /// Python bug: a worktree or submodule, where `.git` is a file that names the real folder,
    /// never gets a commit message.
    fn git_dir(&self) -> OsString {
        let path = ospath::join(self.root().as_os_str(), OsStr::new(".git"));
        if ospath::isfile(&path) {
            let content = std::fs::read(&path).unwrap_or_default();
            if let Some(dir) = content.trim_ascii_end().strip_prefix(b"gitdir: ") {
                return ospath::join(self.root().as_os_str(), OsStr::from_bytes(dir));
            }
        }
        path
    }
}

impl Vc for Git {
    fn plugin(&self) -> Plugin {
        Plugin::Git
    }
    fn boxed_clone(&self) -> Box<dyn Vc> {
        Box::new(self.clone())
    }
    fn core(&self) -> &Core {
        &self.0
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.0
    }

    fn get_commits_to_push_summary(&self) -> Result<String> {
        let branches = self.get_commits_to_push()?;
        let unpushed_branches = branches.iter().filter(|(_, c)| !c.is_empty()).count() as u64;
        let unpushed_commits = branches.iter().map(|(_, c)| c.len() as u64).sum::<u64>();
        if unpushed_commits == 0 {
            return Ok(String::new());
        }
        let commits = ntr("%d unpushed commit", "%d unpushed commits", unpushed_commits)
            .replace("%d", &unpushed_commits.to_string());
        if unpushed_branches <= 1 {
            return Ok(commits);
        }
        let branches = ntr("%d branch", "%d branches", unpushed_branches)
            .replace("%d", &unpushed_branches.to_string());
        // Translators: First element is replaced by translated "%d unpushed commits", second
        // element is replaced by translated "%d branches"
        Ok(tr("{unpushed_commits} in {unpushed_branches}")
            .replace("{unpushed_commits}", &commits)
            .replace("{unpushed_branches}", &branches))
    }

    fn get_valid_actions(
        &self,
        path_states: &[(PathBuf, State)],
    ) -> std::collections::BTreeSet<Action> {
        let mut actions = base_valid_actions(self.root(), path_states);
        if path_states.iter().all(|(_, s)| matches!(s, State::Modified | State::New)) {
            actions.insert(Action::Unstage);
        }
        actions
    }

    fn get_files_to_commit(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let root = self.root().as_os_str();
        let mut files = Vec::new();
        for path in paths {
            let path = path.as_os_str();
            if ospath::isdir(path) {
                self.update_index()?;
                let mut changes = self.staged(path)?;
                changes.extend(self.unstaged(path)?);
                // Python bug: these names are relative to the location, unlike the others, and
                // are shown with git's quotes and escapes.
                files.extend(
                    changes.iter().map(|c| ospath::relpath(&self.0.absolute(&c.name), root)),
                );
            } else {
                files.push(ospath::relpath(path, root));
            }
        }
        files.sort_unstable();
        files.dedup();
        Ok(files.into_iter().map(PathBuf::from).collect())
    }

    fn get_commit_message_prefill(&self) -> Option<String> {
        let path = ospath::join(&self.git_dir(), OsStr::new("MERGE_MSG"));
        // Python bug: a message that is not UTF-8 is an error that prevents the commit dialog.
        let message = std::fs::read(path).ok()?;
        let message = String::from_utf8_lossy(&message);
        let kept: Vec<&str> =
            split_lines(&message).into_iter().filter(|line| !line.starts_with('#')).collect();
        Some(kept.join("\n"))
    }

    fn commit(&self, runner: &Runner, files: &[PathBuf], message: &str) -> Result<()> {
        let command = argv!["git", "commit", "-m", message];
        runner(&command, files, true, self.root());
        Ok(())
    }
    fn update(&self, runner: &Runner) -> Result<()> {
        runner(&argv!["git", "pull"], &[], true, self.root());
        Ok(())
    }
    fn push(&self, runner: &Runner) -> Result<()> {
        runner(&argv!["git", "push"], &[], true, self.root());
        Ok(())
    }
    fn add(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["git", "add"], files, true, self.root());
        Ok(())
    }
    fn remove(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["git", "rm", "-r"], files, true, self.root());
        Ok(())
    }
    fn revert(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        let (exists, missing): (Vec<PathBuf>, Vec<PathBuf>) =
            files.iter().cloned().partition(|f| f.exists());
        if !exists.is_empty() {
            runner(&argv!["git", "checkout"], &exists, true, self.root());
        }
        if !missing.is_empty() {
            let command = argv!["git", "checkout", "HEAD"];
            runner(&command, &missing, true, self.root());
        }
        Ok(())
    }
    fn resolve(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["git", "add"], files, true, self.root());
        Ok(())
    }
    fn unstage(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        let command = argv!["git", "restore", "--staged"];
        runner(&command, files, true, self.root());
        Ok(())
    }

    fn get_path_for_conflict(&self, path: &Path, conflict: Conflict) -> Result<(PathBuf, bool)> {
        let repo_path = self.0.repo_relative(self.plugin(), path)?;
        let suffix = ospath::extension(&repo_path);
        let side = |conflict: Conflict| -> Result<PathBuf> {
            // CONFLICT_* and the stages of the index happen to have the same numbers.
            let mut object = OsString::from(format!(":{}:", conflict as u8));
            object.push(&repo_path);
            let args = argv!["git", "show", object];
            let label = conflict.label();
            Ok(process::call_temp_output(&args, self.0.cwd(), &label, &suffix)?)
        };
        if conflict != Conflict::Merged {
            return Ok((side(conflict)?, true));
        }

        // There is no way to get the merged result from git directly.
        let sides = [side(Conflict::Local)?, side(Conflict::Base)?, side(Conflict::Remote)?];
        let merged = self.remerge_with_ancestor(&sides, &suffix);
        for file in &sides {
            let _ = std::fs::remove_file(file);
        }
        Ok((merged?, true))
    }

    fn get_path_for_repo_file(&self, path: &Path, commit: Option<&str>) -> Result<PathBuf> {
        if commit.is_some() {
            return Err(VcError::NotImplemented);
        }
        let repo_path = self.0.repo_relative(self.plugin(), path)?;
        let suffix = ospath::extension(&repo_path);
        let mut object = OsString::from("HEAD:");
        object.push(&repo_path);
        let args = argv!["git", "cat-file", "blob", object];
        let root = self.root().as_os_str();
        Ok(process::call_temp_output(&args, root, "", &suffix)?)
    }

    fn update_states(&mut self, path: &OsStr) -> Result<()> {
        self.update_index()?;
        // These only read, so they can run at the same time.
        let this = &*self;
        let (staged, unstaged, ignored, unversioned) = std::thread::scope(|scope| {
            let staged = scope.spawn(|| this.staged(path));
            let unstaged = scope.spawn(|| this.unstaged(path));
            let ignored = scope.spawn(|| this.others(true, path));
            let unversioned = this.others(false, path);
            fn join<T>(thread: std::thread::ScopedJoinHandle<T>) -> T {
                thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
            }
            (join(staged), join(unstaged), join(ignored), unversioned)
        });
        let (staged, unstaged, ignored, unversioned) = (staged?, unstaged?, ignored?, unversioned?);

        // Python bug: a single file without changes is set to the normal state, even if it is
        // unversioned or ignored. After `forget` this needs no special case.
        self.0.forget(&self.0.absolute(path));

        // A file can be in both lists, if it was changed again after it was staged. Then the
        // state is that of the second list, but the remarks are about both.
        let mut remarks: HashMap<OsString, Vec<String>> = HashMap::new();
        let mut in_index = Vec::new();
        let mut on_disk = HashSet::new();
        for change in staged.into_iter().chain(unstaged) {
            let state = match change.status {
                b'A' => State::New,
                b'D' => State::Removed,
                b'M' | b'T' => State::Modified,
                b'U' => State::Conflict,
                _ => State::None,
            };
            let path = self.0.absolute(&change.name);
            if change.old_mode != change.new_mode {
                // Python bug: the numbers are inserted before the translation is looked up, so
                // the message is never translated.
                let message = tr("Mode changed from {old_mode} to {new_mode}")
                    .replace("{old_mode}", &change.old_mode)
                    .replace("{new_mode}", &change.new_mode);
                remarks.entry(path.clone()).or_default().push(message);
            }
            // Python bug: this is compared to 40 zeros, but in a repository that uses SHA-256
            // there are 64, so that every changed file is said to be staged.
            if change.new_sha.iter().all(|&c| c == b'0') {
                on_disk.insert(path.clone());
            } else {
                in_index.push(path.clone());
            }
            // Git entries can't be missing; that's just an unstaged removal.
            self.0.set_state(path, state);
        }
        in_index.sort_unstable();
        in_index.dedup();
        for path in in_index {
            let message =
                if on_disk.contains(&path) { tr("Partially staged") } else { tr("Staged") };
            remarks.entry(path).or_default().push(message);
        }
        self.0.options.extend(remarks.into_iter().map(|(path, r)| (path, r.join("; "))));

        for name in ignored {
            let path = self.0.absolute(&name);
            self.0.set_state(path, State::Ignored);
        }
        for name in unversioned {
            let path = self.0.absolute(&name);
            self.0.set_state(path, State::None);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unquoting() {
        assert_eq!(unquote(b"plain "), OsStr::new("plain "));
        assert_eq!(unquote(br#""\303\251 \"\\\t\n\377""#).as_bytes(), b"\xc3\xa9 \"\\\t\n\xff");
        // Not produced by git, but must not panic.
        assert_eq!(unquote(br#""a\""#), OsStr::new("a"));
        assert_eq!(unquote(br#"""#), OsStr::new("\""));
        assert_eq!(unquote(b""), OsStr::new(""));
    }

    #[test]
    fn raw_diff_lines() {
        let line = b":100644 000000 abc 000 D\ta b";
        let parsed = parse_raw_diff(line).unwrap();
        assert_eq!(parsed.old_mode, "100644");
        assert_eq!(parsed.new_mode, "000000");
        assert_eq!(parsed.status, b'D');
        assert_eq!(parsed.name, OsStr::new("a b"));
        for bad in ["", ":", ":1 2 a b M", "1 2 a b M\tx", ":1 2 a b R100\tx\ty"] {
            assert_eq!(parse_raw_diff(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn python_splitlines() {
        assert_eq!(split_lines("a\r\nb\rc\n\nd\x0be\u{2028}"), ["a", "b", "c", "", "d", "e"]);
        assert!(split_lines("").is_empty());
    }
}
