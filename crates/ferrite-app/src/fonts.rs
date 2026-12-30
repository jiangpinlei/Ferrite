//! Discovers and installs the system fonts used by the editor.
//!
//! egui ships with a Latin-only font set. Chinese text in documents and in the
//! UI needs a CJK fallback, and the editor looks best with a system monospace
//! face. Font files are validated cheaply (OpenType magic plus collection
//! index bounds) before they are handed to egui, because epaint panics on
//! unparsable font data.

use std::path::{Path, PathBuf};

use eframe::egui::{FontData, FontDefinitions, FontFamily};

/// Logical name of the preferred editor monospace font.
const MONO_FONT: &str = "ferrite_mono";
/// Logical name of the preferred UI font.
const UI_FONT: &str = "ferrite_ui";
/// Logical name of the CJK fallback font.
const CJK_FONT: &str = "ferrite_cjk";
/// Font family used for bold text in the Markdown rich-text view.
const MONO_BOLD_FONT: &str = "ferrite_mono_bold";
/// Font family used for italic text in the Markdown rich-text view.
const MONO_ITALIC_FONT: &str = "ferrite_mono_italic";
/// Font family used for bold proportional (body) text.
const UI_BOLD_FONT: &str = "ferrite_ui_bold";
/// Font family used for italic proportional (body) text.
const UI_ITALIC_FONT: &str = "ferrite_ui_italic";

/// Monospace candidates, best first.
///
/// Consolas comes first, following Notepad++: its dark theme ships with
/// Consolas and it is the face most Notepad++ users pick for the default
/// style. Its clear, evenly spaced digits also keep gutter line numbers tidy.
const MONO_CANDIDATES: &[&str] = &[
    "consola.ttf",
    "CascadiaMono.ttf",
    "DejaVuSansMono.ttf",
    "Menlo.ttc",
    "LiberationMono-Regular.ttf",
];

/// Line-number font size relative to the editor font size.
const LINE_NUMBER_SCALE: f32 = 0.85;
/// Smallest line-number size in logical pixels.
const LINE_NUMBER_MIN_SIZE: f32 = 10.0;
/// Largest line-number size in logical pixels.
const LINE_NUMBER_MAX_SIZE: f32 = 30.0;

/// UI text candidates, best first.
const UI_CANDIDATES: &[&str] = &[
    "segoeui.ttf",
    "SegUIVar.ttf",
    "DejaVuSans.ttf",
    "Helvetica.ttc",
    "LiberationSans-Regular.ttf",
];

/// CJK fallback candidates, best first.
const CJK_CANDIDATES: &[&str] = &[
    "msyh.ttc",
    "Deng.ttf",
    "simhei.ttf",
    "simsun.ttc",
    "NotoSansCJK-Regular.ttc",
    "PingFang.ttc",
];

/// Bold monospace candidates, best first.
const BOLD_MONO_CANDIDATES: &[&str] = &[
    "consolab.ttf",
    "DejaVuSansMono-Bold.ttf",
    "LiberationMono-Bold.ttf",
];

/// Bold proportional candidates, best first.
const BOLD_UI_CANDIDATES: &[&str] = &[
    "segoeuib.ttf",
    "DejaVuSans-Bold.ttf",
    "LiberationSans-Bold.ttf",
];

/// Italic monospace candidates, best first.
const ITALIC_MONO_CANDIDATES: &[&str] = &[
    "consolai.ttf",
    "DejaVuSansMono-Oblique.ttf",
    "LiberationMono-Italic.ttf",
];

/// Italic proportional candidates, best first.
const ITALIC_UI_CANDIDATES: &[&str] = &[
    "segoeuii.ttf",
    "DejaVuSans-Oblique.ttf",
    "LiberationSans-Italic.ttf",
];

/// Installs system fonts on `ctx`, falling back to egui's built-in fonts.
pub(crate) fn configure(ctx: &eframe::egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dirs = font_dirs();

    for (name, candidates) in [
        (MONO_FONT, MONO_CANDIDATES),
        (UI_FONT, UI_CANDIDATES),
        (CJK_FONT, CJK_CANDIDATES),
    ] {
        if let Some(data) = find_font(candidates, &dirs) {
            fonts.font_data.insert(name.to_owned(), data);
        }
    }

    for (name, candidates) in [
        (MONO_BOLD_FONT, BOLD_MONO_CANDIDATES),
        (MONO_ITALIC_FONT, ITALIC_MONO_CANDIDATES),
        (UI_BOLD_FONT, BOLD_UI_CANDIDATES),
        (UI_ITALIC_FONT, ITALIC_UI_CANDIDATES),
    ] {
        if let Some(data) = find_font(candidates, &dirs) {
            fonts.font_data.insert(name.to_owned(), data);
        }
    }

    prepend_family(&mut fonts, FontFamily::Monospace, MONO_FONT);
    prepend_family(&mut fonts, FontFamily::Proportional, UI_FONT);
    // CJK fallback goes last so Latin glyphs keep the primary font's look.
    append_family(&mut fonts, FontFamily::Monospace, CJK_FONT);
    append_family(&mut fonts, FontFamily::Proportional, CJK_FONT);

    // Named bold / italic families for the Markdown rich-text view. They are
    // always registered: when no bold or italic system face is available the
    // family simply shares the regular fallback chain.
    let mono_defaults = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let ui_defaults = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (name, base) in [
        (MONO_BOLD_FONT, mono_defaults.clone()),
        (MONO_ITALIC_FONT, mono_defaults),
        (UI_BOLD_FONT, ui_defaults.clone()),
        (UI_ITALIC_FONT, ui_defaults),
    ] {
        let mut list: Vec<String> = Vec::with_capacity(base.len() + 1);
        if fonts.font_data.contains_key(name) {
            list.push(name.to_owned());
        }
        for item in base {
            if !list.contains(&item) {
                list.push(item);
            }
        }
        fonts.families.insert(FontFamily::Name(name.into()), list);
    }
    ctx.set_fonts(fonts);
}

