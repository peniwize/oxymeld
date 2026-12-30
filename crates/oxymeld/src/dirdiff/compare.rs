// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/dirdiff.py` of Meld 3.24.1.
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

//! Comparing files and finding out the state of a row; the parts of `meld/dirdiff.py` that do
//! not need GTK, so that they can run in another thread.

use oxymeld_core::misc::all_same;
use oxymeld_core::platform;
use oxymeld_vc::State;
use pyre::misc::apply_text_filters_bytes;
use pyre::BytesRegex;
use siphasher::sip128::{Hasher128, SipHasher13};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::hash::Hash;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Same,
    /// The same only after applying text filters or ignoring kinds of line ends
    SameFiltered,
    /// The same type, size and time
    DodgySame,
    DodgyDifferent,
    Different,
    /// A file could not be read
    FileError,
}

/// How to compare files.
#[derive(Clone, Default)]
pub struct Comparer {
    /// Only compare size and time.
    pub shallow: bool,
    /// Times are equal if they are in the same interval of this many nanoseconds; -1 to ignore
    /// the time.
    pub time_resolution_ns: i32,
    pub apply_text_filters: bool,
    pub ignore_blank_lines: bool,
    /// The active text filters
    pub regexes: Vec<BytesRegex>,
}

/// The parts of `struct stat` that are used.
#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub mode: u32,
    pub size: u64,
    /// As Python calculates it
    pub mtime: f64,
    /// Changes whenever the file does.
    version: platform::Version,
}

impl From<&Metadata> for Stat {
    fn from(m: &Metadata) -> Self {
        let (seconds, nanoseconds) = platform::modified(m);
        Stat {
            mode: platform::mode(m),
            size: m.len(),
            mtime: seconds as f64 + 1e-9 * nanoseconds as f64,
            version: platform::version(m),
        }
    }
}

impl Stat {
    /// Follows symbolic links.
    pub fn of(path: &OsStr) -> Option<Stat> {
        std::fs::metadata(path).ok().map(|m| (&m).into())
    }

    fn kind(&self) -> u32 {
        self.mode & platform::S_IFMT
    }

    pub fn is_dir(&self) -> bool {
        self.kind() == platform::S_IFDIR
    }

    fn is_file(&self) -> bool {
        self.kind() == platform::S_IFREG
    }

    fn shallow_equal(&self, other: &Stat, resolution_ns: i32) -> bool {
        if self.size != other.size {
            return false;
        }
        if resolution_ns == -1 {
            return true;
        }
        if (self.mtime - other.mtime).abs() > 2.0 {
            return false;
        }
        // The original fails for a resolution of 0.
        let resolution = i128::from(resolution_ns.max(1));
        nanoseconds(self.mtime) / resolution == nanoseconds(other.mtime) / resolution
    }
}

/// The exact value of `seconds`, rounded half to even, as Python's `Decimal` does it.
fn nanoseconds(seconds: f64) -> i128 {
    let bits = seconds.to_bits();
    let exponent = (bits >> 52 & 0x7ff) as i32;
    let fraction = i128::from(bits & ((1 << 52) - 1));
    let mantissa = if exponent == 0 { fraction } else { fraction | 1 << 52 };
    let product = mantissa * 1_000_000_000;
    let shift = 1075 - exponent.max(1);
    let magnitude = match shift {
        // Too large for a time.
        ..=0 => product << (-shift).min(40),
        1..=120 => {
            let floor = product >> shift;
            let rest = product - (floor << shift);
            let half = 1i128 << (shift - 1);
            floor + i128::from(rest > half || (rest == half && floor & 1 == 1))
        }
        _ => 0,
    };
    if seconds < 0.0 {
        -magnitude
    } else {
        magnitude
    }
}

type Digest = (u64, u64);

fn digest(f: impl FnOnce(&mut SipHasher13)) -> Digest {
    let mut hasher = SipHasher13::new();
    f(&mut hasher);
    let hash = hasher.finish128();
    (hash.h1, hash.h2)
}

/// The results of comparing contents, with what the files were at that time.  Hash values of 128
/// bits stand for the names, options and states of the files, to save memory.
static CACHE: LazyLock<Mutex<HashMap<Digest, (Digest, Outcome)>>> = LazyLock::new(Mutex::default);

impl Comparer {
    fn cache_key<P: AsRef<OsStr>>(&self, files: &[P]) -> Digest {
        digest(|h| {
            for file in files {
                file.as_ref().hash(h);
            }
            (files.len(), self.apply_text_filters, self.ignore_blank_lines).hash(h);
            for regex in self.active_regexes() {
                (regex.pattern(), regex.flags().bits()).hash(h);
            }
        })
    }

