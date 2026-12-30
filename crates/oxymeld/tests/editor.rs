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

//! Compares the parsing of editor commands with the original (see editor.py).

use oxymeld::externalhelpers::make_custom_editor_command;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::process::Command;

fn unhex(text: &str) -> OsString {
    let digits = &text[1..];
    let byte = |i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap();
    OsString::from_vec((0..digits.len()).step_by(2).map(byte).collect())
}

#[test]
fn commands() {
    gtk::glib::log_set_writer_func(|_, _| gtk::glib::LogWriterOutput::Handled);
    let dir = env!("CARGO_MANIFEST_DIR");
    let output = Command::new("python3")
        .args(["-B", &format!("{dir}/tests/editor.py")])
        .arg(format!("{dir}/../../reference/meld-3.24.1"))
        .args(["1", "100000"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let (mut parsed, mut errors, mut unsupported) = (0, 0, 0);
    for case in String::from_utf8(output.stdout).unwrap().lines() {
        let mut parts = case.split(' ');
        let command = unhex(parts.next().unwrap()).into_string().unwrap();
        let path = unhex(parts.next().unwrap());
        let line = parts.next().unwrap().parse().unwrap();
        let expected: Vec<_> = parts.collect();
        let got = make_custom_editor_command(&command, &path, line);
        let context = || format!("{command:?} {path:?} {line}");
        if expected == ["error"] {
            assert!(got.is_err(), "{}: {got:?}", context());
            errors += 1;
            continue;
        }
        let expected: Vec<_> = expected.into_iter().map(unhex).collect();
        match got {
            Ok(got) => {
                assert_eq!(got, expected, "{}", context());
                parsed += 1;
            }
            // Fields in format specifiers, and number formats that make no sense for lines
            Err(error) => {
                let spec = error.split('\'').nth(1).unwrap_or_default();
                let known = spec.contains(['{', 'b', 'c', 'e', 'f', 'g', 'n', 'o', 'x']);
                assert!(error.starts_with("Unsupported") && known, "{}: {error}", context());
                unsupported += 1;
            }
        }
    }
    println!("{parsed} equal, {errors} errors in both, {unsupported} not supported");
    assert!(parsed > 50000 && errors > 10000 && unsupported < 5000);
}
