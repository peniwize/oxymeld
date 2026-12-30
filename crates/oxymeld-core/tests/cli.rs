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

//! Compares the command line parser with the original one.

use oxymeld_core::optparse::{Options, Parsed, Parser};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// What `MeldApp.parse_args` goes on to open; "recent" files are given as URIs in Python.
fn opened(parsed: &Parsed) -> Value {
    let Options { label, auto_compare, auto_merge, comparison_file, diff, .. } = &parsed.options;
    let single = (parsed.args.len() == 1 && parsed.args[0].ends_with(".meldcmp"))
        .then(|| parsed.args[0].clone());
    if let Some(file) = comparison_file.clone().filter(|f| !f.is_empty()).or(single) {
        return json!([["recent", format!("file://{file}")]]);
    }
    let mut out = vec![];
    let all = [&parsed.args].into_iter().chain(diff).filter(|c| !c.is_empty());
    for (i, files) in all.enumerate() {
        out.push(json!([files, auto_compare, *auto_merge && i == 0]));
        if i == 0 && !label.is_empty() {
            out.push(json!(["labels", label]));
        }
    }
    json!(out)
}

#[test]
fn same_as_python() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let argument_lists: Vec<Vec<&str>> = [
        "",
        "a",
        "a b",
        "a b c",
        "a b c d",
        "--help",
        "-h",
        "--version",
        "--help --version",
        "--version bad --nope",
        "--nope",
        "--nope=1",
        "-x",
        "-nx",
        "-na a b",
        "-n -a a b",
        "-L one -L two a b",
        "-Lone a b",
        "-nLone a b",
        "--label=one a b",
        "--label one a b",
        "--lab one a b",
        "--l=one a b",
        "--label",
        "-L",
        "-nL",
        "--auto a b",
        "--auto-m a b c",
        "--auto-merge a b",
        "--auto-merge a b c",
        "--auto-merge /tmp b c",
        "--newtab=1 a",
        "-o out a b c",
        "--output=out a b c",
        "--output= a b c",
        "-o",
        "a b --output out c",
        "a -o out b -L x c",
        "-- -a -b",
        "a -- --help b",
        "- a",
        "-u a b",
        "--unified a b",
        "--diff a b",
        "--diff a b --diff c d e",
        "--diff",
        "--diff a b c d",
        "--diff --newtab",
        "--diff a b -n",
        "x y --diff a b",
        "--diff=a b",
        "--dif a b",
        "--diff a b -- c d",
        "--diff - b",
        "--comparison-file /x.meldcmp",
        "/x.meldcmp",
        "--comp /x.meldcmp a",
        "-a -a a",
        "--ver",
        "--v",
        "--n a",
        "--a a",
        "--he",
        "--=x",
        "--h -x",
        "-hx",
        "-hn",
        "--auto-compare --auto-merge a b c d",
        "a --newtab -Lé b",
        "-é",
        "--é",
    ]
    .iter()
    .map(|s| s.split(' ').filter(|a| !a.is_empty()).collect())
    .collect();
    let mut cases = vec![];
    for args in &argument_lists {
        cases.push((80, args.clone()));
    }
    for columns in [1, 20, 24, 30, 37, 45, 52, 61, 70, 100, 200] {
        cases.push((columns, vec!["--help"]));
    }

    let mut python = Command::new(format!("{dir}/../../tools/headless.sh"))
        .args(["python3", "-B", &format!("{dir}/tests/cli_cases.py")])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Xvfb, dbus-run-session and python3 are needed for this test");
    let input: String =
        cases.iter().map(|(columns, args)| format!("{}\n", json!([columns, args]))).collect();
    python.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = String::from_utf8(python.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(out.lines().count(), cases.len(), "{out}");

    let is_dir = |arg: &str| std::path::Path::new(arg).is_dir();
    for ((columns, args), line) in cases.iter().zip(out.lines()) {
        let expected: Value = serde_json::from_str(line).unwrap();
        let args: Vec<_> = args.iter().map(|a| a.to_string()).collect();
        let parsed = Parser::new("meld", "3.24.1").with_columns(*columns).parse(&args, is_dir);
        let context = format!("{args:?} at {columns} columns");
        for (got, want) in parsed.messages.iter().zip(expected["printed"].as_array().unwrap()) {
            assert_eq!(got, want.as_str().unwrap(), "{context}");
        }
        assert_eq!(json!(parsed.messages), expected["printed"], "{context}");
        assert_eq!(json!(parsed.exit_status), expected["status"], "{context}");
        if parsed.exit_status.is_none() {
            assert_eq!(opened(&parsed), expected["opened"], "{context}");
        }
    }
}
