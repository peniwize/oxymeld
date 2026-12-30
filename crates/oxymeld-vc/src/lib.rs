// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010, 2012-2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2012 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/_vc.py` of Meld 3.24.1 and `meld/vc/__init__.py` of Meld 3.24.1.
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
//
// The texts of the other licences, which apply to the parts taken over, are in the folder LICENSES.

//! Version control back ends: a port of `meld/vc/` of Meld 3.24.1.
//!
//! [`get_vcs`] tells which [`Plugin`]s know a location and [`Plugin::open`] creates the back end,
//! a [`Vc`]. The crate does not depend on GTK; commands that change a repository are handed to a
//! [`Runner`], so that the user interface can run them and show their output.
//!
//! Where this deliberately differs from the Python code, a comment starting with "Python bug"
//! says what was wrong there.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use oxymeld_core::i18n::tr;

pub mod bzr;
pub mod cvs;
pub mod darcs;
pub mod git;
pub mod mercurial;
pub mod null;
pub mod ospath;
mod process;
pub mod svn;
pub mod tempfile;

use process::argv;

/// State of a file; the numbers are those of the `STATE_*` constants, and their order matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum State {
    Ignored = 0,
    None,
    Normal,
    NoChange,
    Error,
    Empty,
    New,
    Modified,
    Renamed,
    Conflict,
    Removed,
    Missing,
    NonExist,
    Spinner,
}

impl State {
    pub const ALL: [State; 14] = [
        State::Ignored,
        State::None,
        State::Normal,
        State::NoChange,
        State::Error,
        State::Empty,
        State::New,
        State::Modified,
        State::Renamed,
        State::Conflict,
        State::Removed,
        State::Missing,
        State::NonExist,
        State::Spinner,
    ];
    /// `STATE_MAX`: the number of states
    pub const MAX: usize = Self::ALL.len();

    pub fn from_number(number: usize) -> Option<State> {
        Self::ALL.get(number).copied()
    }

    /// The translated label (Pango markup); empty for states that need none
    pub fn label(self) -> String {
        match self {
            State::Ignored => tr("Ignored"),
            State::None => tr("Unversioned"),
            State::Error => tr("Error"),
            State::New => tr("Newly added"),
            State::Modified => tr("Modified"),
            State::Renamed => tr("Renamed"),
            State::Conflict => format!("<b>{}</b>", tr("Conflict")),
            State::Removed => tr("Removed"),
            State::Missing => tr("Missing"),
            State::NonExist => tr("Not present"),
            State::Spinner => tr("Scanning…"),
            State::Normal | State::NoChange | State::Empty => String::new(),
        }
    }
}

/// The sides of a conflict (`CONFLICT_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Conflict {
    Merged = 0,
    Base,
    Local,
    Remote,
}

impl Conflict {
    /// Bazaar's names for the same things
    pub const THIS: Conflict = Conflict::Local;
    pub const OTHER: Conflict = Conflict::Remote;

    /// The translated name, which is also used in the names of temporary files
    pub fn label(self) -> String {
        match self {
            Conflict::Merged => tr("Merged"),
            Conflict::Base => tr("Base"),
            Conflict::Local => tr("Local"),
            Conflict::Remote => tr("Remote"),
        }
    }
}

/// A file or folder as the version control view shows it
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// Name for display; not usable to access the file
    pub name: String,
    pub state: State,
    pub isdir: bool,
    /// More about the state, e.g. "Staged"
    pub options: String,
}

impl Entry {
    pub fn get_status(&self) -> String {
        self.state.label()
    }

    /// Should this entry actually be present on the file system?
    pub fn is_present(&self) -> bool {
        !matches!(self.state, State::Removed | State::Missing)
    }

    pub fn is_modified(&self) -> bool {
        self.state >= State::New || (self.isdir && self.state > State::None)
    }

    pub fn is_normal(&self) -> bool {
        self.state == State::Normal
    }

    pub fn is_nonvc(&self) -> bool {
        self.state == State::None || (self.isdir && self.state > State::Ignored)
    }

