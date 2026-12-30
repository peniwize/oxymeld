// SPDX-FileCopyrightText: 2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/recentselector.py` of Meld 3.24.1.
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

//! The list of recent comparisons; a port of `meld/ui/recentselector.py`.

use crate::recent::recent_comparisons;
use crate::ui::chooser::chooser;
use oxymeld_core::i18n::tr;

/// A popover that calls `open` with the URI of the comparison that the user has chosen.
pub fn recent_popover(open: impl Fn(&str) + 'static) -> gtk::Popover {
    let choices = || recent_comparisons().names();
    chooser(&tr("Search recent comparisons…"), choices, |_: &String| false, move |uri| open(&uri))
}
