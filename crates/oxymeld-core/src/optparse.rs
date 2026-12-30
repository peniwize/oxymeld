// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2001-2006 Gregory P. Ward
// SPDX-FileCopyrightText: 2002 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-3-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/meldapp.py` of Meld 3.24.1 and `optparse` of Python.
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

//! Meld's command line; the parsing rules and output of Python's `optparse` as Meld uses it.
//!
//! Scripts and tool configurations rely on details such as abbreviated long options, joined
//! short options and options after file names, so these are the same as in Python.

use crate::i18n::{ntr, tr};
use std::fmt::Write;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub label: Vec<String>,
    pub newtab: bool,
    pub auto_compare: bool,
    pub outfile: Option<String>,
    pub auto_merge: bool,
    pub comparison_file: Option<String>,
    pub diff: Vec<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Version,
    Help,
    Label,
    Newtab,
    AutoCompare,
    Unified,
    Output,
    AutoMerge,
    ComparisonFile,
    Diff,
}

struct Opt {
    action: Action,
    short: Option<char>,
    long: &'static str,
    /// The placeholder for the value, if the option takes one.
    metavar: Option<&'static str>,
    help: &'static str,
}

const fn opt(
    action: Action,
    short: Option<char>,
    long: &'static str,
    metavar: Option<&'static str>,
    help: &'static str,
) -> Opt {
    Opt { action, short, long, metavar, help }
}

const OPTIONS: &[Opt] = &[
    opt(Action::Version, None, "--version", None, "show program's version number and exit"),
    opt(Action::Help, Some('h'), "--help", None, "show this help message and exit"),
    opt(
        Action::Label,
        Some('L'),
        "--label",
        Some("LABEL"),
        "Set label to use instead of file name",
    ),
    opt(
        Action::Newtab,
        Some('n'),
        "--newtab",
        None,
        "Open a new tab in an already running instance",
    ),
    opt(
        Action::AutoCompare,
        Some('a'),
        "--auto-compare",
        None,
        "Automatically compare all differing files on startup",
    ),
    opt(Action::Unified, Some('u'), "--unified", None, "Ignored for compatibility"),
    opt(
        Action::Output,
        Some('o'),
        "--output",
        Some("OUTFILE"),
        "Set the target file for saving a merge result",
    ),
    opt(Action::AutoMerge, None, "--auto-merge", None, "Automatically merge files"),
    opt(
        Action::ComparisonFile,
        None,
        "--comparison-file",
        Some("COMPARISON_FILE"),
        "Load a saved comparison from an Oxymeld comparison file",
    ),
    opt(Action::Diff, None, "--diff", None, "Create a diff tab for the supplied files or folders"),
];

/// The outcome of parsing.  If `exit_status` is set, print the messages and do nothing else.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub options: Options,
    pub args: Vec<String>,
    pub exit_status: Option<i32>,
    /// What to print, in order.  Like Python, this repeats earlier output if there is more than
    /// one reason to exit.
    pub messages: Vec<String>,
}

pub struct Parser<'a> {
    prog: &'a str,
    version: &'a str,
    /// The width of the terminal: `$COLUMNS`, or 80.
    columns: usize,
    output: String,
}

/// Stops parsing after an error; the message has been stored already.
struct Stop;

impl<'a> Parser<'a> {
    pub fn new(prog: &'a str, version: &'a str) -> Self {
        let columns = std::env::var("COLUMNS").ok().and_then(|c| c.trim().parse().ok());
        Parser { prog, version, columns: columns.unwrap_or(80), output: String::new() }
    }

    pub fn with_columns(mut self, columns: usize) -> Self {
        self.columns = columns;
        self
    }

