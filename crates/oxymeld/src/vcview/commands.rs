// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vcview.py` of Meld 3.24.1.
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

//! Running version control commands, and showing in the console what they print.

use super::scan::error_text;
use super::VcView;
use crate::dirdiff::update::SLICE;
use crate::misc::error_dialog;
use gtk::glib::{self, markup_escape_text, WeakRef};
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use oxymeld_core::fileops::strerror;
use oxymeld_core::task::{pause, Step};
use oxymeld_vc::ospath::{isdir, relpath};
use oxymeld_vc::VcError;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long to wait for more output after a command has ended.  A process that it has left behind
/// can keep the pipes open, such as the shared connection of `ssh`.  The original waits forever.
const GRACE: Duration = Duration::from_millis(500);

/// The text view with the commands and what they print.
pub(super) struct Console {
    view: gtk::TextView,
    command: gtk::TextTag,
    output: gtk::TextTag,
    error: gtk::TextTag,
    end: gtk::TextMark,
}

impl Console {
    pub fn new(view: &gtk::TextView) -> Option<Self> {
        let buffer = view.buffer()?;
        let tag = |name: &str| {
            let tag = gtk::TextTag::new(Some(name));
            buffer.tag_table()?.add(&tag).then_some(tag)
        };
        let (command, output, error) = (tag("command")?, tag("output")?, tag("error")?);
        command.set_weight(glib::translate::IntoGlib::into_glib(pango::Weight::Bold));
        error.set_foreground(Some("#cc0000"));
        let end = buffer.create_mark(None, &buffer.end_iter(), false)?;
        Some(Console { view: view.clone(), command, output, error, end })
    }

    fn write(&self, text: &str, tag: &gtk::TextTag) {
        let Some(buffer) = self.view.buffer().filter(|_| !text.is_empty()) else { return };
        let start = buffer.end_iter().offset();
        buffer.insert(&mut buffer.end_iter(), text);
        buffer.apply_tag(tag, &buffer.iter_at_offset(start), &buffer.end_iter());
        self.view.scroll_mark_onscreen(&self.end);
    }

    pub fn command(&self, text: &str) {
        self.write(text, &self.command);
    }

    pub fn output(&self, text: &str) {
        self.write(text, &self.output);
    }

    pub fn error(&self, text: &str) {
        self.write(text, &self.error);
    }
}

/// Makes text of the output of a program as Python does: all kinds of line ends become "\n".
/// But what is not UTF-8 is replaced, instead of being an error.
#[derive(Default)]
struct Decoder {
    /// The start of a character that is not complete yet
    pending: Vec<u8>,
    after_return: bool,
}

impl Decoder {
    fn decode(&mut self, bytes: &[u8], is_end: bool) -> String {
        self.pending.extend_from_slice(bytes);
        let mut text = String::with_capacity(self.pending.len());
        let mut rest = &self.pending[..];
        while let Err(error) = std::str::from_utf8(rest) {
            let (valid, invalid) = rest.split_at(error.valid_up_to());
            text.push_str(&String::from_utf8_lossy(valid));
            rest = match error.error_len() {
                Some(length) => &invalid[length..],
                None if is_end => &[],
                None => {
                    rest = invalid;
                    break;
                }
            };
            text.push(char::REPLACEMENT_CHARACTER);
        }
        if let Ok(valid) = std::str::from_utf8(rest) {
            text.push_str(valid);
            rest = &[];
        }
        self.pending = rest.to_vec();

        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            let is_second_half = c == '\n' && self.after_return;
            self.after_return = c == '\r';
            match c {
                '\n' if is_second_half => {}
                '\r' => out.push('\n'),
                // GTK does not accept it in a text.
                '\0' => out.push(char::REPLACEMENT_CHARACTER),
                c => out.push(c),
            }
        }
        out
    }
}

enum Chunk {
    Output(Vec<u8>),
    Error(Vec<u8>),
}

/// Pass on all that can be read, in another thread.
fn read_in_thread(
    mut pipe: impl Read + Send + 'static,
    sender: mpsc::SyncSender<Chunk>,
    chunk: fn(Vec<u8>) -> Chunk,
) -> io::Result<()> {
    let run = move || {
        let mut buffer = [0; 16384];
        loop {
            match pipe.read(&mut buffer) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Ok(length) if length > 0 => {
                    if sender.send(chunk(buffer[..length].to_vec())).is_err() {
                        return;
                    }
                }
                _ => return,
            }
        }
    };
    std::thread::Builder::new().name("meld-command".to_owned()).spawn(run)?;
    Ok(())
}

