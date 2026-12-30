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

//! Opens files with other programs, as the original does (see external.py), and compares which
//! programs are started with which arguments, and which messages are shown.

mod common;

use gtk::prelude::*;
use gtk::{gio, glib, pango};
use oxymeld::{externalhelpers, settings, style};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Create the files, and default programs for them that write their arguments into the log.
fn prepare(dir: &Path, log: &Path) -> Vec<Vec<u8>> {
    std::fs::create_dir_all(dir).unwrap();
    let script = dir.join("my editor");
    let text =
        format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >'{0}.new'; mv '{0}.new' '{0}'\n", log.display());
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let apps = home.join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    let mut defaults = "[Default Applications]\n".to_owned();
    for (name, mime) in [("t", "text/plain"), ("d", "inode/directory"), ("p", "image/png")] {
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nMimeType={mime};\nExec=\"{}\" {name} %u\n",
            script.display()
        );
        std::fs::write(apps.join(format!("{name}.desktop")), entry).unwrap();
        let _ = writeln!(defaults, "{mime}={name}.desktop");
    }
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::write(home.join(".config/mimeapps.list"), defaults).unwrap();

    let names = [&b"a.txt"[..], b"it's a \"file\".txt", b"caf\xe9.txt", "é & <b>.txt".as_bytes()];
    let mut files: Vec<PathBuf> = names.iter().map(|n| dir.join(OsStr::from_bytes(n))).collect();
    files.iter().for_each(|f| std::fs::write(f, "text\n").unwrap());
    std::fs::write(dir.join("empty"), "").unwrap();
    std::fs::write(dir.join("i.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
    let _ = Command::new("mkfifo").arg(dir.join("pipe")).status().unwrap();
    let mut cases = Vec::new();
    let mut add = |command: &str, system: bool, line: i32, file: &Path| {
        let mut case = format!("{command}\t{}\t{line}\t", system as i32).into_bytes();
        case.extend(file.as_os_str().as_bytes());
        cases.push(case);
    };
    let editor = script.to_str().unwrap();
    for file in &files {
        add(editor, false, 3, file);
        add(&format!("'{editor}' -n +{{line}} {{file}}"), false, 3, file);
        add("", true, 3, file);
    }
    let a = files.remove(0);
    add("/does/not/exist", false, 0, &a);
    add("not-a-program 'x' & <b> {file}", false, 0, &a);
    add("gedit -n", false, 0, &a);
    add("/etc/passwd {file}", false, 0, &a);
    for name in ["empty", "i.png", "pipe", ".", "missing"] {
        add(&format!("'{editor}' {{file}}"), false, 0, &dir.join(name));
    }
    cases
}

fn main() {
    common::init();
    let source = env!("CARGO_MANIFEST_DIR");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("external");
    let _ = std::fs::remove_dir_all(&dir);
    let log = dir.join("log");
    let cases = prepare(&dir, &log);

    let mut python = Command::new("python3")
        .args(["-B", &format!("{source}/tests/external.py")])
        .arg(format!("{source}/../../reference/meld-3.24.1"))
        .arg(&log)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = python.stdin.take().unwrap();
    for case in &cases {
        input.write_all(case).unwrap();
        input.write_all(b"\0").unwrap();
    }
    drop(input);
    let expected = String::from_utf8(python.wait_with_output().unwrap().stdout).unwrap();
    let expected: Vec<&str> = expected.split_terminator("--\n").collect();
    assert_eq!(expected.len(), cases.len());

    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let out = Rc::new(RefCell::new(String::new()));
    let messages = out.clone();
    glib::timeout_add_local(Duration::from_millis(20), move || {
        for window in gtk::Window::list_toplevels() {
            if let Some(d) = window.downcast_ref::<gtk::MessageDialog>().filter(|d| d.is_visible())
            {
                let text = |name| d.property::<Option<String>>(name).unwrap_or_default();
                let kind = d.message_type().to_value();
                let kind = glib::EnumValue::from_value(&kind).unwrap().1.value();
                let (text, more) = (text("text"), text("secondary-text"));
                let more = pango::parse_markup(&more, '\0').unwrap().1;
                let _ = writeln!(messages.borrow_mut(), "dialog {text} | {more} | {kind}");
                d.response(gtk::ResponseType::Close);
            }
        }
        glib::ControlFlow::Continue
    });
    let mut differences = Vec::new();
    for (case, expected) in cases.iter().zip(&expected) {
        let parts: Vec<&[u8]> = case.splitn(4, |&b| b == b'\t').collect();
        let text = |i: usize| std::str::from_utf8(parts[i]).unwrap();
        settings::settings().set_string("custom-editor-command", text(0)).unwrap();
        settings::settings().set_boolean("use-system-editor", text(1) == "1").unwrap();
        let file = gio::File::for_path(OsStr::from_bytes(parts[3]));
        externalhelpers::open_files_external(&[file], text(2).parse().unwrap());
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end {
            gtk::main_iteration_do(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Ok(arguments) = std::fs::read(&log) {
            let hex: String = arguments.iter().map(|b| format!("{b:02x}")).collect();
            let _ = writeln!(out.borrow_mut(), "started {hex}");
            std::fs::remove_file(&log).unwrap();
        }
        let got = out.take();
        if got != *expected {
            differences.push((
                String::from_utf8_lossy(case).into_owned(),
                got,
                expected.to_string(),
            ));
        }
    }
    for (case, got, expected) in &differences {
        println!("{case}\n got      {got}\n expected {expected}");
    }
    assert!(differences.is_empty());
    // No zombie processes of the editors remain.
    let children = std::fs::read_to_string("/proc/thread-self/children").unwrap();
    assert_eq!(children.trim(), "");
    println!("{} cases equal", cases.len());
}