    fn usage(&self) -> String {
        let (file, folder) = (tr("file"), tr("folder"));
        let usages = [
            (String::new(), tr("Start with an empty window")),
            (format!("<{file}|{folder}>"), tr("Start a version control comparison")),
            (format!("<{file}> <{file}> [<{file}>]"), tr("Start a 2- or 3-way file comparison")),
            (
                format!("<{folder}> <{folder}> [<{folder}>]"),
                tr("Start a 2- or 3-way folder comparison"),
            ),
        ];
        let width = usages.iter().map(|u| u.0.chars().count()).max().unwrap_or(0);
        let mut usage = String::new();
        for (args, text) in &usages {
            let _ = write!(usage, "\n  %prog {args:width$} {text}");
        }
        usage +=
            &tr("\n\nFor file comparisons, the special argument @blank may be used instead of\n\
             a <file> argument to create a blank pane.");
        tr("Usage: %s\n").replacen("%s", &usage, 1).replace("%prog", self.prog)
    }

    fn help(&self) -> String {
        let width = self.columns as i64 - 2;
        let max_help_position = 24.min((width - 20).max(4));
        let strings: Vec<String> = OPTIONS
            .iter()
            .map(|o| {
                let (short_value, long_value) = match o.metavar {
                    Some(m) => (format!(" {m}"), format!("={m}")),
                    None => Default::default(),
                };
                let long = format!("{}{long_value}", o.long);
                o.short.map_or(long.clone(), |c| format!("-{c}{short_value}, {long}"))
            })
            .collect();
        const INDENT: usize = 2;
        let longest = strings.iter().map(String::len).max().unwrap_or(0) + INDENT;
        let help_position = (longest as i64 + 2).min(max_help_position) as usize;
        let help_width = (width - help_position as i64).max(11) as usize;

        let mut out = self.usage();
        let description = tr("Oxymeld is a file and directory comparison tool.");
        let _ = write!(out, "\n{}\n", wrap(&description, width.max(11) as usize).join("\n"));
        let _ = write!(out, "\n{}:\n", tr("Options"));
        for (option, strings) in OPTIONS.iter().zip(&strings) {
            let opt_width = help_position as i64 - INDENT as i64 - 2;
            let first_indent = if strings.len() as i64 > opt_width {
                let _ = writeln!(out, "{:INDENT$}{strings}", "");
                help_position
            } else {
                let _ = write!(out, "{:INDENT$}{strings:w$}  ", "", w = opt_width as usize);
                0
            };
            let lines = wrap(&tr(option.help), help_width);
            for (i, line) in lines.iter().enumerate() {
                let indent = if i == 0 { first_indent } else { help_position };
                let _ = writeln!(out, "{:indent$}{line}", "");
            }
        }
        out
    }

    fn exit(&mut self, parsed: &mut Parsed, status: i32) {
        parsed.messages.push(self.output.clone());
        parsed.exit_status = Some(status);
    }

    /// Report an error as Python's `local_error` does.
    pub fn error(&mut self, parsed: &mut Parsed, message: &str) {
        self.output += &self.usage();
        self.output.push('\n');
        self.output += &tr("Error: %s\n").replacen("%s", message, 1);
        self.output.push('\n');
        self.exit(parsed, 2);
    }

    fn fail<T>(&mut self, parsed: &mut Parsed, message: &str) -> Result<T, Stop> {
        self.error(parsed, message);
        Err(Stop)
    }

    /// Parse the arguments, without the program name.
    ///
    /// `is_dir` tells whether an argument names a directory.
    pub fn parse(&mut self, args: &[String], is_dir: impl Fn(&str) -> bool) -> Parsed {
        let mut parsed = Parsed::default();
        let mut rest: Vec<String> = args.iter().rev().cloned().collect();
        let ok = self.parse_all(&mut parsed, &mut rest).is_ok();
        rest.reverse();
        parsed.args.append(&mut rest);
        if !ok || parsed.exit_status.is_some() {
            return parsed;
        }
        if parsed.args.len() > 3 {
            let message = tr("too many arguments (wanted 0-3, got %d)").replacen(
                "%d",
                &parsed.args.len().to_string(),
                1,
            );
            self.error(&mut parsed, &message);
        } else if parsed.options.auto_merge && parsed.args.len() < 3 {
            self.error(&mut parsed, &tr("can’t auto-merge less than 3 files"));
        } else if parsed.options.auto_merge && parsed.args.iter().any(|a| is_dir(a)) {
            self.error(&mut parsed, &tr("can’t auto-merge directories"));
        }
        parsed
    }