/// Python's `Popen.returncode`
fn status_number(status: ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| -status.signal().unwrap_or(0))
}

/// A command that is running.
struct Process {
    child: Child,
    receiver: mpsc::Receiver<Chunk>,
    output: Vec<u8>,
    errors: Decoder,
    exited: Option<(ExitStatus, Instant)>,
}

impl Process {
    fn start(words: &[OsString], folder: &Path) -> io::Result<Self> {
        let (program, args) = words.split_first().ok_or(io::ErrorKind::InvalidInput)?;
        let mut child = Command::new(program)
            .args(args)
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Closed, so that nothing waits for input.
        drop(child.stdin.take());
        let (sender, receiver) = mpsc::sync_channel(64);
        let start = || {
            if let (Some(output), Some(errors)) = (child.stdout.take(), child.stderr.take()) {
                read_in_thread(output, sender.clone(), Chunk::Output)?;
                read_in_thread(errors, sender, Chunk::Error)?;
            }
            Ok(())
        };
        if let Err(error) = start() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let (output, errors) = (Vec::new(), Decoder::default());
        Ok(Process { child, receiver, output, errors, exited: None })
    }

    /// Wait for a short time.  Returns what has been printed as errors, and the exit status at
    /// the end.
    fn step(&mut self, limit: Duration) -> io::Result<(String, Option<ExitStatus>)> {
        let mut text = String::new();
        let mut is_closed = false;
        let mut wait = limit;
        // At most as many as fit in the channel, so that this ends if there is always more
        for _ in 0..64 {
            match self.receiver.recv_timeout(wait) {
                Ok(Chunk::Output(bytes)) => self.output.extend(bytes),
                Ok(Chunk::Error(bytes)) => text += &self.errors.decode(&bytes, false),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    is_closed = true;
                    break;
                }
            }
            wait = Duration::ZERO;
            if let Some((_, since)) = &mut self.exited {
                *since = Instant::now();
            }
        }
        if self.exited.is_none() {
            self.exited = self.child.try_wait()?.map(|status| (status, Instant::now()));
        }
        match self.exited {
            Some((status, since)) if is_closed || since.elapsed() > GRACE => {
                text += &self.errors.decode(&[], true);
                Ok((text, Some(status)))
            }
            None if is_closed => {
                // It has closed its output, but goes on.
                std::thread::sleep(limit);
                Ok((text, None))
            }
            _ => Ok((text, None)),
        }
    }
}

/// Python's `"%s" % shelljoin(words)`, which is only for display.
fn join_words(words: &[OsString]) -> String {
    let quote = |word: &OsString| {
        let word = word.to_string_lossy();
        let is_space = |c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c);
        // With one part only there can still be spaces around it.
        let parts = word.split(is_space).filter(|part| !part.is_empty()).count();
        if parts > 1 {
            format!("\"{word}\"")
        } else {
            word.into_owned()
        }
    };
    words.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// A command that is waiting or running.  When this is dropped before the end, because the user
/// stops the task or closes the tab, the command is terminated.
struct Task {
    view: WeakRef<VcView>,
    words: Vec<OsString>,
    folder: PathBuf,
    refresh: bool,
    process: Option<Process>,
}

impl Task {
    fn write(&self, f: impl FnOnce(&Console)) {
        if let Some(console) = self.view.upgrade().as_ref().and_then(|v| v.imp().console.get()) {
            f(console);
        }
    }

    /// Returns whether the command is running.
    fn start(&mut self) -> bool {
        let folder = self.folder.to_string_lossy();
        let message = format!("{} (in {folder})\n", join_words(&self.words));
        self.write(|console| console.command(&message));
        match Process::start(&self.words, &self.folder) {
            Ok(process) => {
                self.process = Some(process);
                true
            }
            Err(error) => {
                // Like the text of Python's exception
                let culprit = match self.words.first() {
                    Some(program) if isdir(self.folder.as_os_str()) => program.as_os_str(),
                    _ => self.folder.as_os_str(),
                };
                let culprit = pyre::repr_str(&culprit.to_string_lossy());
                let number = error.raw_os_error().unwrap_or(0);
                let error = format!("[Errno {number}] {}: {culprit}", strerror(&error));
                let text = format!("While running '{message}'\nError: {error}");
                // Later, because tasks must not wait for a dialog.
                glib::idle_add_local_once(move || {
                    error_dialog("Error running command", &markup_escape_text(&text));
                });
                self.finish(1, "");
                false
            }
        }
    }

