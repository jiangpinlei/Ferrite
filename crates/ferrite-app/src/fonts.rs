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

/// Monospace candidates, best first.
const MONO_CANDIDATES: &[&str] = &[
    "CascadiaMono.ttf",
    "consola.ttf",
    "DejaVuSansMono.ttf",
    "Menlo.ttc",
    "LiberationMono-Regular.ttf",
];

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

/// Installs system fonts on `ctx`, falling back to egui's built-in fonts.
pub(crate) fn configure(ctx: &eframe::egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut changed = false;

    for (dir, file) in candidate_files() {
        let path = dir.join(file);
        let Some(data) = load_font(&path) else {
            continue;
        };
        if let Some(name) = match file {
            f if MONO_CANDIDATES.contains(&f) => Some(MONO_FONT),
            f if UI_CANDIDATES.contains(&f) => Some(UI_FONT),
            f if CJK_CANDIDATES.contains(&f) => Some(CJK_FONT),
            _ => None,
        } {
            if !fonts.font_data.contains_key(name) {
                fonts.font_data.insert(name.to_owned(), data);
                changed = true;
            }
        }
    }

    if !changed {
        return;
    }

    prepend_family(&mut fonts, FontFamily::Monospace, MONO_FONT);
    prepend_family(&mut fonts, FontFamily::Proportional, UI_FONT);
    // CJK fallback goes last so Latin glyphs keep the primary font's look.
    append_family(&mut fonts, FontFamily::Monospace, CJK_FONT);
    append_family(&mut fonts, FontFamily::Proportional, CJK_FONT);
    // Menlo/Segoe UI lack some symbols; keep emoji fallbacks reachable.
    ctx.set_fonts(fonts);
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

/// Pairs of `(directory, file name)` in priority order.
fn candidate_files() -> Vec<(PathBuf, &'static str)> {
    let dirs = font_dirs();
    let mut result = Vec::new();
    for candidates in [MONO_CANDIDATES, UI_CANDIDATES, CJK_CANDIDATES] {
        for file in candidates {
            for dir in &dirs {
                result.push((dir.clone(), *file));
            }
        }
    }
    result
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
    fn configure_never_panics_without_fonts() {
        let ctx = eframe::egui::Context::default();
        configure(&ctx);
    }
}