    /// `rest` holds the remaining arguments in reverse order.
    fn parse_all(&mut self, parsed: &mut Parsed, rest: &mut Vec<String>) -> Result<(), Stop> {
        while let Some(arg) = rest.pop() {
            if arg == "--" {
                break;
            } else if arg.starts_with("--") {
                self.long_option(parsed, &arg, rest)?;
            } else if arg.starts_with('-') && arg.len() > 1 {
                self.short_options(parsed, &arg, rest)?;
            } else {
                parsed.args.push(arg);
            }
        }
        Ok(())
    }

    fn long_option(
        &mut self,
        parsed: &mut Parsed,
        arg: &str,
        rest: &mut Vec<String>,
    ) -> Result<(), Stop> {
        let (name, attached) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (arg, None),
        };
        let exact = OPTIONS.iter().find(|o| o.long == name);
        let option = match exact {
            Some(option) => option,
            None => {
                let mut found: Vec<_> =
                    OPTIONS.iter().filter(|o| o.long.starts_with(name)).collect();
                match found[..] {
                    [option] => option,
                    [] => {
                        let message = tr("no such option: %s").replacen("%s", name, 1);
                        return self.fail(parsed, &message);
                    }
                    _ => {
                        found.sort_by_key(|o| o.long);
                        let names: Vec<_> = found.iter().map(|o| o.long).collect();
                        let message = tr("ambiguous option: %s (%s?)")
                            .replacen("%s", name, 1)
                            .replacen("%s", &names.join(", "), 1);
                        return self.fail(parsed, &message);
                    }
                }
            }
        };
        if option.metavar.is_none() && attached.is_some() {
            let message = tr("%s option does not take a value").replacen("%s", option.long, 1);
            return self.fail(parsed, &message);
        }
        rest.extend(attached);
        self.process(parsed, option, option.long, rest)
    }

    fn short_options(
        &mut self,
        parsed: &mut Parsed,
        arg: &str,
        rest: &mut Vec<String>,
    ) -> Result<(), Stop> {
        let mut letters = arg[1..].chars();
        while let Some(letter) = letters.next() {
            let name = format!("-{letter}");
            let Some(option) = OPTIONS.iter().find(|o| o.short == Some(letter)) else {
                let message = tr("no such option: %s").replacen("%s", &name, 1);
                return self.fail(parsed, &message);
            };
            // The rest of the argument, if any, is the value.
            let last = option.metavar.is_some() && !letters.as_str().is_empty();
            if last {
                rest.push(letters.as_str().to_owned());
            }
            self.process(parsed, option, &name, rest)?;
            if last {
                break;
            }
        }
        Ok(())
    }

    fn process(
        &mut self,
        parsed: &mut Parsed,
        option: &Opt,
        name: &str,
        rest: &mut Vec<String>,
    ) -> Result<(), Stop> {
        let mut value = String::new();
        if option.metavar.is_some() {
            match rest.pop() {
                Some(v) => value = v,
                None => {
                    let message = ntr(
                        "%(option)s option requires %(number)d argument",
                        "%(option)s option requires %(number)d arguments",
                        1,
                    )
                    .replace("%(option)s", name)
                    .replace("%(number)d", "1");
                    return self.fail(parsed, &message);
                }
            }
        }
        let options = &mut parsed.options;
        match option.action {
            Action::Label => options.label.push(value),
            Action::Newtab => options.newtab = true,
            Action::AutoCompare => options.auto_compare = true,
            Action::Unified => {}
            Action::Output => options.outfile = Some(value),
            Action::AutoMerge => options.auto_merge = true,
            Action::ComparisonFile => options.comparison_file = Some(value),
            Action::Diff => {
                let mut files = Vec::new();
                while rest.last().is_some_and(|a| !a.starts_with('-') || a == "-") {
                    files.extend(rest.pop());
                }
                if !(1..=3).contains(&files.len()) {
                    let message = tr("wrong number of arguments supplied to --diff");
                    return self.fail(parsed, &message);
                }
                options.diff.push(files);
            }
            // Parsing goes on after these two, as it does in Python.
            Action::Version => {
                let _ = writeln!(self.output, "{} {}", self.prog, self.version);
                self.exit(parsed, 0);
            }
            Action::Help => {
                self.output += &self.help();
                self.output.push('\n');
                self.exit(parsed, 0);
            }
        }
        Ok(())
    }
}

