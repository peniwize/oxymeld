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

//! Compares the functions for the names of files on Windows with those of Python.

use oxymeld_core::{misc::shorten_names_of, ospath::nt};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const PATHS: &[&str] = &[
    "",
    ".",
    "..",
    "a",
    "a/b",
    r"a\b\",
    r"a\\b//c",
    r"\",
    "/",
    r"\a",
    r"\a\..\..\b",
    r"..\..\a\.\b\..",
    "C:",
    "C:a",
    r"C:a\..",
    r"C:\",
    "c:/",
    r"C:\a",
    r"c:\A\b.txt",
    "C:/a/b c/ä.txt",
    r"C:\a\.\b\..\c\",
    r"D:\a\b",
    r"\\",
    r"\\server",
    r"\\server\share",
    r"\\server\share\",
    r"\\Server\share\a\b",
    "//server/share/a/c",
    r"\\?\C:\a\b",
    r"\\?\UNC\server\share\a",
    r"\\.\device\a",
    r"\\\a\b",
    "ab:c",
];

const NAMES: &[&[&str]] = &[
    &[r"C:\tmp\foo1", r"C:\tmp\foo2"],
    &[r"C:\tmp\foo1", r"c:\TMP\foo2"],
    &[r"C:\tmp\bar\foo1", "C:/tmp/woo/foo1"],
    &[r"C:\tmp\bar\foo1", r"C:\tmp\woo\foo1", r"C:\tmp\ree\foo1"],
    &[r"C:\tmp\bar\deep\foo", r"C:\tmp\foo"],
    &[r"C:\tmp\foo", r"D:\tmp\foo"],
    &[r"C:\foo", r"C:\foo"],
    &[r"\\server\share\a\foo", r"\\server\share\b\foo"],
    &[r"\\server\share\foo", r"\\server\other\foo"],
    &[r"a\b\c", r"a\d\c"],
    &["nothing in", "common"],
    &["<unnamed>", r"C:\real\path"],
];

fn text(bytes: impl AsRef<[u8]>) -> Value {
    json!(std::str::from_utf8(bytes.as_ref()).unwrap())
}

#[test]
fn same_as_python() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/paths_cases.py");
    let mut python = Command::new("python3")
        .args(["-B", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let given = json!({"paths": PATHS, "names": NAMES}).to_string();
    python.stdin.take().unwrap().write_all(given.as_bytes()).unwrap();
    let output = python.wait_with_output().unwrap();
    assert!(output.status.success());
    let expected: Value = serde_json::from_slice(&output.stdout).unwrap();

    for (i, path) in PATHS.iter().enumerate() {
        let p = path.as_bytes();
        let (drive, root, rest) = nt::splitroot(p);
        let expect = |key: &str| &expected[key][i];
        assert_eq!(&json!([text(drive), text(root), text(rest)]), expect("splitroot"), "{path}");
        let (folder, name) = nt::split(p);
        assert_eq!(&json!([text(folder), text(name)]), expect("split"), "{path}");
        assert_eq!(&text(nt::normpath(p)), expect("normpath"), "{path}");
        for (j, other) in PATHS.iter().enumerate() {
            let joined = text(nt::join(p, other.as_bytes()));
            assert_eq!(joined, expect("join")[j], "{path} + {other}");
        }
    }
    let absolute = expected["absolute"].as_array().unwrap();
    assert!(absolute.len() > 10);
    for (i, path) in absolute.iter().enumerate() {
        for (j, start) in absolute.iter().enumerate() {
            let [p, s] = [path, start].map(|p| nt::normpath(p.as_str().unwrap().as_bytes()));
            assert_eq!(text(nt::relpath(&p, &s)), expected["relpath"][i][j], "{path} from {start}");
        }
    }
    for (names, expected) in NAMES.iter().zip(expected["shorten_names"].as_array().unwrap()) {
        let given: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        assert_eq!(&json!(shorten_names_of(&given, true)), expected, "{names:?}");
    }
}
