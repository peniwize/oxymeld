// SPDX-FileCopyrightText: 2013 Ignacio Casal Quinteiro
// SPDX-FileCopyrightText: 2015, 2017 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/bufferselectors.py` of Meld 3.24.1.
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

//! Popovers to choose an encoding or a language; a port of `meld/ui/bufferselectors.py`.

use crate::ui::chooser::chooser;
use oxymeld_core::i18n::tr;
use sourceview5::{Encoding, Language};

pub fn encoding_label(encoding: Option<&Encoding>) -> String {
    let Some(encoding) = encoding else { return String::new() };
    tr("{name} ({charset})").replacen("{name}", &encoding.name(), 1).replacen(
        "{charset}",
        &encoding.charset(),
        1,
    )
}

pub fn language_label(language: Option<&Language>) -> String {
    language.map_or_else(|| tr("Plain Text"), |l| l.name().into())
}

pub fn encoding_chooser(
    current: impl Fn() -> Option<Encoding> + 'static,
    chosen: impl Fn(Encoding) + 'static,
) -> gtk::Popover {
    let choices =
        || Encoding::all().into_iter().map(|e| (encoding_label(Some(&e)), e)).collect::<Vec<_>>();
    let is_current = move |e: &Encoding| current().is_some_and(|c| c.charset() == e.charset());
    chooser(&tr("Search text encoding…"), choices, is_current, chosen)
}

pub fn language_chooser(
    current: impl Fn() -> Option<Language> + 'static,
    chosen: impl Fn(Option<Language>) + 'static,
) -> gtk::Popover {
    let choices = || {
        let manager = sourceview5::LanguageManager::default();
        let ids = manager.language_ids();
        let languages = ids.iter().filter_map(|id| manager.language(id)).map(Some);
        let languages = std::iter::once(None).chain(languages);
        languages.map(|l| (language_label(l.as_ref()), l)).collect::<Vec<_>>()
    };
    let id = |l: Option<&Language>| l.map(|l| l.id());
    let is_current = move |l: &Option<Language>| id(current().as_ref()) == id(l.as_ref());
    chooser(&tr("Search highlight mode…"), choices, is_current, chosen)
}
