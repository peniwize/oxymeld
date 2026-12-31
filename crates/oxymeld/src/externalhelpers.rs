// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2011-2014, 2018-2019, 2024 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/externalhelpers.py` of Meld 3.24.1.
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

//! Opening files with other programs; a port of `meld/externalhelpers.py`.

use crate::app::{from_text, to_text};
use crate::misc::{error_dialog, guard};
use crate::platform::{find_program, hide_library_files, is_console_script, is_text};
use crate::settings::settings;
use crate::ui::gtkutil::show_uri;
use gtk::gio::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::platform::{hide_console, WINDOWS_NAMES};
use pyre::repr_str;
use std::ffi::{OsStr, OsString};
use std::process::Command;

/// Part of a format string as for Python's `str.format`.
#[derive(Debug)]
enum Piece<'a> {
    Text(&'a str),
    Field { name: &'a str, conversion: Option<char>, spec: &'a str },
}

fn parse_format(mut rest: &str) -> Result<Vec<Piece<'_>>, String> {
    let mut pieces = Vec::new();
    while let Some(at) = rest.find(['{', '}']) {
        let (brace, after) = rest[at..].split_at(1);
        if let Some(after) = after.strip_prefix(brace) {
            // A doubled brace stands for the character itself.
            pieces.push(Piece::Text(&rest[..=at]));
            rest = after;
        } else if brace == "}" || after.is_empty() {
            return Err(format!("Single '{brace}' encountered in format string"));
        } else {
            pieces.push(Piece::Text(&rest[..at]));
            let (field, after) = parse_field(after)?;
            pieces.push(field);
            rest = after;
        }
    }
    pieces.push(Piece::Text(rest));
    Ok(pieces)
}

/// `text` is what follows the opening brace.  Returns the field and the text after it.
fn parse_field(text: &str) -> Result<(Piece<'_>, &str), String> {
    let mut in_index = false;
    let end = text.find(|c| match c {
        _ if in_index => {
            in_index = c != ']';
            false
        }
        '[' => {
            in_index = true;
            false
        }
        _ => matches!(c, '{' | '}' | ':' | '!'),
    });
    let end = end.ok_or("expected '}' before end of string")?;
    let (name, rest) = text.split_at(end);
    let mut rest = rest.chars();
    let mut conversion = None;
    let mut next = rest.next();
    if next == Some('{') {
        return Err("unexpected '{' in field name".to_owned());
    }
    if next == Some('!') {
        conversion = rest.next();
        next = rest.next();
    }
    match next {
        Some('}') => return Ok((Piece::Field { name, conversion, spec: "" }, rest.as_str())),
        Some(':') => {}
        Some(_) => return Err("expected ':' after conversion specifier".to_owned()),
        None => return Err("expected '}' before end of string".to_owned()),
    }
    let rest = rest.as_str();
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '{') - i32::from(c == '}');
        depth == 0
    });
    let end = end.ok_or("unmatched '{' in format spec")?;
    Ok((Piece::Field { name, conversion, spec: &rest[..end] }, &rest[end + 1..]))
}