    pub fn is_ignored(&self) -> bool {
        self.state == State::Ignored || self.isdir
    }
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let status = self.get_status();
        let status = if status.is_empty() { "Normal" } else { &status };
        write!(f, "<Entry:{} {}>", self.path.display(), status)
    }
}

/// What a user can do with the selected files
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    Compare,
    Update,
    Push,
    Commit,
    Add,
    Resolve,
    Remove,
    Revert,
    Unstage,
}

#[derive(Debug)]
pub enum VcError {
    /// `ValueError` of the constructors: the path is not in a repository of this type
    NotInRepository,
    /// `InvalidVCPath`
    InvalidPath { vc: String, path: PathBuf, error: String },
    /// `InvalidVCRevision`
    InvalidRevision { vc: String, revision: String, error: String },
    /// `NotImplementedError`: this back end cannot answer the question
    NotImplemented,
    /// Where Python has no such method at all (`AttributeError`, or `hasattr` is false)
    Unsupported(Action),
    /// `OSError` or `GLib.Error`
    Io(io::Error),
}

impl fmt::Display for VcError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            VcError::NotInRepository => write!(f, "Not in a repository"),
            VcError::InvalidPath { vc, path, error } => write!(
                f,
                "{vc}: Path {} is invalid or not present\nError: {error}\n",
                path.display()
            ),
            VcError::InvalidRevision { vc, revision, error } => {
                write!(f, "{vc}: Doesn't understand or have revision {revision}\nError: {error}\n")
            }
            VcError::NotImplemented => write!(f, "Not implemented"),
            VcError::Unsupported(action) => write!(f, "Unsupported action: {action:?}"),
            VcError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for VcError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            VcError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for VcError {
    fn from(e: io::Error) -> Self {
        VcError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, VcError>;

/// Runs `command + files` in a working directory: `(command, files, refresh, working_dir)`
///
/// The files are given as in Python, i.e. usually absolute; the view makes them relative to the
/// working directory (see [`ospath::relpath`]) and refreshes afterwards if `refresh` is true.
pub type Runner<'a> = dyn Fn(&[OsString], &[PathBuf], bool, &Path) + 'a;

/// Data that all back ends have
#[derive(Clone, Debug, Default)]
pub struct Core {
    root: PathBuf,
    location: PathBuf,
    /// States by absolute path; files that are not listed are in the normal state
    states: HashMap<OsString, State>,
    options: HashMap<OsString, String>,
    /// Names of removed files by folder
    missing: HashMap<OsString, BTreeSet<OsString>>,
}

/// Is `path` the folder `parent`, or anything in it?
fn is_under(path: &OsStr, parent: &OsStr) -> bool {
    let (path, parent) = (path.as_bytes(), parent.as_bytes());
    match path.strip_prefix(parent) {
        Some(rest) => rest.is_empty() || parent.ends_with(b"/") || rest[0] == b'/',
        None => false,
    }
}

impl Core {
    /// The absolute path of a name that is relative to the location
    fn absolute(&self, name: &OsStr) -> OsString {
        ospath::abspath(&ospath::join(self.location.as_os_str(), name))
    }

    fn cwd(&self) -> &OsStr {
        self.location.as_os_str()
    }

    fn set_state(&mut self, path: OsString, state: State) {
        if matches!(state, State::Removed | State::Missing) {
            let (folder, name) = ospath::split(&path);
            self.missing.entry(folder).or_default().insert(name);
        }
        self.states.insert(path, state);
    }

    fn clear(&mut self) {
        self.states.clear();
        self.options.clear();
        self.missing.clear();
    }

    /// Forget what is known about a path and everything in it
    ///
    /// Python bug: states are only ever added when a part of the tree is refreshed. After, for
    /// example, a commit, files stay "Modified"; after unstaging they stay "Staged"; restored
    /// files are listed twice. (This is hidden while the view is flattened, because the view
    /// then starts again with a new back end.)
    fn forget(&mut self, path: &OsStr) {
        self.states.retain(|p, _| !is_under(p, path));
        self.options.retain(|p, _| !is_under(p, path));
        self.missing.retain(|p, _| !is_under(p, path));
        let (folder, name) = ospath::split(path);
        if let Some(names) = self.missing.get_mut(&folder) {
            names.remove(&name);
        }
    }

    fn entry(&self, path: OsString, name: String, isdir: bool) -> Entry {
        Entry {
            state: self.states.get(&path).copied().unwrap_or(State::Normal),
            options: self.options.get(&path).cloned().unwrap_or_default(),
            path: path.into(),
            name,
            isdir,
        }
    }

    /// The part of a path below the root
    fn repo_relative(&self, plugin: Plugin, path: &Path) -> Result<OsString> {
        let mut prefix = self.root.clone().into_os_string().into_vec();
        // Python bug: only the git back end considers that "/" already ends with a separator.
        if prefix != b"/" {
            prefix.push(b'/');
        }
        match path.as_os_str().as_bytes().strip_prefix(&prefix[..]) {
            Some(rest) => Ok(OsStr::from_bytes(rest).to_owned()),
            None => Err(VcError::InvalidPath {
                vc: plugin.name(),
                path: path.to_owned(),
                error: "Path not in repository".into(),
            }),
        }
    }
}

/// The name that GIO displays for a file
fn display_name(path: &OsStr) -> String {
    let name = glib::filename_display_basename(Path::new(path)).to_string();
    if name.contains('\u{fffd}') {
        // GIO adds this, translated by its own catalogue.
        let note = glib::dgettext(Some("glib20"), " (invalid encoding)");
        return format!("{name}{note}");
    }
    name
}

/// Make a file name safe to be an argument of a command
///
/// Python bug: a file in the root folder whose name starts with "-" is taken for an option.
fn file_arg(path: OsString) -> OsString {
    if path.as_bytes().starts_with(b"-") {
        let mut safe = OsString::from("./");
        safe.push(path);
        return safe;
    }
    path
}

/// Split the output of a status command into records, without the newlines that end them
///
/// A line for which `is_start` is false continues the previous record: it is part of a file name
/// that contains newlines. (Python takes it for a record, and may crash.)
fn split_records(output: &[u8], is_start: impl Fn(&[u8]) -> bool) -> Vec<Vec<u8>> {
    let mut records: Vec<Vec<u8>> = Vec::new();
    for line in lines(output) {
        match records.last_mut() {
            Some(last) if !is_start(line) => {
                last.push(b'\n');
                last.extend_from_slice(line);
            }
            _ => records.push(line.to_vec()),
        }
    }
    records
}

/// Python's `output.split("\n")[:-1]`: whatever follows the last newline is dropped
fn lines(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    let end = output.iter().rposition(|&c| c == b'\n');
    end.into_iter().flat_map(|end| output[..end].split(|&c| c == b'\n'))
}

/// A back end that is opened for a location
///
/// The methods are those of the Python class `Vc`; the default implementations are those of its
/// base class.
pub trait Vc: Send + Sync {
    fn plugin(&self) -> Plugin;
    /// A copy, which can be refreshed in another thread while this one is in use
    fn boxed_clone(&self) -> Box<dyn Vc>;
    #[doc(hidden)]
    fn core(&self) -> &Core;
    #[doc(hidden)]
    fn core_mut(&mut self) -> &mut Core;
    /// Query the states of `path` (absolute, or "./" for the location), which may be a file
    #[doc(hidden)]
    fn update_states(&mut self, path: &OsStr) -> Result<()>;

    fn name(&self) -> String {
        self.plugin().name()
    }

    /// Root folder of the repository
    fn root(&self) -> &Path {
        &self.core().root
    }

    /// The folder that was asked for, which may be a sub-folder of the root
    fn location(&self) -> &Path {
        &self.core().location
    }

    /// Does this back end have a method for the action at all? (Python's `hasattr`)
    ///
    /// [`Vc::get_valid_actions`] does not consider this.
    fn supports(&self, action: Action) -> bool {
        self.plugin().supports(action)
    }

    fn commit(&self, _runner: &Runner, _files: &[PathBuf], _message: &str) -> Result<()> {
        Err(VcError::Unsupported(Action::Commit))
    }
    fn update(&self, _runner: &Runner) -> Result<()> {
        Err(VcError::Unsupported(Action::Update))
    }
    fn push(&self, _runner: &Runner) -> Result<()> {
        Err(VcError::Unsupported(Action::Push))
    }
    fn add(&self, _runner: &Runner, _files: &[PathBuf]) -> Result<()> {
        Err(VcError::Unsupported(Action::Add))
    }
    fn remove(&self, _runner: &Runner, _files: &[PathBuf]) -> Result<()> {
        Err(VcError::Unsupported(Action::Remove))
    }
    fn revert(&self, _runner: &Runner, _files: &[PathBuf]) -> Result<()> {
        Err(VcError::Unsupported(Action::Revert))
    }
    fn resolve(&self, _runner: &Runner, _files: &[PathBuf]) -> Result<()> {
        Err(VcError::Unsupported(Action::Resolve))
    }
    fn unstage(&self, _runner: &Runner, _files: &[PathBuf]) -> Result<()> {
        Err(VcError::Unsupported(Action::Unstage))
    }

    /// The files that a commit of `paths` (files or folders) would include, relative to the root
    fn get_files_to_commit(&self, _paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
        Err(VcError::NotImplemented)
    }

    /// A commit message that the version control system has prepared, e.g. for a merge
    fn get_commit_message_prefill(&self) -> Option<String> {
        None
    }

    /// One line about what `push` would do, e.g. "2 unpushed commits in 3 branches"
    fn get_commits_to_push_summary(&self) -> Result<String> {
        Err(VcError::NotImplemented)
    }

    /// The actions that can reasonably be done on all of the given paths
    ///
    /// As in Python, some actions are always included, even if the back end lacks them.
    fn get_valid_actions(&self, path_states: &[(PathBuf, State)]) -> BTreeSet<Action> {
        base_valid_actions(self.root(), path_states)
    }

    /// Write the committed version of a file (or that at `commit`) to a temporary file
    ///
    /// The caller must delete the file. It is empty if the file is not in the repository.
    fn get_path_for_repo_file(&self, _path: &Path, _commit: Option<&str>) -> Result<PathBuf> {
        Err(VcError::NotImplemented)
    }

    /// A file with one side of a conflict, and whether it is temporary
    ///
    /// The caller must delete temporary files, and must not delete others.
    fn get_path_for_conflict(&self, _path: &Path, _conflict: Conflict) -> Result<(PathBuf, bool)> {
        Err(VcError::NotImplemented)
    }

    /// Update the known states of a file or folder, or of everything in the location
    fn refresh_vc_state(&mut self, path: Option<&Path>) -> Result<()> {
        match path {
            Some(path) => self.update_states(path.as_os_str()),
            None => {
                self.core_mut().clear();
                self.update_states(OsStr::new("./"))
            }
        }
    }

    /// The contents of a folder and the files that were removed from it, in no useful order
    ///
    /// The result is empty if the folder may not be read.
    fn get_entries(&self, base: &Path) -> Result<Vec<Entry>> {
        list_entries(self.core(), self.plugin().vc_dir(), base.as_os_str())
    }

    /// The entry of one path, which need not exist
    fn get_entry(&self, path: &Path) -> Entry {
        let full = ospath::abspath(path.as_os_str());
        let (name, isdir) = match Path::new(&full).symlink_metadata() {
            Ok(meta) => (display_name(&full), meta.is_dir()),
            // GIO only gives up if there is no such file, not if it may not be examined.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (display_name(&full), false),
            Err(_) => (path.to_string_lossy().into_owned(), false),
        };
        self.core().entry(full, name, isdir)
    }
}

fn base_valid_actions(root: &Path, path_states: &[(PathBuf, State)]) -> BTreeSet<Action> {
    let none_in = |excluded: &[State]| path_states.iter().all(|(_, s)| !excluded.contains(s));
    let mut actions = BTreeSet::from([Action::Update, Action::Push]);
    if !path_states.is_empty() {
        actions.insert(Action::Compare);
    }
    if none_in(&[State::None, State::Ignored]) {
        actions.insert(Action::Commit);
    }
    if none_in(&[State::Normal, State::Removed]) {
        actions.insert(Action::Add);
    }
    if path_states.iter().all(|(_, s)| *s == State::Conflict) {
        actions.insert(Action::Resolve);
    }
    if none_in(&[State::None, State::Ignored, State::Removed])
        && path_states.iter().all(|(p, _)| p.as_os_str() != root.as_os_str())
    {
        actions.insert(Action::Remove);
    }
    if none_in(&[State::None, State::Normal, State::Ignored]) {
        actions.insert(Action::Revert);
    }
    actions
}

fn list_entries(core: &Core, vc_dir: &str, base: &OsStr) -> Result<Vec<Entry>> {
    let folder = ospath::abspath(base);
    let listing = match std::fs::read_dir(&folder) {
        Ok(listing) => listing,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let base = base.to_string_lossy();
            eprintln!("Failed to scan folder '{base}'; permission denied");
            return Ok(Vec::new());
        }
        Err(e) => return Err(e.into()),
    };
    // Python looks removed files up by the unnormalised path; the paths of the view are normal.
    let missing = core.missing.get(&folder);
    let mut present = HashSet::new();
    let mut entries = Vec::new();
    for item in listing {
        let item = item?;
        let name = item.file_name();
        if name == vc_dir {
            continue;
        }
        let isdir = match item.file_type() {
            Ok(kind) => kind.is_dir(),
            // The file was deleted in the meantime.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => false,
        };
        // Python bug: what was only removed from version control is listed twice.
        if missing.is_some_and(|m| m.contains(&name)) {
            present.insert(name.clone());
        }
        entries.push(core.entry(ospath::join(&folder, &name), display_name(&name), isdir));
    }
    for name in missing.into_iter().flatten() {
        if !present.contains(name) {
            // Whether this was a folder is unknown.
            let path = ospath::join(&folder, name);
            entries.push(core.entry(path, name.to_string_lossy().into_owned(), false));
        }
    }
    Ok(entries)
}

/// A type of version control system (Python's plugin modules and their class methods)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plugin {
    Git,
    Mercurial,
    Bazaar,
    Subversion,
    Darcs,
    Cvs,
    /// Used when a location has no version control
    Null,
}

