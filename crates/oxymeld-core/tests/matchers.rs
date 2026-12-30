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

//! Compares the matchers with the original Python code on random input.

use oxymeld_core::matchers::diffutil::{ChunkChanges, Differ, MergedChunk};
use oxymeld_core::matchers::merge::{merge_2_files, merge_3_files};
use oxymeld_core::matchers::myers::*;
use serde_json::{json, Value};
use std::process::Command;

fn cases(seed: u32, count: u32) -> Vec<Value> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/matcher_cases.py");
    let out = Command::new("python3")
        .args(["-B", script, &seed.to_string(), &count.to_string()])
        .output()
        .expect("python3 is needed for this test");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    let cases: Vec<_> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(cases.len(), count as usize);
    cases
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_owned()).collect()
}

fn chars(v: &Value) -> Vec<char> {
    v.as_str().unwrap().chars().collect()
}

fn points(v: &Value) -> Vec<(usize, usize)> {
    let item = |p: &Value, i: usize| p[i].as_u64().unwrap() as usize;
    v.as_array().unwrap().iter().map(|p| (item(p, 0), item(p, 1))).collect()
}

fn blocks_json(blocks: &[MatchingBlock]) -> Value {
    blocks.iter().map(|b| json!([b.a, b.b, b.len])).collect()
}

fn chunk_json(c: &DiffChunk) -> Value {
    json!([c.tag.as_str(), c.start_a, c.end_a, c.start_b, c.end_b])
}

fn chunks_json(chunks: impl IntoIterator<Item = DiffChunk>) -> Value {
    chunks.into_iter().map(|c| chunk_json(&c)).collect()
}

fn opt_chunk(c: Option<DiffChunk>) -> Value {
    c.as_ref().map_or(Value::Null, chunk_json)
}

fn merged_json(c: &MergedChunk) -> Value {
    json!([opt_chunk(c.0), opt_chunk(c.1)])
}

fn changes_json(changes: &ChunkChanges) -> Value {
    let sorted = |set: &std::collections::HashSet<MergedChunk>| {
        let mut keys: Vec<_> = set.iter().map(|c| merged_json(c).to_string()).collect();
        keys.sort();
        json!(keys)
    };
    json!([
        sorted(&changes.removed),
        sorted(&changes.added),
        changes.modified.as_ref().map(|c| merged_json(c).to_string()),
    ])
}

fn pairs(n: usize) -> Vec<(usize, usize)> {
    match n {
        2 => vec![(1, 0), (0, 1)],
        3 => vec![(1, 0), (1, 2), (0, 1), (2, 1)],
        _ => vec![],
    }
}