/// Format a value as `{:spec}` does in Python: `[[fill]align][sign][0][width][.precision][type]`.
///
/// What makes no sense for a file name or a line number (grouping of digits, other bases,
/// exponents) is an error here.
fn apply_spec(value: &str, is_number: bool, spec: &str) -> Result<String, String> {
    let error = || format!("Unsupported format specifier '{spec}'");
    let mut rest = spec;
    let mut take = |allowed: &dyn Fn(char) -> bool| {
        let c = rest.chars().next().filter(|&c| allowed(c))?;
        rest = &rest[c.len_utf8()..];
        Some(c)
    };
    let is_align = |c| matches!(c, '<' | '>' | '^' | '=');
    let mut fill = None;
    let mut align = None;
    if spec.chars().nth(1).is_some_and(is_align) {
        fill = take(&|_| true);
    }
    if fill.is_some() || spec.starts_with(is_align) {
        align = take(&is_align);
    }
    let sign = take(&|c| matches!(c, '+' | '-' | ' '));
    if fill.is_none() && take(&|c| c == '0').is_some() {
        fill = Some('0');
        if is_number {
            align = align.or(Some('='));
        }
    }
    let mut number = || {
        let digits: String = std::iter::from_fn(|| take(&|c| c.is_ascii_digit())).collect();
        (!digits.is_empty()).then(|| digits.parse::<i32>().map_err(|_| error()))
    };
    let width = number().transpose()?.unwrap_or(0) as usize;
    let mut value = value.to_owned();
    if let Some(after) = rest.strip_prefix('.').filter(|_| !is_number) {
        rest = after;
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let precision = rest[..digits].parse::<i32>().map_err(|_| error())?;
        rest = &rest[digits..];
        value = value.chars().take(precision as usize).collect();
    }
    let known_type = rest.is_empty() || rest == if is_number { "d" } else { "s" };
    if !known_type || (!is_number && (sign.is_some() || align == Some('='))) {
        return Err(error());
    }
    let sign = sign.filter(|&c| c != '-').map(String::from).unwrap_or_default();
    let padding = width.saturating_sub(sign.len() + value.chars().count());
    let fill = |n: usize| fill.unwrap_or(' ').to_string().repeat(n);
    Ok(match align.unwrap_or(if is_number { '>' } else { '<' }) {
        '<' => format!("{sign}{value}{}", fill(padding)),
        '>' => format!("{}{sign}{value}", fill(padding)),
        '=' => format!("{sign}{}{value}", fill(padding)),
        _ => format!("{}{sign}{value}{}", fill(padding / 2), fill(padding - padding / 2)),
    })
}

/// Python's `repr` of a text made by `to_text`: bytes that are not UTF-8 are surrogates there.
fn repr(text: &str) -> String {
    repr_str(text).replace("\\U0010fe", "\\udc")
}

/// Python's `shlex.quote`.
fn quote(text: &str) -> String {
    let is_safe = |c: char| c.is_ascii_alphanumeric() || "%+,-./:=@_".contains(c);
    if !text.is_empty() && text.chars().all(is_safe) {
        return text.to_owned();
    }
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

/// Python's `shlex.split`: into words, as a shell does it, but without expanding anything.
///
/// Python bug: `\` is not the usual separator in names of files on Windows there, but removed.
/// With `windows` it is a character like others.
fn split(command: &str, windows: bool) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    // An empty word exists only if it is quoted.
    let mut word: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            words.extend(word.take());
            continue;
        }
        let word = word.get_or_insert_with(String::new);
        match c {
            '\'' | '"' => loop {
                match chars.next().ok_or("No closing quotation")? {
                    end if end == c => break,
                    '\\' if c == '"' && !windows => {
                        let escaped = chars.next().ok_or("No escaped character")?;
                        if !matches!(escaped, '"' | '\\') {
                            word.push('\\');
                        }
                        word.push(escaped);
                    }
                    other => word.push(other),
                }
            },
            '\\' if !windows => word.push(chars.next().ok_or("No escaped character")?),
            _ => word.push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// The program and the arguments for the user's own editor command, in which `{file}` and
/// `{line}` are replaced.  Without them, the command is the name of a program.
pub fn make_custom_editor_command(
    command: &str,
    path: &OsStr,
    line: i32,
) -> Result<Vec<OsString>, String> {
    let pieces = parse_format(command)?;
    let names: Vec<&str> = pieces
        .iter()
        .filter_map(|p| if let Piece::Field { name, .. } = p { Some(*name) } else { None })
        .collect();
    let simple = Ok(vec![command.into(), path.to_owned()]);
    if names.iter().all(|n| n.is_empty()) {
        return simple;
    }
    if !names.iter().all(|n| matches!(*n, "file" | "line")) {
        glib::g_warning!("oxymeld", "Unsupported fields found");
        return simple;
    }
    let mut result = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(text) => result.push_str(text),
            Piece::Field { name, conversion, spec } => {
                let is_file = name == "file";
                let mut value = if is_file { quote(&to_text(path)) } else { line.to_string() };
                match conversion {
                    None | Some('s') => {}
                    Some('r') if is_file => value = repr(&value),
                    Some('r') => {}
                    Some(c) => return Err(format!("Unsupported conversion specifier '{c}'")),
                }
                let is_number = !is_file && conversion.is_none();
                result.push_str(&apply_spec(&value, is_number, spec)?);
            }
        }
    }
    Ok(split(&result, WINDOWS_NAMES)?.iter().map(|word| from_text(word)).collect())
}

