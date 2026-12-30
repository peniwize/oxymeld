// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/task.py` of Meld 3.24.1.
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

//! Scheduling of cooperative tasks; a port of `meld/task.py`.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

/// What a task has to say after a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Finished; the task is removed.
    Done,
    /// Call again.
    More,
    /// Call again, and show this text to the user.
    Status(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskId(u64);

#[derive(Clone)]
enum TaskKind {
    Function(Rc<RefCell<dyn FnMut() -> Step>>),
    Scheduler(Scheduler),
}

type Task = (TaskId, TaskKind);
type RunnableCallback = Rc<dyn Fn(&Scheduler)>;

struct Inner {
    id: TaskId,
    lifo: bool,
    tasks: RefCell<Vec<Task>>,
    callbacks: RefCell<Vec<RunnableCallback>>,
    closed: Cell<bool>,
}

/// Runs one step of one task at a time.  Cloning gives another handle to the same scheduler.
#[derive(Clone)]
pub struct Scheduler(Rc<Inner>);

fn next_id() -> TaskId {
    thread_local!(static NEXT: Cell<u64> = const { Cell::new(0) });
    NEXT.with(|next| {
        next.set(next.get() + 1);
        TaskId(next.get())
    })
}

impl Scheduler {
    fn new(lifo: bool) -> Self {
        Scheduler(Rc::new(Inner {
            id: next_id(),
            lifo,
            tasks: RefCell::default(),
            callbacks: RefCell::default(),
            closed: Cell::new(false),
        }))
    }

    /// Runs tasks in the order in which they were added.
    pub fn fifo() -> Self {
        Self::new(false)
    }

    /// Runs the most recently added task first.
    pub fn lifo() -> Self {
        Self::new(true)
    }

    /// Call `f` each time a task is added.
    pub fn connect_runnable(&self, f: impl Fn(&Scheduler) + 'static) {
        self.0.callbacks.borrow_mut().push(Rc::new(f));
    }

    fn insert(&self, id: TaskId, kind: TaskKind, at_front: bool) {
        if self.0.closed.get() {
            return;
        }
        self.remove_task(id);
        let mut tasks = self.0.tasks.borrow_mut();
        let at = if at_front { 0 } else { tasks.len() };
        tasks.insert(at, (id, kind));
        drop(tasks);
        let callbacks = self.0.callbacks.borrow().clone();
        for callback in callbacks {
            callback(self);
        }
    }

    /// Add a task that is called until it returns [`Step::Done`].
    pub fn add_task(&self, task: impl FnMut() -> Step + 'static) -> TaskId {
        let id = next_id();
        self.insert(id, TaskKind::Function(Rc::new(RefCell::new(task))), false);
        id
    }

    /// Add a function that is called once.
    pub fn add_once(&self, task: impl FnOnce() + 'static) -> TaskId {
        self.add_task(once(task))
    }

    /// Add a function that is called once, before all other tasks of a FIFO scheduler.
    pub fn add_once_at_front(&self, task: impl FnOnce() + 'static) -> TaskId {
        let id = next_id();
        self.insert(id, TaskKind::Function(Rc::new(RefCell::new(once(task)))), true);
        id
    }

    /// Add an asynchronous block that uses [`pause`]; the counterpart of a Python generator.
    pub fn add_coroutine(&self, future: impl Future<Output = ()> + 'static) -> TaskId {
        self.add_task(coroutine(future))
    }

    /// Like [`Scheduler::add_coroutine`], but to run before all other tasks of a FIFO scheduler,
    /// also before one that has begun.
    pub fn add_coroutine_at_front(&self, future: impl Future<Output = ()> + 'static) -> TaskId {
        let id = next_id();
        self.insert(id, TaskKind::Function(Rc::new(RefCell::new(coroutine(future)))), true);
        id
    }

    /// Run the tasks of `sched` as one of this scheduler's tasks, whenever it has any.
    pub fn add_scheduler(&self, sched: &Scheduler) {
        let parent = Rc::downgrade(&self.0);
        sched.connect_runnable(move |sched| {
            if let Some(parent) = parent.upgrade() {
                Scheduler(parent).add_scheduler_task(sched);
            }
        });
    }

    /// Move a scheduler to the end of the task list (which a LIFO scheduler runs first).
    pub fn add_scheduler_task(&self, sched: &Scheduler) {
        self.insert(sched.0.id, TaskKind::Scheduler(sched.clone()), false);
    }

    pub fn remove_scheduler(&self, sched: &Scheduler) {
        self.remove_task(sched.0.id);
    }

    pub fn remove_task(&self, id: TaskId) {
        // Dropped after the borrow ends: dropping a task may run arbitrary code.
        let removed = {
            let mut tasks = self.0.tasks.borrow_mut();
            tasks.iter().position(|t| t.0 == id).map(|i| tasks.remove(i))
        };
        drop(removed);
    }

    pub fn remove_all_tasks(&self) {
        drop(self.0.tasks.take());
    }

    /// Drop all tasks and ignore new ones, because what they work on is gone.
    pub fn close(&self) {
        self.0.closed.set(true);
        self.remove_all_tasks();
    }

    pub fn tasks_pending(&self) -> bool {
        !self.0.tasks.borrow().is_empty()
    }

    fn current_task(&self) -> Option<Task> {
        let tasks = self.0.tasks.borrow();
        if self.0.lifo { tasks.last() } else { tasks.first() }.cloned()
    }

    /// Remove the task that would run next.
    pub fn remove_current_task(&self) {
        if let Some((id, _)) = self.current_task() {
            self.remove_task(id);
        }
    }

    /// Perform one step of the current task.
    pub fn iteration(&self) -> Step {
        let Some((id, kind)) = self.current_task() else { return Step::Done };
        let step = match kind {
            TaskKind::Scheduler(sched) => match sched.iteration() {
                Step::Done if sched.tasks_pending() => Step::More,
                step => step,
            },
            TaskKind::Function(f) => catch_unwind(AssertUnwindSafe(|| match f.try_borrow_mut() {
                Ok(mut f) => f(),
                // The task runs a nested main loop, e.g. it shows a dialog.
                Err(_) => Step::More,
            }))
            // The panic hook has printed the problem.  As in Python only the task is lost.
            .unwrap_or(Step::Done),
        };
        if step == Step::Done {
            self.remove_task(id);
        }
        step
    }

    /// Run all current tasks to completion.
    pub fn complete_tasks(&self) {
        while self.tasks_pending() {
            self.iteration();
        }
    }
}

fn coroutine(future: impl Future<Output = ()> + 'static) -> impl FnMut() -> Step {
    let mut future: Pin<Box<dyn Future<Output = ()>>> = Box::pin(future);
    move || match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(()) => Step::Done,
        Poll::Pending => PAUSED.take().unwrap_or(Step::More),
    }
}

