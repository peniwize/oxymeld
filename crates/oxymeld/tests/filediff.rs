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

//! Does the same with file comparisons as the original (see filediff.py), and compares texts,
//! changes, highlighting, actions and messages after each operation.

mod common;

use gtk::gio;
use gtk::prelude::*;
use oxymeld::filediff::{FileComparisonMode, FileDiff};
use oxymeld::melddoc::MeldDocExt;
use oxymeld::settings;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SEEDS: u32 = 6;
const OPERATIONS: u32 = 120;

/// Handle all events and run all tasks.
fn spin(doc: &FileDiff) {
    let scheduler = &doc.implementation().base().unwrap().scheduler;
    let mut end = Instant::now() + Duration::from_millis(10);
    loop {
        let mut busy = false;
        while gtk::events_pending() {
            gtk::main_iteration();
            busy = true;
        }
        if scheduler.tasks_pending() {
            scheduler.iteration();
            busy = true;
        }
        if busy {
            end = Instant::now() + Duration::from_millis(5);
        } else if Instant::now() > end {
            return;
        }
    }
}

fn tagged(buffer: &gtk::TextBuffer, name: &str) -> Vec<i32> {
    let tag = buffer.tag_table().unwrap().lookup(name).unwrap();
    let mut place = buffer.start_iter();
    let mut out = Vec::new();
    if place.starts_tag(Some(&tag)) {
        out.push(0);
    }
    while place.forward_to_tag_toggle(Some(&tag)) {
        out.push(place.offset());
    }
    out
}

/// The offsets of dimmed characters, except those of line ends, where it is not visible.
fn dimmed(buffer: &gtk::TextBuffer, text: &str) -> Vec<i32> {
    let text: Vec<char> = text.chars().collect();
    let toggles = tagged(buffer, "dimmed");
    let ranges = toggles.as_chunks().0.iter().flat_map(|&[start, end]| start..end);
    ranges.filter(|&i| !matches!(text[i as usize], '\r' | '\n')).collect()
}

fn messages(widget: &gtk::Widget, found: &mut Vec<Vec<String>>) {
    if widget.type_().name() == "MsgAreaController" {
        found.push(Vec::new());
    }
    if let (Some(label), Some(last)) = (widget.downcast_ref::<gtk::Label>(), found.last_mut()) {
        last.push(label.text().into());
    }
    if let Some(container) = widget.downcast_ref::<gtk::Container>() {
        container.forall(|child| messages(child, found));
    }
}

fn show(doc: &FileDiff, folder: &str) -> Vec<String> {
    let mut out = Vec::new();
    let panes = doc.implementation().base().unwrap().num_panes.get();
    for i in 0..panes {
        let buffer = doc.buffer(i);
        let (start, end) = buffer.bounds();
        let text = buffer.text(&start, &end, false).unwrap();
        out.push(format!("text {}", json!(text.as_str())));
        let cursor = buffer.iter_at_offset(buffer.cursor_position());
        let view = doc.view(i);
        out.push(format!(
            "pane {i} {} {} {} {} {} {} {:?} {:?}",
            buffer.is_modified() as i32,
            view.is_editable() as i32,
            cursor.line(),
            cursor.line_offset(),
            buffer.has_selection() as i32,
            view.is_focus() as i32,
            tagged(buffer.upcast_ref(), "inline"),
            dimmed(buffer.upcast_ref(), &text),
        ));
    }
    let (changes, cursor) = doc.comparison_state();
    let changes: Vec<Value> = changes
        .into_iter()
        .map(|(a, b)| {
            let [a, b] = [a, b].map(|c| {
                c.map(|c| json!([c.tag.as_str(), c.start_a, c.end_a, c.start_b, c.end_b]))
            });
            json!([a, b])
        })
        .collect();
    out.push(format!("changes {}", json!(changes)));
    out.push(format!("cursor {}", json!(cursor)));
    let actions = &doc.implementation().base().unwrap().view_action_group;
    let mut names = actions.list_actions();
    names.sort();
    names.retain(|n| actions.is_action_enabled(n));
    out.push(format!("actions {}", names.join(" ")));
    let mut found = Vec::new();
    messages(doc.upcast_ref(), &mut found);
    out.push(format!("messages {}", json!(found)).replace(folder, "DIR"));
    out.push(format!("label {}", json!(doc.label_text())).replace(folder, "DIR"));
    out
}