    fn active_regexes(&self) -> &[BytesRegex] {
        if self.apply_text_filters {
            &self.regexes
        } else {
            &[]
        }
    }

    /// Whether files are the same.  `stats` describe the files.
    ///
    /// None if `cancelled` has been set meanwhile.
    pub fn compare<P: AsRef<OsStr>>(
        &self,
        files: &[P],
        stats: &[&Stat],
        cancelled: &AtomicBool,
    ) -> Option<Outcome> {
        if all_same(files.iter().map(AsRef::as_ref)) || stats.iter().all(|s| s.is_dir()) {
            return Some(Outcome::Same);
        }
        if !stats.iter().all(|s| s.is_file()) {
            return Some(Outcome::Different);
        }
        if self.shallow {
            let mut others = stats[1..].iter();
            let same = others.all(|s| s.shallow_equal(stats[0], self.time_resolution_ns));
            return Some(if same { Outcome::DodgySame } else { Outcome::Different });
        }
        let same_size = all_same(stats.iter().map(|s| s.size));
        let normalise = self.ignore_blank_lines || self.apply_text_filters;
        if !normalise && !same_size {
            return Some(Outcome::Different);
        }

        let key = self.cache_key(files);
        // The original only looks at type, size and time.  So after copying a file over another
        // one that had the same size and time, it still says that they are different.
        let state = digest(|h| {
            for s in stats {
                (s.mode, s.size, s.mtime.to_bits(), s.version).hash(h);
            }
        });
        let cache = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((cached_state, outcome)) = cache().get(&key) {
            if *cached_state == state {
                return Some(*outcome);
            }
        }
        match self.compare_contents(files, stats, same_size, normalise, cancelled) {
            Ok(outcome) => {
                cache().insert(key, (state, outcome));
                Some(outcome)
            }
            Err(_) if cancelled.load(Ordering::Relaxed) => None,
            // Not remembered, since it may be different next time.
            Err(_) => Some(Outcome::FileError),
        }
    }

    fn compare_contents<P: AsRef<OsStr>>(
        &self,
        files: &[P],
        stats: &[&Stat],
        same_size: bool,
        normalise: bool,
        cancelled: &AtomicBool,
    ) -> io::Result<Outcome> {
        let open = |(path, stat): (&P, &&Stat)| Source::open(path.as_ref(), stat.size, cancelled);
        let mut sources: Vec<Source> =
            files.iter().zip(stats).map(open).collect::<io::Result<_>>()?;
        let is_binary = |s: &Source| s.block[..s.block.len().min(FIRST_CHUNK)].contains(&0);
        let any_binary = sources.iter().any(is_binary);

        if same_size {
            loop {
                if sources[1..].iter().any(|s| s.block != sources[0].block) {
                    break;
                }
                if sources[0].at_end() {
                    return Ok(Outcome::Same);
                }
                for source in &mut sources {
                    source.next()?;
                }
            }
        }
        if !normalise || any_binary {
            return Ok(Outcome::Different);
        }
        let same = if self.active_regexes().is_empty() {
            // What has been read so far is the same.
            self.same_lines(sources)?
        } else {
            match self.same_filtered(sources)? {
                Some(same) => same,
                None => {
                    // Too large; text filters cannot be applied
                    let superficially = |s: &&Stat| (s.kind(), s.size, s.mtime.to_bits());
                    let same = all_same(stats.iter().map(superficially));
                    return Ok(if same { Outcome::DodgySame } else { Outcome::DodgyDifferent });
                }
            }
        };
        Ok(if same { Outcome::SameFiltered } else { Outcome::Different })
    }

    /// Compare without regard to the kinds of line ends, and to blank lines if they are ignored.
    fn same_lines(&self, sources: Vec<Source>) -> io::Result<bool> {
        let mut texts: Vec<_> =
            sources.into_iter().map(|s| NormalisedText::new(s, self.ignore_blank_lines)).collect();
        loop {
            for text in &mut texts {
                text.fill()?;
            }
            let count = texts.iter().map(|t| t.rest().len()).min().unwrap_or(0);
            if count == 0 {
                // At least one ends here.
                return Ok(texts.iter().all(|t| t.rest().is_empty()));
            }
            let (first, others) = texts.split_at(1);
            if others.iter().any(|t| t.rest()[..count] != first[0].rest()[..count]) {
                return Ok(false);
            }
            for text in &mut texts {
                text.used += count;
            }
        }
    }