/// The order is a guess of which system a user prefers if a location has several.
pub const VC_PLUGINS: [Plugin; 6] = [
    Plugin::Git,
    Plugin::Mercurial,
    Plugin::Bazaar,
    Plugin::Subversion,
    Plugin::Darcs,
    Plugin::Cvs,
];

impl Plugin {
    /// Name for display
    pub fn name(self) -> String {
        match self {
            Plugin::Git => "Git".into(),
            Plugin::Mercurial => "Mercurial".into(),
            Plugin::Bazaar => "Bazaar".into(),
            Plugin::Subversion => "Subversion".into(),
            Plugin::Darcs => "Darcs".into(),
            Plugin::Cvs => "CVS".into(),
            // Translators: This is the displayed name of a version control system
            // when no version control system is actually found.
            Plugin::Null => tr("None"),
        }
    }

    /// The program; `None` for [`Plugin::Null`]
    pub fn cmd(self) -> Option<&'static str> {
        match self {
            Plugin::Git => Some("git"),
            Plugin::Mercurial => Some("hg"),
            Plugin::Bazaar => Some("bzr"),
            Plugin::Subversion => Some("svn"),
            Plugin::Darcs => Some("darcs"),
            Plugin::Cvs => Some(cvs::command()),
            Plugin::Null => None,
        }
    }

    /// Name of the folder with the version control data
    pub fn vc_dir(self) -> &'static str {
        match self {
            Plugin::Git => ".git",
            Plugin::Mercurial => ".hg",
            Plugin::Bazaar => ".bzr",
            Plugin::Subversion => ".svn",
            Plugin::Darcs => "_darcs",
            Plugin::Cvs => "CVS",
            Plugin::Null => ".",
        }
    }

    pub fn supports(self, action: Action) -> bool {
        use Plugin::*;
        match action {
            Action::Compare => true,
            Action::Update | Action::Commit | Action::Add | Action::Remove | Action::Revert => {
                self != Null
            }
            Action::Push => matches!(self, Git | Bazaar | Darcs),
            Action::Resolve => matches!(self, Git | Bazaar | Subversion),
            Action::Unstage => self == Git,
        }
    }

    pub fn is_installed(self) -> bool {
        match self {
            Plugin::Git => git::is_installed(),
            Plugin::Darcs => darcs::is_installed(),
            Plugin::Null => false,
            // Any exit code will do.
            _ => self.cmd().is_some_and(|cmd| process::call(&argv![cmd], None).is_ok()),
        }
    }

    fn check_repo_root(self, location: &OsStr) -> bool {
        let dir = ospath::join(location, OsStr::new(self.vc_dir()));
        match self {
            // Worktrees and submodules have a file instead of a folder.
            Plugin::Git => ospath::exists(&dir),
            _ => ospath::isdir(&dir),
        }
    }

    /// The root folder of the repository that `path` is in, if any, and the location to use
    ///
    /// The location is the path itself, or the folder that contains it if it is not a folder.
    pub fn is_in_repo(self, path: &Path) -> (Option<PathBuf>, PathBuf) {
        let path = path.as_os_str();
        let location = if ospath::isdir(path) { path.to_owned() } else { ospath::dirname(path) };
        let mut candidate = location.clone();
        let mut root = None;
        while !candidate.is_empty() {
            if self.check_repo_root(&candidate) {
                root = Some(candidate.into());
                break;
            }
            let parent = ospath::dirname(&candidate);
            // Every folder of a CVS working copy has its own CVS folder.
            if self == Plugin::Cvs || parent == candidate {
                break;
            }
            candidate = parent;
        }
        (root, location.into())
    }

    /// Does the program itself accept the repository at the folder `path`?
    pub fn valid_repo(self, path: &Path) -> bool {
        let succeeds =
            |args: Vec<OsString>| process::call(&args, Some(path.as_os_str())).unwrap_or(false);
        match self {
            Plugin::Git => succeeds(argv!["git", "branch"]),
            Plugin::Mercurial => succeeds(argv!["hg", "root"]),
            Plugin::Bazaar => succeeds(argv!["bzr", "root"]),
            Plugin::Subversion => succeeds(argv!["svn", "info"]) && svn::is_supported(path),
            // Python bug: newer versions, such as 2.18, do not have the option "--no-files".
            Plugin::Darcs => ["--no-enum-patches", "--no-files"]
                .into_iter()
                .any(|option| succeeds(argv!["darcs", "show", "repo", option])),
            // Python bug: CVS 1.11 has no "ls", so every repository is declared invalid there.
            Plugin::Cvs => {
                succeeds(argv![cvs::command(), "ls"])
                    || succeeds(argv![cvs::command(), "-Q", "status", "-l"])
            }
            Plugin::Null => false,
        }
    }

    /// Open the repository that contains `path`
    pub fn open(self, path: &Path) -> Result<Box<dyn Vc>> {
        Ok(match self {
            Plugin::Git => Box::new(git::Git::new(path)?),
            Plugin::Mercurial => Box::new(mercurial::Mercurial::new(path)?),
            Plugin::Bazaar => Box::new(bzr::Bazaar::new(path)?),
            Plugin::Subversion => Box::new(svn::Subversion::new(path)?),
            Plugin::Darcs => Box::new(darcs::Darcs::new(path)?),
            Plugin::Cvs => Box::new(cvs::Cvs::new(path)?),
            Plugin::Null => Box::new(null::Null::new(path)?),
        })
    }

    fn new_core(self, path: &Path) -> Result<Core> {
        match self.is_in_repo(path) {
            (Some(root), location) => Ok(Core { root, location, ..Core::default() }),
            _ => Err(VcError::NotInRepository),
        }
    }
}

/// All types of version control, and whether `location` is in such a repository
pub fn get_vcs(location: &Path) -> Vec<(Plugin, bool)> {
    VC_PLUGINS.into_iter().map(|plugin| (plugin, plugin.is_in_repo(location).0.is_some())).collect()
}