fn number(value: &Value) -> i32 {
    value.as_i64().unwrap() as i32
}

fn run(doc: &FileDiff, op: &Value) {
    let buffer = || doc.buffer(number(&op[1]) as usize);
    match op[0].as_str().unwrap() {
        "insert" => {
            let buffer = buffer();
            buffer.begin_user_action();
            buffer.insert(&mut buffer.iter_at_offset(number(&op[2])), op[3].as_str().unwrap());
            buffer.end_user_action();
        }
        "delete" => {
            let buffer = buffer();
            let [mut start, mut end] = [2, 3].map(|i| buffer.iter_at_offset(number(&op[i])));
            buffer.delete(&mut start, &mut end);
        }
        "cursor" => {
            let buffer = buffer();
            let [start, end] = [2, 3].map(|i| buffer.iter_at_offset(number(&op[i])));
            buffer.select_range(&start, &end);
        }
        "focus" => doc.view(number(&op[1]) as usize).grab_focus(),
        "blanks" => doc.set_ignore_blank_lines(op[1].as_bool().unwrap()),
        "action" => {
            let actions = &doc.implementation().base().unwrap().view_action_group;
            actions.activate_action(op[1].as_str().unwrap(), None);
        }
        "wait" => {
            let end = Instant::now() + Duration::from_millis(100);
            while Instant::now() < end {
                gtk::main_iteration_do(false);
            }
        }
        op => panic!("operation {op}"),
    }
}

/// Normalise JSON, which Python writes with other spaces and escapes.
fn normalise(line: &str) -> String {
    match line.split_once(' ') {
        Some((name @ ("text" | "changes" | "cursor" | "messages" | "label"), value)) => {
            format!("{name} {}", serde_json::from_str::<Value>(value).unwrap())
        }
        _ => line.to_owned(),
    }
}

