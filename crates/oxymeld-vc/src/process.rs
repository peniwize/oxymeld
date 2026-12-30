// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010, 2012-2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/_vc.py` of Meld 3.24.1.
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

//! Running version control commands the way Python's `subprocess` calls in `_vc.py` do.
//!
//! Standard input is inherited and the environment is unchanged. Exit codes are ignored except
//! in [`call`], because the Python code reads whatever output there is.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::tempfile;

/// Build an argument vector from anything string-like
macro_rules! argv {
    ($($arg:expr),* $(,)?) => {
        Vec::from([$(::std::ffi::OsString::from($arg)),*])
    };
}
pub(crate) use argv;

fn command(argv: &[OsString], cwd: Option<&OsStr>) -> Command {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::inherit());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd
}

/// Collect the exit status without waiting for a child that outlives its output
fn reap(mut child: Child) {
    if let Ok(None) = child.try_wait() {
        std::thread::spawn(move || child.wait());
    }
}

/// Start a command, again if the system is temporarily out of processes
fn spawn(cmd: &mut Command) -> io::Result<Child> {
    loop {
        match cmd.spawn() {
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

/// Return the standard output of a command; standard error is inherited
pub fn output(argv: &[OsString], cwd: Option<&OsStr>) -> io::Result<Vec<u8>> {
    let mut child = spawn(command(argv, cwd).stdout(Stdio::piped()))?;
    let mut out = Vec::new();
    let result = child.stdout.take().map(|mut s| s.read_to_end(&mut out));
    reap(child);
    result.transpose()?;
    Ok(out)
}

/// Return the first line of the output of a command, without waiting for the rest
pub fn first_line(argv: &[OsString]) -> io::Result<Vec<u8>> {
    let mut child = spawn(command(argv, None).stdout(Stdio::piped()))?;
    let mut line = Vec::new();
    let result = child.stdout.take().map(|s| BufReader::new(s).read_until(b'\n', &mut line));
    reap(child);
    result.transpose()?;
    Ok(line)
}

/// Run a command silently and return whether it succeeded
pub fn call(argv: &[OsString], cwd: Option<&OsStr>) -> io::Result<bool> {
    let mut cmd = command(argv, cwd);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    Ok(spawn(&mut cmd)?.wait()?.success())
}

/// Run a command for its effect; ask it to stop if it takes longer than `limit`
pub fn run_with_limit(argv: &[OsString], cwd: &OsStr, limit: Duration) -> io::Result<()> {
    let deadline = Instant::now() + limit;
    let mut child = spawn(command(argv, Some(cwd)).stdout(Stdio::piped()))?;
    let (done, finished) = mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let _ = io::copy(&mut stdout, &mut io::sink());
            let _ = done.send(());
        });
    }
    // An error here means that the limit was reached (or the reader is gone).
    let _ = finished.recv_timeout(limit);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            // SIGTERM and not SIGKILL (`Child::kill`): git then removes its lock file.
            if let Ok(pid) = libc::pid_t::try_from(child.id()) {
                // SAFETY: plain system call; the child has not been waited for, so the
                // process id still belongs to it.
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
            child.wait()?;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

/// Write the standard output of a command to a new temporary file
///
/// As in Python, failure of the command itself gives an empty (or partial) file. The caller must
/// delete the file.
pub fn call_temp_output(
    argv: &[OsString],
    cwd: &OsStr,
    file_id: &str,
    suffix: &OsStr,
) -> io::Result<PathBuf> {
    // Python makes a pipe for standard error and never reads it, so a command that writes much
    // there hangs. Discarding the messages has the same result without the hang.
    let mut child = spawn(command(argv, Some(cwd)).stdout(Stdio::piped()).stderr(Stdio::null()))?;
    let prefix =
        if file_id.is_empty() { "meld-tmp".to_owned() } else { format!("meld-tmp-{file_id}") };
    let result = tempfile::create(&prefix, suffix).and_then(|(mut file, path)| {
        if let Some(mut stdout) = child.stdout.take() {
            if let Err(e) = io::copy(&mut stdout, &mut file) {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        }
        Ok(path)
    });
    drop(child.stdout.take());
    reap(child);
    result
}

/// Copy a file to a new temporary file that the caller must delete
pub fn copy_to_temp(source: &Path, suffix: &OsStr) -> io::Result<PathBuf> {
    let mut input = std::fs::File::open(source)?;
    let (mut file, path) = tempfile::create("meld-tmp", suffix)?;
    if let Err(e) = io::copy(&mut input, &mut file) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_command_is_terminated() {
        let start = Instant::now();
        // The trap shows that the signal can be handled, as git does to remove its lock file.
        let dir = std::env::temp_dir().join(format!("oxymeld-vc-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = "trap 'echo x > stopped; exit' TERM; while :; do sleep 0.05; done";
        let args = argv!["bash", "-c", script];
        run_with_limit(&args, dir.as_os_str(), Duration::from_millis(500)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(dir.join("stopped").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn output_of_commands() {
        assert_eq!(output(&argv!["echo", "a"], None).unwrap(), b"a\n");
        assert_eq!(first_line(&argv!["yes"]).unwrap(), b"y\n");
        assert!(output(&argv!["meld-no-such-program"], None).is_err());
        assert!(!call(&argv!["false"], None).unwrap());
        // Much text on standard error; Python hangs here.
        let args = argv!["bash", "-c", "seq 100000 >&2; echo done"];
        let path = call_temp_output(&args, OsStr::new("/"), "x", OsStr::new(".y")).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"done\n");
        std::fs::remove_file(path).unwrap();
    }
}
