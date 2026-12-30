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

//! Compares the parts of the folder comparison that need no window with the original: comparing
//! and copying files, bringing names together, the text in cells, and walking through trees.
//! The other side is in folders.py.

mod common;

use gtk::glib;
use oxymeld::dirdiff::compare::{Comparer, Outcome, Stat};
use oxymeld::dirdiff::scan::{canonical_name, strip, CanonicalListing, ComparisonOptions};
use oxymeld::tree::{on_expanded, previous_next, FileStore, State, TreeRow};
use oxymeld::ui::cellrenderers::{format_date, format_iso_date, format_mode, format_size};
use oxymeld_core::fileops::{copy2, copytree, CopyError};
use pyre::{BytesRegex, Flags};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

fn unhex(text: &str) -> Vec<u8> {
    let byte = |i| u8::from_str_radix(&text[i..i + 2], 16).unwrap();
    (0..text.len()).step_by(2).map(byte).collect()
}

fn unhex_text(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

/// Python's `float.fromhex` for what `float.hex` gives.
fn unhex_float(text: &str) -> f64 {
    let (sign, text) = text.strip_prefix('-').map_or((1.0, text), |t| (-1.0, t));
    let (digits, exponent) = text.strip_prefix("0x").unwrap().split_once('p').unwrap();
    let mantissa = u64::from_str_radix(&digits.replace('.', ""), 16).unwrap();
    let places = digits.split_once('.').map_or(0, |(_, f)| f.len() as i32);
    sign * mantissa as f64 * 2f64.powi(exponent.parse::<i32>().unwrap() - 4 * places)
}

fn compare_files(top: &Path, args: &[&str]) -> String {
    let panes: usize = args[0].parse().unwrap();
    let files: Vec<String> =
        (0..panes).map(|i| format!("{}/cmp/{}_{i}", top.display(), args[1])).collect();
    let stats: Vec<Stat> = files.iter().map(|f| Stat::of(OsStr::new(f)).unwrap()).collect();
    let regex = |p: &&str| BytesRegex::new(&unhex(p), Flags::from_bits(0).unwrap()).unwrap();
    let comparer = Comparer {
        shallow: args[2] == "1",
        apply_text_filters: args[3] == "1",
        ignore_blank_lines: args[4] == "1",
        time_resolution_ns: args[5].parse().unwrap(),
        regexes: args[7..].iter().map(regex).collect(),
    };
    let stats: Vec<&Stat> = stats.iter().collect();
    let outcome = comparer.compare(&files, &stats, &AtomicBool::new(false)).unwrap();
    let again = comparer.compare(&files, &stats, &AtomicBool::new(false)).unwrap();
    assert_eq!(outcome, again, "from the cache");
    use Outcome::*;
    let all = [Same, SameFiltered, DodgySame, DodgyDifferent, Different, FileError];
    all.iter().position(|o| *o == outcome).unwrap().to_string()
}

fn list_names(args: &[&str]) -> String {
    let options =
        ComparisonOptions { ignore_case: args[1] == "1", normalise_encoding: args[2] == "1" };
    let mut listing = CanonicalListing::new(args[0].parse().unwrap(), options);
    for item in args[3].split(',').filter(|i| *i != "-") {
        let (pane, name) = item.split_once(':').unwrap();
        listing.add(pane.parse().unwrap(), &unhex_text(name), ());
    }
    let errors: Vec<_> =
        listing.errors.iter().map(|(p, a, b)| format!("{p},{},{}", hex(a), hex(b))).collect();
    let whitespace: Vec<_> =
        listing.whitespace.iter().map(|(p, a)| format!("{p},{}", hex(a))).collect();
    let row = |row: Vec<(String, Option<()>)>| {
        row.iter().map(|(name, _)| hex(name)).collect::<Vec<_>>().join(",")
    };
    let rows: Vec<_> = listing.into_rows().into_iter().map(row).collect();
    format!("{}|{}|{}", rows.join(";"), errors.join(";"), whitespace.join(";"))
}

fn copy(top: &Path, args: &[&str]) -> String {
    let folder = top.join("copy/rust").join(args[0]);
    let (src, dst) = (folder.join(args[2]), folder.join(args[3]));
    match if args[1] == "copy2" { copy2(&src, &dst) } else { copytree(&src, &dst) } {
        Ok(()) => "ok".to_owned(),
        Err(CopyError::System(code, _)) => code.to_string(),
        Err(_) => "error".to_owned(),
    }
}

fn walk_tree(args: &[&str]) -> String {
    // The rows that Python has at the top are in one row here.
    let root = TreeRow::for_paths(&[""]);
    let store = FileStore::new(1);
    store.set_root(&root);
    let mut rows = Vec::new();
    for item in args[0].split(',') {
        let (parent, flag) = item.split_at(item.len() - 1);
        let row = TreeRow::for_paths(&["file"]);
        let state = if flag == "+" { State::Modified } else { State::Normal };
        row.set_path_state(0, state, false);
        parent.parse::<usize>().map_or(&root, |p| &rows[p]).append(std::slice::from_ref(&row));
        rows.push(row);
    }
    let show = |row: Option<TreeRow>| match row {
        Some(row) if !row.is_root() => {
            row.place()[1..].iter().map(u32::to_string).collect::<Vec<_>>().join(":")
        }
        _ => "-".to_owned(),
    };
    let mut results = vec![args[0].to_owned()];
    for row in &rows {
        let matches = |row: &TreeRow| row.state(0) == Some(State::Modified);
        let (previous, next) = previous_next(row, matches);
        results.push(format!("{},{}", show(previous), show(next)));
    }
    for question in &args[1 + rows.len()..] {
        let (path, _) = question.split_once('>').unwrap();
        let positions = path.split(':').map(|p| p.parse().unwrap());
        let place: Vec<u32> = std::iter::once(0).chain(positions).collect();
        results.push(format!("{path}>{}", show(store.nearest(&place))));
    }
    results.join(" ")
}

/// Folders remain expanded in a folder that is collapsed and expanded again.
fn check_expanding() {
    let row = |name: &str| TreeRow::for_paths(&[name]);
    let (root, a, b, c, d) = (row("root"), row("a"), row("b"), row("c"), row("d"));
    let store = FileStore::new(1);
    store.set_root(&root);
    root.append(&[a.clone(), d.clone()]);
    a.append(std::slice::from_ref(&b));
    b.append(std::slice::from_ref(&c));
    let visible = || {
        let name = |row: TreeRow| row.path(0).unwrap().into_string().unwrap();
        store.visible_rows().map(name).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(visible(), "root");
    assert_eq!(store.position(&c), None);
    assert_eq!(store.reveal(&c), Some(3));
    assert_eq!(visible(), "root a b c d");
    store.collapse(&a);
    assert_eq!(visible(), "root a d");
    // As a view does it, where the handler is called for each entry
    let entries: Vec<_> = (0..3).map(|i| store.list().row(i).unwrap()).collect();
    let handler = |entry: &gtk::TreeListRow| {
        entry.connect_expanded_notify(on_expanded);
    };
    entries.iter().for_each(handler);
    entries[1].set_expanded(true);
    assert_eq!(visible(), "root a b c d");
    (2..4).for_each(|i| handler(&store.list().row(i).unwrap()));
    entries[0].set_expanded(false);
    assert_eq!(visible(), "root");
    entries[0].set_expanded(true);
    assert_eq!(visible(), "root a b c d");
    store.collapse_all(&root);
    store.expand(&root);
    assert_eq!(visible(), "root a d");
    store.expand_all(&root);
    assert_eq!(visible(), "root a b c d");

    // Rows that are removed
    b.remove();
    assert!(!b.is_in_tree() && !c.is_in_tree() && a.is_in_tree());
    assert_eq!(visible(), "root a d");
    root.clear();
    assert!(!a.is_in_tree() && visible() == "root");
}

fn describe(folders: &[PathBuf]) -> Vec<String> {
    let script = format!("{}/tests/folders.py", env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new("python3");
    // The same hash values in each process
    command.env("PYTHONHASHSEED", "1").args(["-B", &script, "list"]).args(folders);
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.split("==\n").skip(1).map(str::to_owned).collect()
}

fn main() {
    common::init();
    glib::set_prgname(Some("folders"));
    check_expanding();
    let name = format!("folders-{}", std::process::id());
    let top = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&top).unwrap();
    let dir = env!("CARGO_MANIFEST_DIR");
    let python = Command::new("python3")
        .args(["-B", &format!("{dir}/tests/folders.py")])
        .args([&format!("{dir}/../../reference/meld-3.24.1"), top.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(python.status.success(), "{}", String::from_utf8_lossy(&python.stderr));

    let cases = std::fs::read_to_string(top.join("cases")).unwrap();
    let mut counts = BTreeMap::<&str, (usize, usize)>::new();
    let mut copied = Vec::new();
    for line in cases.lines() {
        let args: Vec<&str> = line.split(' ').collect();
        let (kind, args) = (args[0], &args[1..]);
        let rest = |n: usize| line.splitn(n + 2, ' ').last().unwrap().to_owned();
        let (expected, actual) = match kind {
            "cmp" => (args[6].to_owned(), compare_files(&top, args)),
            "list" => (args[4].to_owned(), list_names(args)),
            "char" => {
                let name = unhex_text(args[0]);
                let options = ComparisonOptions { ignore_case: true, normalise_encoding: true };
                let key = hex(&canonical_name(&name, options));
                let (lower, space) = (oxymeld::tree::is_lower(&name), strip(&name).is_empty());
                (rest(1), format!("{key} {} {}", lower as i32, space as i32))
            }
            "copy" => {
                copied.push(args[0]);
                (args[4].to_owned(), copy(&top, args))
            }
            "time" => {
                let time = unhex_float(args[0]);
                (rest(1), format!("{} | {}", format_date(time), format_iso_date(time)))
            }
            "size" => (rest(1), format_size(args[0].parse().unwrap())),
            "mode" => (rest(1), format_mode(args[0].parse().unwrap())),
            "tree" => (rest(0), walk_tree(args)),
            _ => unreachable!("{kind}"),
        };
        let (count, failed) = counts.entry(kind).or_default();
        *count += 1;
        if expected != actual {
            *failed += 1;
            if *failed <= 5 {
                println!("{}\n  - {expected}\n  + {actual}", line.get(..300).unwrap_or(line));
            }
        }
    }
    let folders = |side: &str| -> Vec<PathBuf> {
        copied.iter().map(|case| top.join("copy").join(side).join(case)).collect()
    };
    let mut wrong_copies = 0;
    let sides = describe(&folders("python")).into_iter().zip(describe(&folders("rust")));
    for (case, (expected, actual)) in copied.iter().zip(sides) {
        if expected != actual {
            wrong_copies += 1;
            println!("files after copying in case {case}");
            let both = expected.lines().zip(actual.lines()).filter(|(a, b)| a != b).take(3);
            both.for_each(|(a, b)| println!("  - {a}\n  + {b}"));
        }
    }
    let summary: Vec<_> = counts.iter().map(|(k, (n, _))| format!("{n} {k}")).collect();
    let failed = counts.values().map(|c| c.1).sum::<usize>() + wrong_copies;
    if failed > 0 {
        println!("{failed} cases differ ({}); see {}", summary.join(", "), top.display());
        std::process::exit(1);
    }
    let _ = Command::new("chmod").args(["-R", "u+rwX"]).arg(&top).status();
    std::fs::remove_dir_all(&top).unwrap();
    println!("cases equal: {}", summary.join(", "));
}
