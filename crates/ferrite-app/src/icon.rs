//! Notepad window icon embedded from the generated icon asset.
//!
//! `scripts/generate_icon.py` draws the notepad (blue binding header, metal
//! spiral rings, red margin line, ruled handwriting bars and dog-ear corner)
//! and writes `assets/icon_64.rgba` alongside `assets/icon.ico`, which
//! `build.rs` embeds into the Windows executable resources.

use eframe::egui::IconData;

/// Edge length of the embedded window icon in pixels.
pub(crate) const ICON_SIZE: u32 = 64;

const ICON_RGBA: &[u8] = include_bytes!("../../../assets/icon_64.rgba");

/// Returns the 64x64 RGBA notepad icon used for the window and taskbar.
pub(crate) fn app_icon() -> IconData {
    IconData {
        rgba: ICON_RGBA.to_vec(),
        width: ICON_SIZE,
        height: ICON_SIZE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_expected_layout_and_transparent_corners() {
        let icon = app_icon();
        let size = ICON_SIZE as usize;
        assert_eq!(icon.width, ICON_SIZE);
        assert_eq!(icon.height, ICON_SIZE);
        assert_eq!(icon.rgba.len(), size * size * 4);
        // Corner pixels lie outside the notepad page.
        assert_eq!(icon.rgba[3], 0);
        let last = (size * size - 1) * 4;
        assert_eq!(icon.rgba[last + 3], 0);
        // Contains both opaque paper pixels and blue binding pixels.
        assert!(icon
            .rgba
            .chunks_exact(4)
            .any(|px| px[3] == 255 && px[0] > 240));
        assert!(icon
            .rgba
            .chunks_exact(4)
            .any(|px| px[3] == 255 && px[2] > 180 && px[0] < 100));
    }
}