fn once(task: impl FnOnce() + 'static) -> impl FnMut() -> Step {
    let mut task = Some(task);
    move || {
        if let Some(task) = task.take() {
            task();
        }
        Step::Done
    }
}

thread_local!(static PAUSED: Cell<Option<Step>> = const { Cell::new(None) });

/// Let other tasks and the main loop run; the counterpart of Python's `yield`.
///
/// Only for code started with [`Scheduler::add_coroutine`].
pub async fn pause(step: Step) {
    let mut paused = false;
    std::future::poll_fn(|_| {
        if std::mem::replace(&mut paused, true) {
            Poll::Ready(())
        } else {
            PAUSED.set(Some(step.clone()));
            Poll::Pending
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> (Rc<RefCell<Vec<String>>>, impl Fn(&str) + Clone) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let add = log.clone();
        (log, move |s: &str| add.borrow_mut().push(s.to_owned()))
    }

    #[test]
    fn order() {
        for (sched, expected) in [(Scheduler::fifo(), "a b c"), (Scheduler::lifo(), "c b a")] {
            let (log, add) = log();
            for name in ["a", "b", "c"] {
                let add = add.clone();
                sched.add_once(move || add(name));
            }
            sched.complete_tasks();
            assert_eq!(log.borrow().join(" "), expected);
        }
    }

    #[test]
    fn nested_scheduler_and_coroutine() {
        let (log, add) = log();
        let parent = Scheduler::lifo();
        let child = Scheduler::fifo();
        parent.add_scheduler(&child);
        assert!(!parent.tasks_pending());
        let add2 = add.clone();
        child.add_coroutine(async move {
            add2("one");
            pause(Step::Status("busy".into())).await;
            add2("two");
        });
        child.add_once(move || add("three"));
        assert_eq!(parent.iteration(), Step::Status("busy".into()));
        assert_eq!(parent.iteration(), Step::More);
        assert_eq!(parent.iteration(), Step::Done);
        assert!(!parent.tasks_pending());
        assert_eq!(log.borrow().join(" "), "one two three");
    }

    #[test]
    fn panic_removes_only_the_task() {
        let sched = Scheduler::fifo();
        let (log, add) = log();
        sched.add_once(|| panic!("expected by this test"));
        sched.add_once(move || add("still running"));
        sched.complete_tasks();
        assert_eq!(log.borrow().len(), 1);
    }

    #[test]
    fn close() {
        let sched = Scheduler::fifo();
        sched.add_once(|| panic!("must not run"));
        sched.close();
        sched.add_once(|| panic!("must not run"));
        assert!(!sched.tasks_pending());
    }
}
