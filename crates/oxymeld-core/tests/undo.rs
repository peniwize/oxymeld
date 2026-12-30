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

//! Compares undo sequences with the original on random operations.

use oxymeld_core::undo::{UndoAction, UndoEvent, UndoSequence};
use std::cell::RefCell;
use std::process::Command;
use std::rc::Rc;

const SCRIPT: &str = r#"
import random, sys
sys.path.insert(0, sys.argv[1])
from gi.repository import GObject
from meld.undo import UndoSequence

class Buf(GObject.GObject):
    pass

class Act:
    def __init__(self, n, i): self.n, self.i, self.buffer = n, i, bufs[i]
    def undo(self): print(f"undo {self.n}"); return [self]
    def redo(self): print(f"redo {self.n}"); return [self]

for case in range(400):
    r = random.Random(case)
    bufs = [Buf() for _ in range(3)]
    seq = UndoSequence(bufs)
    seq.connect("can-undo", lambda s, v: print(f"can-undo {int(v)}"))
    seq.connect("can-redo", lambda s, v: print(f"can-redo {int(v)}"))
    seq.connect("checkpointed", lambda s, b, v: print(f"checkpointed {bufs.index(b)} {int(v)}"))
    for n in range(60):
        op = r.choice("aaaaaauuurrcbbeegx")
        i = r.randrange(3)
        print(f"> {op} {i} {n}")
        if op == "a": seq.add_action(Act(n, i))
        elif op == "u" and seq.can_undo() and not seq.in_grouped_action():
            print("changed", " ".join(str(a.i) for a in seq.undo()))
        elif op == "r" and seq.can_redo() and not seq.in_grouped_action():
            print("changed", " ".join(str(a.i) for a in seq.redo()))
        elif op == "c" and not seq.in_grouped_action(): seq.checkpoint(bufs[i])
        elif op == "b": seq.begin_group()
        elif op == "e" and seq.in_grouped_action(): seq.end_group()
        elif op == "g" and seq.in_grouped_action(): seq.abort_group()
        elif op == "x" and r.random() < .1: print("clear"); seq.clear()
        print(int(seq.can_undo()), int(seq.can_redo()), int(seq.in_grouped_action()),
              *[int(seq.checkpointed(b)) for b in bufs])
    print("end")
"#;

type Log = Rc<RefCell<Vec<String>>>;

struct Act(String, usize, Log);

impl UndoAction for Act {
    fn buffer(&self) -> usize {
        self.1
    }
    fn undo(&self) {
        self.2.borrow_mut().push(format!("undo {}", self.0));
    }
    fn redo(&self) {
        self.2.borrow_mut().push(format!("redo {}", self.0));
    }
}

fn new_sequence(log: &Log) -> UndoSequence<Act> {
    let seq = UndoSequence::new(3);
    let log = log.clone();
    seq.set_listener(move |event| {
        log.borrow_mut().push(match event {
            UndoEvent::CanUndo(v) => format!("can-undo {}", v as i32),
            UndoEvent::CanRedo(v) => format!("can-redo {}", v as i32),
            UndoEvent::Checkpointed(b, v) => format!("checkpointed {b} {}", v as i32),
        })
    });
    seq
}

#[test]
fn same_as_python() {
    let reference = concat!(env!("CARGO_MANIFEST_DIR"), "/../../reference/meld-3.24.1");
    let out = Command::new("python3").args(["-B", "-c", SCRIPT, reference]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let expected = String::from_utf8(out.stdout).unwrap();
    let log = Log::default();
    let mut seq = new_sequence(&log);
    for line in expected.lines() {
        let Some(op) = line.strip_prefix("> ") else {
            // `clear` is only done sometimes, which the script says after the operation.
            if line == "clear" {
                log.borrow_mut().pop();
                log.borrow_mut().push(line.to_owned());
                seq.clear();
                push_state(&seq, &log);
            } else if line == "end" {
                log.borrow_mut().push(line.to_owned());
                seq = new_sequence(&log);
            }
            continue;
        };
        log.borrow_mut().push(line.to_owned());
        let op: Vec<_> = op.split(' ').collect();
        let buffer: usize = op[1].parse().unwrap();
        let grouped = seq.in_grouped_action();
        let mut changed = None;
        match op[0] {
            "a" => seq.add_action(Act(op[2].to_owned(), buffer, log.clone())),
            "u" if seq.can_undo() && !grouped => changed = Some(seq.undo()),
            "r" if seq.can_redo() && !grouped => changed = Some(seq.redo()),
            "c" if !grouped => seq.checkpoint(buffer),
            "b" => seq.begin_group(),
            "e" if grouped => seq.end_group(),
            "g" if grouped => seq.abort_group(),
            _ => {}
        }
        if let Some(changed) = changed {
            let list: Vec<_> = changed.iter().map(usize::to_string).collect();
            log.borrow_mut().push(format!("changed {}", list.join(" ")));
        }
        push_state(&seq, &log);
    }
    let got = log.borrow();
    for (i, (got, want)) in got.iter().zip(expected.lines()).enumerate() {
        assert_eq!(got, want, "line {i}");
    }
    assert_eq!(got.len(), expected.lines().count());
}

fn push_state(seq: &UndoSequence<Act>, log: &Log) {
    let flags = [seq.can_undo(), seq.can_redo(), seq.in_grouped_action()];
    let state: Vec<_> = flags
        .into_iter()
        .chain((0..3).map(|b| seq.checkpointed(b)))
        .map(|v| (v as i32).to_string())
        .collect();
    log.borrow_mut().push(state.join(" "));
}
