// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009 Vincent Legoll <vincent.legoll@gmail.com>
// SPDX-FileCopyrightText: 2012-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/style.py` of Meld 3.24.1.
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

//! Colours; a port of `meld/style.py`.

use crate::conf;
use gtk::gdk::RGBA;
use gtk::prelude::*;
use oxymeld_core::i18n::tr;
use sourceview4::prelude::*;
use sourceview4::{StyleScheme, StyleSchemeManager};
use std::cell::RefCell;
use std::collections::HashMap;

const BASE: &str = "meld-base";
const DARK: &str = "meld-dark";

#[derive(Default)]
struct Schemes {
    user: Option<StyleScheme>,
    base: Option<StyleScheme>,
}

thread_local!(static SCHEMES: RefCell<Schemes> = RefCell::default());

/// Let GtkSourceView find our own style schemes.
pub fn add_search_path() {
    if let Some(manager) = StyleSchemeManager::default() {
        manager.append_search_path(&conf::data_dir().join("styles").to_string_lossy());
    }
}

/// Set the user's scheme, and choose our light or dark one for colours missing in it.
pub fn set_base_style_scheme(scheme: Option<&StyleScheme>, prefer_dark: bool) {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(prefer_dark);
    }
    let background = match scheme.and_then(|s| s.style("text")) {
        Some(style) => parse(attribute(&style, "background").as_deref()),
        // Some schemes, such as "Classic", have no background, so that of the theme is used.
        None => sourceview4::View::new()
            .style_context()
            .lookup_color("theme_bg_color")
            .unwrap_or(RGBA::WHITE),
    };
    // Dark mode detection as recommended by Microsoft
    let brightness = 2.0 * background.red() + 5.0 * background.green() + background.blue();
    let name = if brightness < 4.0 { DARK } else { BASE };
    let base = StyleSchemeManager::default().and_then(|m| m.scheme(name));
    let is_own = scheme.and_then(|s| s.id()).is_some_and(|id| id == BASE || id == DARK);
    let user = if is_own { base.clone() } else { scheme.cloned() };
    SCHEMES.set(Schemes { user, base });
}

/// The name of the scheme chosen by [`set_base_style_scheme`]; empty if it is not installed.
pub fn base_scheme_id() -> String {
    let id = SCHEMES.with_borrow(|s| s.base.as_ref()?.id());
    id.map(String::from).unwrap_or_default()
}

fn attribute(style: &sourceview4::Style, name: &str) -> Option<String> {
    style.property::<Option<String>>(name).filter(|value| !value.is_empty())
}

/// Like `Gdk.RGBA.parse`, which leaves the colour transparent black if it is not valid.
fn parse(colour: Option<&str>) -> RGBA {
    colour.and_then(|c| RGBA::parse(c).ok()).unwrap_or(RGBA::new(0.0, 0.0, 0.0, 0.0))
}

/// A colour from the user's style scheme, or else from our own.
pub fn colour_lookup_with_fallback(name: &str, attr: &str) -> RGBA {
    let found = SCHEMES.with_borrow(|schemes| {
        let lookup = |s: &Option<StyleScheme>| attribute(&s.as_ref()?.style(name)?, attr);
        lookup(&schemes.user).or_else(|| lookup(&schemes.base))
    });
    match found {
        Some(colour) => parse(Some(&colour)),
        None => {
            let message = tr("Couldn’t find color scheme details for {}; this is a bad install");
            eprintln!("{}", message.replacen("{}", &format!("{name}-{attr}"), 1));
            std::process::exit(1);
        }
    }
}

pub type ColourMap = HashMap<&'static str, RGBA>;

/// The fill and the line colours of changes, by the name of the change's tag.
pub fn common_theme() -> (ColourMap, ColourMap) {
    let lookup = colour_lookup_with_fallback;
    let tags = [
        ("insert", "meld:insert"),
        ("delete", "meld:insert"),
        ("conflict", "meld:conflict"),
        ("replace", "meld:replace"),
        ("error", "meld:error"),
    ];
    let mut fill: ColourMap = tags.map(|(tag, name)| (tag, lookup(name, "background"))).into();
    fill.extend([
        ("focus-highlight", lookup("meld:current-line-highlight", "foreground")),
        ("current-chunk-highlight", lookup("meld:current-chunk-highlight", "background")),
        ("overscroll", lookup("meld:overscroll", "background")),
    ]);
    (fill, tags.map(|(tag, name)| (tag, lookup(name, "line-background"))).into())
}