/// Compare everything that can be asked; `expected` also holds the random query ranges.
fn check_state(differ: &Differ, texts: &[Vec<String>], expected: &Value) {
    let n = texts.len();
    let diffs: Value = differ.diffs.iter().map(|d| chunks_json(d.iter().copied())).collect();
    assert_eq!(diffs, expected["diffs"], "diffs");
    let merged: Value = differ.all_changes().iter().map(merged_json).collect();
    assert_eq!(merged, expected["merged"], "merged");
    assert_eq!(json!(differ.conflicts), expected["conflicts"], "conflicts");
    for (pane, text) in texts.iter().enumerate() {
        for line in 0..text.len() + 3 {
            let (cur, prev, next) = differ.locate_chunk(pane, line as i64);
            let got = json!([cur, prev, next]);
            assert_eq!(got, expected["lines"][pane][line], "locate_chunk({pane}, {line})");
        }
    }
    for q in expected["queries"].as_array().unwrap() {
        let (from, to) = (q[0].as_u64().unwrap() as usize, q[1].as_u64().unwrap() as usize);
        let arg = |i: usize| q[2][i].as_i64().unwrap();
        let some = differ.pair_changes_in(from, to, (arg(0), arg(1)), (arg(2), arg(3)));
        assert_eq!(chunks_json(some), q[3], "pair_changes_in {q}");
        assert_eq!(chunks_json(differ.pair_changes(from, to)), q[4]);
    }
    for q in expected["singles"].as_array().unwrap() {
        let pane = q[0].as_u64().unwrap() as usize;
        let range = (q[1].as_i64().unwrap(), q[2].as_i64().unwrap());
        assert_eq!(chunks_json(differ.single_changes_in(pane, range)), q[3], "{q}");
        assert_eq!(chunks_json(differ.single_changes(pane)), q[4]);
    }
    assert_eq!(differ.diff_count(), expected["chunks"].as_array().unwrap().len());
    for (i, expected) in expected["chunks"].as_array().unwrap().iter().enumerate() {
        let mut row = vec![];
        for (from, to) in pairs(n) {
            let chunk = differ.get_chunk(i, from, Some(to));
            row.push(opt_chunk(chunk));
            if let (1, Some(chunk)) = (from, chunk) {
                let found = differ.locate_chunk(1, chunk.start_a).0;
                assert_eq!(differ.has_chunk(to, &chunk), found == Some(i));
            }
        }
        row.extend((0..n).map(|pane| opt_chunk(differ.get_chunk(i, pane, None))));
        assert_eq!(json!([row, differ.get_chunk_starts(i)]), *expected);
    }
    assert_eq!(json!(differ.sequences_identical()), expected["identical"]);
    let mergeable: Vec<_> = (0..n).map(|p| differ.has_mergeable_changes(p)).collect();
    assert_eq!(json!(mergeable), expected["mergeable"]);
    if let Some(auto) = &differ.auto {
        assert_eq!(json!(auto.unresolved), expected["unresolved"]);
    }
}