/// Compare one run.  Returns the number of operations.
fn check(output: &str, folder: &Path) -> Result<usize, String> {
    let folder_name = folder.to_str().unwrap();
    let mut steps: Vec<(Value, Vec<String>)> = Vec::new();
    for line in output.lines() {
        match line.strip_prefix('>') {
            Some(op) => steps.push((serde_json::from_str(op).unwrap(), Vec::new())),
            None => steps.last_mut().unwrap().1.push(normalise(line)),
        }
    }
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_default_size(900, 600);
    let (open, _) = &steps[0];
    let contents = open[2].as_array().unwrap();
    let mode = match open[1].as_str().unwrap() {
        "merge" => FileComparisonMode::AutoMerge,
        _ => FileComparisonMode::Compare,
    };
    let files: Vec<_> = contents
        .iter()
        .zip(["a.py", "b.py", "c.py"])
        .map(|(content, name)| {
            let path = folder.join(name);
            std::fs::write(&path, content.as_str().unwrap()).unwrap();
            Some(gio::File::for_path(path))
        })
        .collect();
    let doc = FileDiff::new(contents.len(), mode);
    window.add(&doc);
    doc.show();
    window.show();
    window.present();
    while !window.is_active() {
        gtk::main_iteration_do(false);
    }
    doc.set_files(&files, &[]);
    while !doc.implementation().base().unwrap().scheduler.tasks_pending() {
        gtk::main_iteration_do(false);
    }
    if std::env::var_os("LEAK").is_some() {
        for stage in ["new", "shown"] {
            let window = gtk::Window::new(gtk::WindowType::Toplevel);
            let doc = FileDiff::new(contents.len(), mode);
            let weak = doc.downgrade();
            window.add(&doc);
            if stage == "shown" {
                doc.show();
                window.show();
                spin(&doc);
            }
            window.remove(&doc);
            eprintln!("{stage}: {} references", doc.ref_count());
            drop(doc);
            unsafe { window.destroy() };
            for _ in 0..50 {
                gtk::main_iteration_do(false);
            }
            eprintln!("{stage}: alive {}", weak.upgrade().is_some());
        }
    }
    let mut history = Vec::new();
    let mut result = Ok(steps.len());
    for (i, (op, expected)) in steps.iter().enumerate() {
        if i > 0 {
            run(&doc, op);
        }
        if op[0] != "wait" && expected.is_empty() {
            // The state is printed only after "wait", which follows.
            continue;
        }
        spin(&doc);
        let state: Vec<String> = show(&doc, folder_name).iter().map(|l| normalise(l)).collect();
        if state != *expected {
            let differences: Vec<String> = expected
                .iter()
                .zip(&state)
                .filter(|(a, b)| a != b)
                .map(|(a, b)| format!("python {a}\nrust   {b}"))
                .collect();
            let last = history.last().cloned().unwrap_or_default();
            result = Err(format!(
                "step {i} {op}\n{}\nbefore: {last}\nexpected:\n{}",
                differences.join("\n"),
                expected.join("\n")
            ));
            break;
        }
        history.push(format!("{op}\n{}", state.join("\n")));
    }
    // Closing must free everything, or the memory of each closed tab would be lost.
    let weak = doc.downgrade();
    window.remove(&doc);
    drop(doc);
    unsafe { window.destroy() };
    let end = Instant::now() + Duration::from_millis(500);
    while weak.upgrade().is_some() && Instant::now() < end {
        gtk::main_iteration_do(false);
    }
    if result.is_ok() && weak.upgrade().is_some() {
        return Err("the comparison has not been freed".into());
    }
    result
}

fn main() {
    common::init();
    oxymeld::register_resources().unwrap();
    oxymeld::style::add_search_path();
    settings::create_settings().unwrap();
    gtk::IconTheme::default().unwrap().add_resource_path("/io/github/peniwize/Oxymeld/icons");
    settings::settings().set_boolean("ignore-blank-lines", false).unwrap();
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let folder = std::env::temp_dir().join(format!("meld-filediff-{}", std::process::id()));
    let mut wm = Command::new("openbox").arg("--sm-disable").stderr(Stdio::null()).spawn().unwrap();

    let first: u32 = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let seeds = if std::env::var_os("SEED").is_some() { first..first + 1 } else { 1..SEEDS + 1 };
    let start = |seed: u32| {
        let folder = folder.join(format!("python{seed}/x"));
        std::fs::create_dir_all(&folder).unwrap();
        // Each with its own display, because only one window can have the focus.
        Command::new(format!("{root}/tools/headless.sh"))
            .args(["python3", "-B", &format!("{root}/crates/oxymeld/tests/filediff.py")])
            .arg(format!("{root}/reference/meld-3.24.1"))
            .args([seed.to_string(), OPERATIONS.to_string()])
            .arg(folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut failed = false;
    let mut count = 0;
    let seeds: Vec<u32> = seeds.collect();
    for seeds in seeds.chunks(4) {
        let runs: Vec<_> = seeds.iter().map(|&seed| (seed, start(seed))).collect();
        for (seed, python) in runs {
            let output = python.wait_with_output().unwrap();
            assert!(output.status.success(), "python failed");
            let folder = folder.join(format!("rust{seed}/x"));
            std::fs::create_dir_all(&folder).unwrap();
            match check(std::str::from_utf8(&output.stdout).unwrap(), &folder) {
                Ok(steps) => count += steps,
                Err(error) => {
                    eprintln!("seed {seed}: {error}");
                    failed = true;
                }
            }
        }
    }
    let _ = wm.kill();
    let _ = wm.wait();
    let _ = std::fs::remove_dir_all(&folder);
    if failed {
        std::process::exit(1);
    }
    println!("{count} operations gave the same results");
}