    /// Returns whether the command is still running.
    fn step(&mut self, limit: Duration) -> bool {
        let Some(process) = &mut self.process else { return false };
        let (mut errors, status) = match process.step(limit) {
            Ok(result) => result,
            Err(error) => (format!("{error}\n"), Some(ExitStatus::from_raw(1 << 8))),
        };
        let status = status.map(status_number);
        if let Some(number @ (..=-1 | 1..)) = status {
            errors += &format!("Exit code: {number}\n");
        }
        self.write(|console| console.error(&errors));
        let Some(status) = status else { return true };
        if let Some(mut process) = self.process.take() {
            let output = std::mem::take(&mut process.output);
            self.finish(status, &Decoder::default().decode(&output, true));
        }
        false
    }

    fn finish(&self, status: i32, output: &str) {
        self.write(|console| console.output(&format!("{output}\n")));
        let Some(view) = self.view.upgrade() else { return };
        if status != 0 {
            view.imp().console_vbox.show();
        }
        if self.refresh {
            view.refresh_partial(self.folder.as_os_str());
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        let Some(Process { mut child, .. }) = self.process.take() else { return };
        // SAFETY: the process has not been waited for, so that the number still belongs to it.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let program = self.words.first().map(|p| p.to_string_lossy().into_owned());
        let program = program.unwrap_or_default();
        self.write(|console| console.error(&format!("killing '{program}'\n")));
        let view = self.view.clone();
        // Wait for its end without blocking, as it can take time or ignore the signal.
        glib::timeout_add_local(Duration::from_millis(10), move || {
            let Ok(status) = child.try_wait() else { return glib::ControlFlow::Break };
            let Some(status) = status else { return glib::ControlFlow::Continue };
            let text = format!("killed (status was '{}')\n", status_number(status));
            if let Some(console) = view.upgrade().as_ref().and_then(|v| v.imp().console.get()) {
                console.error(&text);
            }
            glib::ControlFlow::Break
        });
    }
}

impl VcView {
    fn new_command(
        &self,
        command: &[OsString],
        files: &[PathBuf],
        refresh: bool,
        folder: &Path,
    ) -> Task {
        let files = files.iter().map(|f| relpath(f.as_os_str(), folder.as_os_str()));
        Task {
            view: self.downgrade(),
            words: command.iter().cloned().chain(files).collect(),
            folder: folder.to_owned(),
            refresh,
            process: None,
        }
    }

    /// Run a command as a task, i.e. after those that are still running.
    pub(super) fn run_command(
        &self,
        command: &[OsString],
        files: &[PathBuf],
        refresh: bool,
        folder: &Path,
    ) {
        let mut task = self.new_command(command, files, refresh, folder);
        self.imp().base.scheduler.add_coroutine(async move {
            if task.start() {
                while task.step(SLICE) {
                    pause(Step::More).await;
                }
            }
        });
    }

    /// Run a command and wait until it has ended.
    pub(super) fn run_command_now(
        &self,
        command: &[OsString],
        files: &[PathBuf],
        refresh: bool,
        folder: &Path,
    ) {
        let mut task = self.new_command(command, files, refresh, folder);
        if task.start() {
            while task.step(Duration::from_millis(100)) {}
        }
    }

    /// Tell the user why something has not been done.
    pub(super) fn show_error(&self, error: &VcError) {
        if let Some(console) = self.imp().console.get() {
            console.error(&format!("{}\n", error_text(error).trim_end()));
            self.imp().console_vbox.show();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_in_parts() {
        let bytes = "a\r\nb\rc\n\n\rä€🎉\0".as_bytes();
        for size in 1..6 {
            let mut decoder = Decoder::default();
            let mut text = String::new();
            for part in bytes.chunks(size) {
                text += &decoder.decode(part, false);
            }
            text += &decoder.decode(b"", true);
            assert_eq!(text, "a\nb\nc\n\n\nä€🎉\u{fffd}");
        }
        let mut decoder = Decoder::default();
        assert_eq!(decoder.decode(b"a\xffb\xc3", false), "a\u{fffd}b");
        assert_eq!(decoder.decode(b"", true), "\u{fffd}");
    }

    #[test]
    fn words_for_display() {
        let words = ["git", "a b", " c ", "", "\n", "d\te"].map(OsString::from);
        assert_eq!(join_words(&words), "git \"a b\"  c   \n \"d\te\"");
    }
}
