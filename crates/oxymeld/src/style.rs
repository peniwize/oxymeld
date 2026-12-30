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

//! Colours and the font of the editor; a port of `meld/style.py`.

use crate::conf;
use gtk::gdk::{self, RGBA};
use gtk::pango;
use gtk::prelude::*;
use oxymeld_core::i18n::tr;
use sourceview5::{StyleScheme, StyleSchemeManager};
use std::cell::RefCell;
use std::collections::HashMap;

const BASE: &str = "meld-base";
const DARK: &str = "meld-dark";
/// The style class of everything that uses the font of the editor
pub const EDITOR_CLASS: &str = "meld-editor";

#[derive(Default)]
struct Schemes {
    user: Option<StyleScheme>,
    base: Option<StyleScheme>,
}

thread_local! {
    static SCHEMES: RefCell<Schemes> = RefCell::default();
    static FONT: gtk::CssProvider = {
        let provider = gtk::CssProvider::new();
        add_provider(&provider);
        provider
    };
}

pub fn add_provider(provider: &gtk::CssProvider) {
    if let Some(display) = gdk::Display::default() {
        let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
        gtk::style_context_add_provider_for_display(&display, provider, priority);
    }
}

/// Let GtkSourceView find our own style schemes, and GTK our icons.
pub fn add_search_path() {
    if let Some(display) = gdk::Display::default() {
        gtk::IconTheme::for_display(&display)
            .add_resource_path(&format!("{}/icons", conf::RESOURCE_BASE));
    }
    let path = conf::data_dir().join("styles");
    StyleSchemeManager::default().append_search_path(&path.to_string_lossy());
}

/// Whether the application is dark at the moment.
pub fn is_dark() -> bool {
    adw::StyleManager::default().is_dark()
}

/// The scheme with this name, or its counterpart that fits to the application, if it has one.
pub fn find_scheme(id: &str) -> Option<StyleScheme> {
    let manager = StyleSchemeManager::default();
    let scheme = manager.scheme(id)?;
    let (variant, other) =
        if is_dark() { ("dark", "dark-variant") } else { ("light", "light-variant") };
    if scheme.metadata("variant").is_none_or(|v| v == variant) {
        return Some(scheme);
    }
    let other = scheme.metadata(other).and_then(|id| manager.scheme(&id));
    Some(other.unwrap_or(scheme))
}

/// Set the user's scheme, and choose our light or dark one for colours missing in it.
pub fn set_base_style_scheme(scheme: Option<&StyleScheme>) {
    let text = scheme.and_then(|s| s.style("text"));
    let is_dark = match text.and_then(|style| attribute(&style, "background")) {
        Some(background) => {
            let background = parse(&background);
            // Dark mode detection as recommended by Microsoft
            2.0 * background.red() + 5.0 * background.green() + background.blue() < 4.0
        }
        // Some schemes have no background, so that of the application is used.
        None => is_dark(),
    };
    let base = StyleSchemeManager::default().scheme(if is_dark { DARK } else { BASE });
    let is_own = scheme.is_some_and(|s| matches!(&s.id()[..], BASE | DARK));
    let user = if is_own { base.clone() } else { scheme.cloned() };
    SCHEMES.set(Schemes { user, base });
}

/// The name of the scheme chosen by [`set_base_style_scheme`]; empty if it is not installed.
pub fn base_scheme_id() -> String {
    SCHEMES.with_borrow(|s| s.base.as_ref().map(|s| s.id().into()).unwrap_or_default())
}

fn attribute(style: &sourceview5::Style, name: &str) -> Option<String> {
    style.property::<Option<String>>(name).filter(|value| !value.is_empty())
}

/// Like `Gdk.RGBA.parse`, which leaves the colour transparent black if it is not valid.
fn parse(colour: &str) -> RGBA {
    // GtkSourceView gives "rgba(...)" with the "#" of the file.
    RGBA::parse(colour.strip_prefix('#').filter(|c| c.starts_with("rgba")).unwrap_or(colour))
        .unwrap_or(RGBA::TRANSPARENT)
}

/// A colour from the user's style scheme, or else from our own.
pub fn colour_lookup_with_fallback(name: &str, attr: &str) -> RGBA {
    let found = SCHEMES.with_borrow(|schemes| {
        let lookup = |s: &Option<StyleScheme>| attribute(&s.as_ref()?.style(name)?, attr);
        lookup(&schemes.user).or_else(|| lookup(&schemes.base))
    });
    match found {
        Some(colour) => parse(&colour),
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

/// The background of a window, which is also that of the areas between the texts.
pub fn window_background(widget: &impl IsA<gtk::Widget>) -> RGBA {
    // There is no other function for colours that have a name in the style sheet.
    #[allow(deprecated)]
    let colour = widget.style_context().lookup_color("window_bg_color");
    colour.unwrap_or(RGBA::WHITE)
}

/// Use a font for all widgets with the class [`EDITOR_CLASS`].
pub fn set_editor_font(font: &pango::FontDescription) {
    let css = format!(".{EDITOR_CLASS} {{ {} }}", font_css(font));
    FONT.with(|provider| provider.load_from_string(&css));
}

fn font_css(font: &pango::FontDescription) -> String {
    use pango::{FontMask, Stretch, Style, Variant};
    let mask = font.set_fields();
    let mut css = String::new();
    if let Some(family) = font.family().filter(|_| mask.contains(FontMask::FAMILY)) {
        let quote = |f: &str| format!("\"{}\"", f.trim().replace(['\\', '"'], ""));
        let families: Vec<String> = family.split(',').map(quote).collect();
        css += &format!("font-family: {}; ", families.join(", "));
    }
    if mask.contains(FontMask::SIZE) {
        let size = f64::from(font.size()) / f64::from(pango::SCALE);
        css += &format!("font-size: {size}{}; ", if font.is_size_absolute() { "px" } else { "pt" });
    }
    if mask.contains(FontMask::WEIGHT) {
        use gtk::glib::translate::IntoGlib;
        css += &format!("font-weight: {}; ", font.weight().into_glib());
    }
    css += match font.style() {
        Style::Italic => "font-style: italic; ",
        Style::Oblique => "font-style: oblique; ",
        _ => "",
    };
    if font.variant() == Variant::SmallCaps {
        css += "font-variant: small-caps; ";
    }
    let stretch = match font.stretch() {
        Stretch::UltraCondensed => "ultra-condensed",
        Stretch::ExtraCondensed => "extra-condensed",
        Stretch::Condensed => "condensed",
        Stretch::SemiCondensed => "semi-condensed",
        Stretch::SemiExpanded => "semi-expanded",
        Stretch::Expanded => "expanded",
        Stretch::ExtraExpanded => "extra-expanded",
        Stretch::UltraExpanded => "ultra-expanded",
        _ => return css,
    };
    css + &format!("font-stretch: {stretch}; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts() {
        let css = |font: &str| font_css(&pango::FontDescription::from_string(font));
        let sans_mono = css("DejaVu Sans Mono 10.5");
        assert!(sans_mono.starts_with("font-family: \"DejaVu Sans Mono\"; font-size: 10.5pt; "));
        assert!(css("Mono Bold Italic 9").contains("font-weight: 700; font-style: italic; "));
        assert!(css("Mono 12px").contains("font-size: 12px; "));
    }
}