    /// Compare what is left after applying text filters.  None if there is not enough memory.
    fn same_filtered(&self, sources: Vec<Source>) -> io::Result<Option<bool>> {
        let mut first = None;
        for source in sources {
            let Some(text) = self.filtered(source)? else { return Ok(None) };
            match &first {
                None => first = Some(text),
                Some(first) if *first == text => {}
                Some(_) => return Ok(Some(false)),
            }
        }
        Ok(Some(true))
    }

    fn filtered(&self, mut source: Source) -> io::Result<Option<Vec<u8>>> {
        // Filters can match more than one line, so they need the whole text.
        let mut text = Vec::new();
        if text.try_reserve_exact(source.size as usize).is_err() {
            return Ok(None);
        }
        source.rewind()?;
        let mut lines = NormalisedText::new(source, self.ignore_blank_lines);
        loop {
            lines.fill()?;
            if lines.rest().is_empty() {
                break;
            }
            text.extend_from_slice(lines.rest());
            lines.used = lines.text.len();
        }
        // The original stops scanning if a filter matches a newline.  Here such filters have no
        // effect on this file.
        let Ok(filtered) = apply_text_filters_bytes(&text, self.active_regexes()) else {
            return Ok(Some(text));
        };
        if !self.ignore_blank_lines {
            return Ok(Some(filtered.text));
        }
        // More lines can be blank now.
        let mut text = Vec::with_capacity(filtered.text.len());
        normalise(&filtered.text, &mut LineState::default(), true, &mut text);
        Ok(Some(text))
    }
}

/// How much of a file is searched for zeros, to find out whether it is a text.
const FIRST_CHUNK: usize = 4096;
const BLOCK_SIZE: usize = 1 << 16;

/// A file that is read in blocks.
struct Source<'a> {
    file: File,
    /// The size that the file had when it was examined; what has been added is ignored.
    size: u64,
    block: Vec<u8>,
    /// Position of the end of the block
    position: u64,
    /// The last byte before the block
    previous: Option<u8>,
    cancelled: &'a AtomicBool,
}

impl<'a> Source<'a> {
    fn open(path: &OsStr, size: u64, cancelled: &'a AtomicBool) -> io::Result<Self> {
        let file = File::open(path)?;
        let mut source =
            Source { file, size, block: Vec::new(), position: 0, previous: None, cancelled };
        source.next()?;
        Ok(source)
    }

    fn at_end(&self) -> bool {
        self.position >= self.size
    }

    /// Read the next block, which is empty at the end.
    fn next(&mut self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.previous = self.block.last().copied().or(self.previous);
        let count = (self.size - self.position).min(BLOCK_SIZE as u64);
        self.block.clear();
        self.block.reserve_exact(count as usize);
        (&mut self.file).take(count).read_to_end(&mut self.block)?;
        // If the file has become shorter, then this is its end.
        let is_complete = self.block.len() as u64 == count;
        self.position = if is_complete { self.position + count } else { self.size };
        Ok(())
    }

    fn rewind(&mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.block.clear();
        (self.position, self.previous) = (0, None);
        self.next()
    }
}

#[derive(Clone, Copy, Default)]
struct LineState {
    after_cr: bool,
    /// A line has ended.  This matters only if something follows.
    pending: bool,
    /// There has been a line that is not blank.
    started: bool,
}

/// Append the lines of a part of a text to `out`, separated by "\n".
fn normalise(text: &[u8], state: &mut LineState, skip_blank: bool, out: &mut Vec<u8>) {
    let mut rest = text;
    while !rest.is_empty() {
        let end = memchr::memchr2(b'\r', b'\n', rest).unwrap_or(rest.len());
        if end > 0 {
            if std::mem::take(&mut state.pending) {
                out.push(b'\n');
            }
            out.extend_from_slice(&rest[..end]);
            state.after_cr = false;
            state.started = true;
        }
        let Some(&byte) = rest.get(end) else { return };
        rest = &rest[end + 1..];
        if std::mem::replace(&mut state.after_cr, byte == b'\r') && byte == b'\n' {
            continue;
        }
        if skip_blank {
            state.pending = state.started;
        } else if std::mem::replace(&mut state.pending, true) {
            out.push(b'\n');
        }
    }
}

/// The lines of a file, separated by "\n".
struct NormalisedText<'a> {
    source: Source<'a>,
    skip_blank: bool,
    state: LineState,
    text: Vec<u8>,
    /// How much of `text` is done with
    used: usize,
    has_block: bool,
}