/// Split a text where Python's `textwrap` allows a line break.
fn chunks(text: &str) -> Vec<String> {
    let c: Vec<char> =
        text.chars().map(|c| if c.is_ascii_whitespace() { ' ' } else { c }).collect();
    let letter = |i: usize| c.get(i).is_some_and(|c| c.is_alphabetic() || *c == '_');
    let word = |i: usize| c.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let word_punct = |i: usize| word(i) || c.get(i).is_some_and(|c| "!\"'&.,?".contains(*c));
    let mut out = Vec::new();
    let mut start = 0;
    while start < c.len() {
        let mut end = start + 1;
        if c[start] == ' ' {
            while end < c.len() && c[end] == ' ' {
                end += 1;
            }
        } else {
            let dashes = |i: usize| c[i..].iter().take_while(|c| **c == '-').count();
            let n = dashes(start);
            if start > 0 && word_punct(start - 1) && n >= 2 && word(start + n) {
                end = start + n;
            } else {
                while end < c.len() && c[end] != ' ' {
                    // After a hyphen between letters.
                    let before = end >= 3 && letter(end - 2) && letter(end - 3)
                        || end >= 4 && letter(end - 4) && c[end - 3] == '-' && word_punct(end - 2);
                    let after = letter(end)
                        && (letter(end + 1) || c.get(end + 1) == Some(&'-') && letter(end + 2));
                    if c[end - 1] == '-' && before && after {
                        break;
                    }
                    let n = dashes(end);
                    if word_punct(end - 1) && n >= 2 && word(end + n) {
                        break;
                    }
                    end += 1;
                }
            }
        }
        out.push(c[start..end].iter().collect());
        start = end;
    }
    out
}

/// Python's `textwrap.wrap`.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let len = |s: &str| s.chars().count();
    let mut chunks: Vec<String> = chunks(text);
    chunks.reverse();
    let mut lines: Vec<String> = Vec::new();
    while !chunks.is_empty() {
        let mut line: Vec<String> = Vec::new();
        let mut line_len = 0;
        if !lines.is_empty() && chunks.last().is_some_and(|c| c.trim().is_empty()) {
            chunks.pop();
        }
        while let Some(chunk) = chunks.pop_if(|c| line_len + len(c) <= width) {
            line_len += len(&chunk);
            line.push(chunk);
        }
        // A word that does not fit on any line is cut, after a hyphen if possible.
        if chunks.last().is_some_and(|c| len(c) > width) {
            let space = if width < 1 { 1 } else { width - line_len };
            if let Some(chunk) = chunks.pop() {
                let c: Vec<char> = chunk.chars().collect();
                let mut end = space;
                let hyphen = c[..space.min(c.len())].iter().rposition(|c| *c == '-');
                if let Some(hyphen) = hyphen.filter(|&h| h > 0 && c[..h].iter().any(|c| *c != '-'))
                {
                    end = hyphen + 1;
                }
                if end > 0 {
                    line.push(c[..end].iter().collect());
                }
                chunks.push(c[end..].iter().collect());
            }
        }
        if line.last().is_some_and(|c| c.trim().is_empty()) {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line.concat());
        }
    }
    lines
}