/// Returns the first loadable font from `candidates` in `dirs`.
fn find_font(candidates: &[&str], dirs: &[PathBuf]) -> Option<FontData> {
    for file in candidates {
        for dir in dirs {
            if let Some(data) = load_font(&dir.join(file)) {
                return Some(data);
            }
        }
    }
    None
}

/// Returns the font used for gutter line numbers.
///
/// Line numbers share the editor's monospace face at regular weight and a
/// slightly smaller size: Notepad++ draws them in the default style font
/// (never bold) so they act as quiet guides beside the document.
pub(crate) fn line_number_font(editor_size: f32) -> eframe::egui::FontId {
    let size = (editor_size * LINE_NUMBER_SCALE)
        .round()
        .clamp(LINE_NUMBER_MIN_SIZE, LINE_NUMBER_MAX_SIZE);
    eframe::egui::FontId::new(size, FontFamily::Monospace)
}

/// Builds the font id for rich-text Markdown segments.
///
/// `mono` selects the monospace family (code); `bold` and `italic` pick the
/// corresponding named family with a regular fallback.
pub(crate) fn rich_font(size: f32, mono: bool, bold: bool, italic: bool) -> eframe::egui::FontId {
    let family = if bold {
        FontFamily::Name(if mono { MONO_BOLD_FONT } else { UI_BOLD_FONT }.into())
    } else if italic {
        FontFamily::Name(
            if mono {
                MONO_ITALIC_FONT
            } else {
                UI_ITALIC_FONT
            }
            .into(),
        )
    } else if mono {
        FontFamily::Monospace
    } else {
        FontFamily::Proportional
    };
    eframe::egui::FontId::new(size, family)
}

fn prepend_family(fonts: &mut FontDefinitions, family: FontFamily, name: &str) {
    if !fonts.font_data.contains_key(name) {
        return;
    }
    let list = fonts.families.entry(family).or_default();
    list.retain(|item| item != name);
    list.insert(0, name.to_owned());
}

fn append_family(fonts: &mut FontDefinitions, family: FontFamily, name: &str) {
    if !fonts.font_data.contains_key(name) {
        return;
    }
    let list = fonts.families.entry(family).or_default();
    list.retain(|item| item != name);
    list.push(name.to_owned());
}

/// Returns the font directories that exist on this platform.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(windir) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(windir).join("Fonts"));
    }
    if cfg!(windows) {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
    } else if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
    } else {
        dirs.push(PathBuf::from("/usr/share/fonts/truetype"));
        dirs.push(PathBuf::from("/usr/share/fonts/opentype"));
    }
    dirs
}

/// Reads a font file and validates it well enough for epaint to parse.
fn load_font(path: &Path) -> Option<FontData> {
    let data = std::fs::read(path).ok()?;
    if !font_data_supported(&data, 0) {
        log::warn!("ignoring unsupported font file {}", path.display());
        return None;
    }
    let mut font = FontData::from_owned(data);
    font.index = 0;
    Some(font)
}

/// Returns `true` when the buffer starts with a supported OpenType/TrueType
/// signature and `index` addresses an existing face.
fn font_data_supported(data: &[u8], index: u32) -> bool {
    let Some(head) = data.get(..4) else {
        return false;
    };
    match head {
        [0x00, 0x01, 0x00, 0x00] | b"true" | b"typ1" | b"OTTO" => index == 0,
        b"ttcf" => {
            let count = data
                .get(8..12)
                .map(|bytes| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                .unwrap_or(0);
            index < count
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_and_unknown_data() {
        assert!(!font_data_supported(&[], 0));
        assert!(!font_data_supported(b"abc", 0));
        assert!(!font_data_supported(b"not a font file at all", 0));
        assert!(!font_data_supported(b"OTTO\0\0\0\0", 1));
        assert!(font_data_supported(b"OTTO\0\0\0\0", 0));
        assert!(font_data_supported(&[0, 1, 0, 0, 0, 0, 0, 0], 0));
    }

    #[test]
    fn validates_collection_indices() {
        let mut ttc = Vec::from(*b"ttcf");
        ttc.extend_from_slice(&[0, 1, 0, 0]);
        ttc.extend_from_slice(&2u32.to_be_bytes());
        ttc.extend_from_slice(&[0; 16]);
        assert!(font_data_supported(&ttc, 0));
        assert!(font_data_supported(&ttc, 1));
        assert!(!font_data_supported(&ttc, 2));
    }

    #[test]
    fn line_number_font_is_a_smaller_regular_mono_face() {
        let font = line_number_font(15.0);
        assert_eq!(font.size, 13.0);
        assert_eq!(font.family, FontFamily::Monospace);
        assert_eq!(line_number_font(8.0).size, LINE_NUMBER_MIN_SIZE);
        assert_eq!(line_number_font(48.0).size, LINE_NUMBER_MAX_SIZE);
    }

    #[test]
    fn configure_never_panics_without_fonts() {
        let ctx = eframe::egui::Context::default();
        configure(&ctx);
    }
}