impl<'a> NormalisedText<'a> {
    /// Starts at the current block of `source`.
    fn new(source: Source<'a>, skip_blank: bool) -> Self {
        let after_cr = source.previous == Some(b'\r');
        let pending = after_cr || source.previous == Some(b'\n');
        // If only blank lines were before the block, then this is wrong.  But it is the same for
        // all files, so it does not change the result.
        let started = source.previous.is_some();
        let state = LineState { after_cr, pending, started };
        NormalisedText { source, skip_blank, state, text: Vec::new(), used: 0, has_block: true }
    }

    fn rest(&self) -> &[u8] {
        &self.text[self.used..]
    }

    /// Make sure that `rest` is not empty, except at the end.
    fn fill(&mut self) -> io::Result<()> {
        while self.rest().is_empty() {
            if !std::mem::take(&mut self.has_block) {
                if self.source.at_end() {
                    return Ok(());
                }
                self.source.next()?;
            }
            self.text.clear();
            self.used = 0;
            normalise(&self.source.block, &mut self.state, self.skip_blank, &mut self.text);
        }
        Ok(())
    }
}

/// What a row shows about a file that exists.
#[derive(Clone, Debug, PartialEq)]
pub struct FileInfo {
    pub is_dir: bool,
    pub size: u64,
    pub mtime: f64,
    pub mode: u32,
    /// Newer than the others
    pub is_newest: bool,
    /// Where a symbolic link points to
    pub link_target: Option<OsString>,
}

/// The state of a row, with a file or None for each pane.
#[derive(Clone, Debug, PartialEq)]
pub struct RowInfo {
    pub state: State,
    pub files: Vec<Option<FileInfo>>,
    /// Which of the states that can be filtered it has; can be two.
    pub filter_states: Vec<State>,
}

impl RowInfo {
    pub fn is_different(&self) -> bool {
        !matches!(self.state, State::Normal | State::NoChange)
    }
}

/// A file with what is already known about it.
pub struct Item {
    pub path: OsString,
    pub known: Option<Known>,
}

#[derive(Clone)]
pub struct Known {
    pub stat: Stat,
    pub is_link: bool,
}

impl Known {
    pub fn of(path: &OsStr) -> Option<Known> {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        if !metadata.is_symlink() {
            return Some(Known { stat: (&metadata).into(), is_link: false });
        }
        // A link to something that does not exist counts as missing.
        Some(Known { stat: Stat::of(path)?, is_link: true })
    }
}

/// Find out what a row has to show.  None if `cancelled` has been set meanwhile.
pub fn row_info(items: &[Item], comparer: &Comparer, cancelled: &AtomicBool) -> Option<RowInfo> {
    let known: Vec<Option<Known>> =
        items.iter().map(|i| i.known.clone().or_else(|| Known::of(&i.path))).collect();
    // The original leaves out files of 1970-01-01 00:00 here, as if they were missing.
    let (paths, stats): (Vec<&OsStr>, Vec<&Stat>) = items
        .iter()
        .zip(&known)
        .filter_map(|(item, known)| Some((item.path.as_os_str(), &known.as_ref()?.stat)))
        .unzip();
    let outcome = comparer.compare(&paths, &stats, cancelled)?;
    let is_complete = stats.len() == items.len();

    use Outcome::{DodgySame, FileError, Same, SameFiltered};
    let state = match outcome {
        Same | DodgySame if is_complete => State::Normal,
        SameFiltered if is_complete => State::NoChange,
        Same | DodgySame | SameFiltered => State::New,
        FileError => State::Error,
        _ => State::Modified,
    };
    let filter_states = match (is_complete, state) {
        (true, State::Error) => vec![State::Modified],
        (true, state) => vec![state],
        (false, State::New) => vec![State::New],
        // Two of three files are different, and the third is missing.
        (false, _) => vec![State::New, State::Modified],
    };

    let newest = stats.iter().map(|s| s.mtime).fold(f64::NEG_INFINITY, f64::max);
    let has_newest = stats.iter().any(|s| s.mtime != newest);
    let info = |(item, known): (&Item, &Option<Known>)| {
        let Known { stat, is_link } = known.as_ref()?;
        let target = || std::fs::read_link(Path::new(&item.path)).ok().map(|t| t.into());
        Some(FileInfo {
            is_dir: stat.is_dir(),
            size: stat.size,
            mtime: stat.mtime,
            mode: stat.mode,
            is_newest: has_newest && stat.mtime == newest,
            link_target: is_link.then(target).flatten(),
        })
    };
    let files = items.iter().zip(&known).map(info).collect();
    Some(RowInfo { state, files, filter_states })
}