fn check_differ(case: &Value) {
    let mut texts: Vec<_> = case["texts"].as_array().unwrap().iter().map(strings).collect();
    let mut differ = if case["auto"] == true {
        let mut differ = Differ::new_auto_merge(case["auto_merge"] == true);
        differ.auto.as_mut().unwrap().unresolved =
            case["unresolved"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        differ
    } else {
        Differ::new()
    };
    differ.ignore_blanks = case["blanks"] == true;
    for (i, p) in case["points"].as_array().unwrap().iter().enumerate() {
        differ.syncpoints[i] = points(p);
    }
    fn views(texts: &[Vec<String>]) -> Vec<&[String]> {
        texts.iter().map(|t| &t[..]).collect()
    }
    let changes = differ.set_sequences(&views(&texts));
    assert_eq!(changes_json(&changes), case["changes"]);
    check_state(&differ, &texts, &case["state"]);

    {
        let line = |pane: usize, i: i64| texts[pane][i as usize].clone();
        if texts.len() == 3 {
            for (i, mark) in [true, false].into_iter().enumerate() {
                let (text, unresolved) = merge_3_files(&differ, &line, texts[1].len() as i64, mark);
                assert_eq!(json!([text, unresolved]), case["merge3"][i]);
            }
        }
        for m in case["merge2"].as_array().unwrap() {
            let (from, to) = (m[0].as_u64().unwrap() as usize, m[1].as_u64().unwrap() as usize);
            let text = merge_2_files(&differ, &line, from, to, texts[to].len() as i64);
            assert_eq!(json!(text), m[2]);
        }
    }

    for edit in case["edits"].as_array().unwrap() {
        let num = |key: &str| edit[key].as_u64().unwrap() as usize;
        let (pane, at, removed) = (num("pane"), num("at"), num("removed"));
        let new = strings(&edit["new"]);
        let size = new.len() as i64 - removed as i64;
        texts[pane].splice(at..at + removed, new);
        let changes = differ.change_sequence(pane, at as i64, size, &views(&texts));
        assert_eq!(changes_json(&changes), edit["changes"]);
        check_state(&differ, &texts, &edit["state"]);
    }
}

fn check(seed: u32) {
    let mut edits = 0;
    let mut conflicts = 0;
    for case in cases(seed, 700) {
        match case["kind"].as_str().unwrap() {
            "lines" => {
                let (a, b) = (strings(&case["a"]), strings(&case["b"]));
                assert_eq!(blocks_json(&matching_blocks(&a, &b)), case["blocks"], "{case}");
                assert_eq!(chunks_json(line_opcodes(&a, &b)), case["ops"]);
            }
            "inline" => {
                let (a, b) = (chars(&case["a"]), chars(&case["b"]));
                assert_eq!(blocks_json(&inline_matching_blocks(&a, &b)), case["blocks"], "{case}");
                assert_eq!(chunks_json(inline_opcodes(&a, &b, &|| true).unwrap()), case["ops"]);
            }
            "sync" => {
                let (a, b) = (strings(&case["a"]), strings(&case["b"]));
                let p = points(&case["points"]);
                assert_eq!(
                    blocks_json(&sync_point_matching_blocks(&a, &b, &p)),
                    case["blocks"],
                    "{case}"
                );
                let ops = sync_point_differences(&a, &b, &p, &|| true).unwrap();
                assert_eq!(chunks_json(ops), case["ops"]);
            }
            _ => {
                edits += case["edits"].as_array().unwrap().len();
                conflicts += case["state"]["conflicts"].as_array().unwrap().len();
                check_differ(&case);
            }
        }
    }
    // Guard against a generator that stops generating interesting cases.
    assert!(edits > 300 && conflicts > 40, "{edits} edits, {conflicts} conflicts");
}

macro_rules! seeds {
    ($($name:ident $seed:literal)*) => { $(#[test] fn $name() { check($seed) })* };
}
// Separate tests so that they run in parallel.
seeds! { random_1 1 random_2 2 random_3 3 random_4 4 random_5 5 random_6 6 }

/// `MELD_FUZZ_SEED=n cargo test -p oxymeld-core -- --ignored fuzz` tries other cases.
#[test]
#[ignore]
fn fuzz() {
    check(std::env::var("MELD_FUZZ_SEED").map_or(1000, |s| s.parse().unwrap()));
}

/// The cases of upstream's `test_matchers.py`.
#[test]
fn upstream() {
    let v = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
    let expect = |got: Vec<MatchingBlock>, want: &[(usize, usize, usize)]| {
        let got: Vec<_> = got.iter().map(|m| (m.a, m.b, m.len)).collect();
        assert_eq!(got, want);
    };
    expect(
        matching_blocks(&v("abcbdefgabcdefg"), &v("gfabcdefcd")),
        &[(0, 2, 3), (4, 5, 3), (10, 8, 2), (15, 10, 0)],
    );
    expect(
        matching_blocks(&v("abcfabgcd"), &v("afabcgabgcabcd")),
        &[(0, 2, 3), (4, 6, 3), (7, 12, 2), (9, 14, 0)],
    );
    let c = |s: &str| s.chars().collect::<Vec<_>>();
    expect(
        inline_matching_blocks(&c("red, blue, yellow, white"), &c("black green, hue, white")),
        &[(17, 16, 7), (24, 23, 0)],
    );
    let (a, b) = (v("012a3456c789"), v("0a3412b5678"));
    expect(
        sync_point_matching_blocks(&a, &b, &[]),
        &[(0, 0, 1), (3, 1, 3), (6, 7, 2), (9, 9, 2), (12, 11, 0)],
    );
    expect(
        sync_point_matching_blocks(&a, &b, &[(3, 6)]),
        &[(0, 0, 1), (1, 4, 2), (6, 7, 2), (9, 9, 2), (12, 11, 0)],
    );
    expect(
        sync_point_matching_blocks(&a, &v("02a341b5678"), &[(3, 2), (8, 6)]),
        &[(0, 0, 1), (2, 1, 1), (3, 2, 3), (9, 9, 2), (12, 11, 0)],
    );
}