/// Start a program and do not wait for it.
fn launch(command: &[OsString]) -> Result<(), String> {
    let Some((program, args)) = command.split_first() else { return Ok(()) };
    let found = find_program(program.clone());
    let mut command = Command::new(&found);
    if is_console_script(&found) {
        hide_console(&mut command);
    }
    hide_library_files(&mut command);
    let mut child = command.args(args).spawn().map_err(|error| {
        // The texts of Python
        let text = error.to_string();
        let message = text.split(" (os error").next().unwrap_or(&text);
        let number = error.raw_os_error().map(|n| format!("[Errno {n}] ")).unwrap_or_default();
        format!("{number}{message}: {}", repr(&to_text(program)))
    })?;
    // Without this, a zombie process remains when the program ends.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn launch_with_default_handler(file: &gio::File) -> Result<(), glib::Error> {
    show_uri(&file.uri());
    Ok(())
}

fn open_with_custom_editor(file: &gio::File, line: i32) -> Result<(), glib::Error> {
    // The original's editor gets an empty name if the file has no local path.
    let Some(path) = file.path() else { return launch_with_default_handler(file) };
    let command = settings().string("custom-editor-command");
    let result = match make_custom_editor_command(&command, path.as_os_str(), line) {
        Ok(command) if command.is_empty() => return launch_with_default_handler(file),
        Ok(command) => launch(&command),
        // The original does not tell the user that the command is not valid.
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        // The original forgets to escape the text, so that some errors are not shown.
        let secondary = glib::markup_escape_text(&error);
        error_dialog(&tr("Failed to launch custom editor"), &secondary);
    }
    Ok(())
}

fn open(file: &gio::File, info: &gio::FileInfo, line: i32) -> Result<(), glib::Error> {
    match info.file_type() {
        gio::FileType::Directory => launch_with_default_handler(file),
        gio::FileType::Regular => {
            // Without a content type assume that it is text.
            let content_type = info.content_type().filter(|t| !t.is_empty());
            let is_text = content_type.is_none_or(|t| is_text(file, &t));
            if !is_text {
                launch_with_default_handler(file)
            } else if settings().boolean("use-system-editor") {
                gio::AppInfo::launch_default_for_uri(&file.uri(), gio::AppLaunchContext::NONE)
            } else {
                open_with_custom_editor(file, line)
            }
        }
        other => {
            let value = other.to_value();
            let nick = glib::EnumValue::from_value(&value).map(|(_, v)| v.nick().to_owned());
            let text = tr("External opening of files of type {file_type} is not supported");
            let text = text.replace("{file_type}", nick.as_deref().unwrap_or("unknown"));
            error_dialog(&tr("Unsupported file type"), &text);
            Ok(())
        }
    }
}

/// Open files or folders with the program that the user has chosen for them.
///
/// `line` is for editors that can go to a line; 0 for none.
pub fn open_files_external(files: &[gio::File], line: i32) {
    for file in files {
        let this = file.clone();
        file.query_info_async(
            "standard::type,standard::content-type",
            gio::FileQueryInfoFlags::NONE,
            glib::Priority::LOW,
            gio::Cancellable::NONE,
            move |info| {
                let result =
                    info.and_then(|info| guard(|| open(&this, &info, line)).unwrap_or(Ok(())));
                if let Err(error) = result {
                    glib::g_critical!("oxymeld", "Cannot open {}: {error}", this.parse_name());
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_on_windows() {
        let check = |command: &str, windows: bool, words: &[&str]| {
            assert_eq!(split(command, windows).unwrap(), words, "{command}");
        };
        check(r"C:\bin\edit.exe +3 'C:\a b\c'", true, &[r"C:\bin\edit.exe", "+3", r"C:\a b\c"]);
        check(r#""C:\Program Files\edit.exe" x"#, true, &[r"C:\Program Files\edit.exe", "x"]);
        check(r"a\ b \\c", false, &["a b", r"\c"]);
        let quoted = quote(r"C:\it's a file");
        check(&quoted, true, &[r"C:\it's a file"]);
    }
}
