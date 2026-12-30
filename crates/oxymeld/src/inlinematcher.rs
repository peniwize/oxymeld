// SPDX-FileCopyrightText: The Meld authors
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/matchers/helpers.py` of Meld 3.24.1.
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

//! Comparison of the characters of changed lines, on a thread; a port of
//! `meld/matchers/helpers.py`.

use oxymeld_core::line::LineKey;
use oxymeld_core::matchers::myers::{inline_opcodes, DiffChunk};
use oxymeld_core::task::{Scheduler, Step};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

type Opcodes = Rc<[DiffChunk]>;
type Callback = Box<dyn FnOnce(&[DiffChunk])>;
/// The hashes of both texts
type Key = (LineKey, LineKey);

struct Worker {
    tasks: mpsc::Sender<(String, String)>,
    /// None is the result of a comparison that failed.
    results: mpsc::Receiver<Option<Vec<DiffChunk>>>,
}

struct Shared {
    worker: OnceCell<Worker>,
    is_cancelled: Arc<AtomicBool>,
    /// Oldest first, which is the order of the results
    queued: RefCell<VecDeque<(Key, Callback)>>,
    /// Comparisons whose result is known, but not yet delivered
    ready: RefCell<VecDeque<(Opcodes, Callback)>>,
    /// Results and when they were last used
    cache: RefCell<HashMap<Key, (Opcodes, u64)>>,
    clock: Cell<u64>,
    is_running: Cell<bool>,
}

pub struct InlineMatcher {
    scheduler: Scheduler,
    shared: Rc<Shared>,
}

fn start_worker(is_cancelled: Arc<AtomicBool>) -> std::io::Result<Worker> {
    let (tasks, new_tasks) = mpsc::channel::<(String, String)>();
    let (new_results, results) = mpsc::channel();
    std::thread::Builder::new().name("inline-diff".into()).spawn(move || {
        for (text1, textn) in new_tasks {
            let [text1, textn] = [text1, textn].map(|t| t.chars().collect::<Vec<_>>());
            let keep_going = || !is_cancelled.load(Ordering::Relaxed);
            let opcodes = inline_opcodes(&text1, &textn, &keep_going).ok();
            if new_results.send(opcodes).is_err() {
                break;
            }
        }
    })?;
    Ok(Worker { tasks, results })
}

impl InlineMatcher {
    pub fn new(scheduler: &Scheduler) -> Self {
        let shared = Shared {
            worker: OnceCell::new(),
            is_cancelled: Arc::default(),
            queued: RefCell::default(),
            ready: RefCell::default(),
            cache: RefCell::default(),
            clock: Cell::new(0),
            is_running: Cell::new(false),
        };
        InlineMatcher { scheduler: scheduler.clone(), shared: Rc::new(shared) }
    }

    /// Compare two texts.  `callback` is called later with all opcodes.
    pub fn compare(
        &self,
        text1: String,
        textn: String,
        callback: impl FnOnce(&[DiffChunk]) + 'static,
    ) {
        let shared = &self.shared;
        let key = (LineKey::new(&text1), LineKey::new(&textn));
        let cached = shared.cache.borrow_mut().get_mut(&key).map(|(opcodes, used)| {
            *used = shared.tick();
            opcodes.clone()
        });
        if let Some(opcodes) = cached {
            shared.ready.borrow_mut().push_back((opcodes, Box::new(callback)));
        } else {
            if shared.worker.get().is_none() {
                match start_worker(shared.is_cancelled.clone()) {
                    Ok(worker) => drop(shared.worker.set(worker)),
                    Err(error) => {
                        gtk::glib::g_critical!("oxymeld", "Cannot start a thread: {error}");
                        return;
                    }
                }
            }
            let worker = shared.worker.get().expect("started above");
            if worker.tasks.send((text1, textn)).is_err() {
                return;
            }
            shared.queued.borrow_mut().push_back((key, Box::new(callback)));
        }
        if !shared.is_running.replace(true) {
            let shared = shared.clone();
            self.scheduler.add_task(move || shared.deliver_results());
        }
    }

    /// Forget results that have not been used for long, if there are many.
    ///
    /// `size_hint` is the number of changes in the current comparison.
    pub fn clean(&self, size_hint: usize) {
        let mut cache = self.shared.cache.borrow_mut();
        if size_hint == 0 || cache.len() <= size_hint * 3 {
            return;
        }
        let mut times: Vec<u64> = cache.values().map(|(_, used)| *used).collect();
        times.sort_unstable();
        let oldest = times[times.len() - size_hint * 2];
        cache.retain(|_, (_, used)| *used >= oldest);
    }
}

impl Drop for InlineMatcher {
    fn drop(&mut self) {
        self.shared.is_cancelled.store(true, Ordering::Relaxed);
    }
}

impl Shared {
    fn tick(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }

    /// One step of the task: wait shortly for results, and call the callbacks.
    fn deliver_results(&self) -> Step {
        const TIME: Duration = Duration::from_millis(10);
        let start = Instant::now();
        while start.elapsed() < TIME {
            let ready = self.ready.borrow_mut().pop_front();
            if let Some((opcodes, callback)) = ready {
                callback(&opcodes);
                continue;
            }
            let is_waiting = !self.queued.borrow().is_empty();
            let Some(worker) = self.worker.get().filter(|_| is_waiting) else { break };
            match worker.results.recv_timeout(TIME.saturating_sub(start.elapsed())) {
                Ok(result) => {
                    let task = self.queued.borrow_mut().pop_front();
                    if let (Some(opcodes), Some((key, callback))) = (result, task) {
                        let opcodes: Opcodes = opcodes.into();
                        self.cache.borrow_mut().insert(key, (opcodes.clone(), self.tick()));
                        self.ready.borrow_mut().push_back((opcodes, callback));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // The thread has panicked; the changes just stay without details.
                    self.queued.borrow_mut().clear();
                }
            }
        }
        if self.queued.borrow().is_empty() && self.ready.borrow().is_empty() {
            self.is_running.set(false);
            return Step::Done;
        }
        Step::More
    }
}
