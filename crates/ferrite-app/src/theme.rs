//! Color palettes and egui styling for the dark and light themes.

use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, TextStyle, Visuals};
use ferrite_syntax::TokenKind;

/// Selects between the dark and light palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    /// Returns the theme for `dark`.
    pub(crate) fn from_dark(dark: bool) -> Self {
        if dark {
            Self::Dark
        } else {
            Self::Light
        }
    }

    /// Returns whether this is the dark theme.
    pub(crate) fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// Returns the opposite theme.
    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    /// Returns a short label for menus.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Dark => "深色主题",
            Self::Light => "浅色主题",
        }
    }
}

/// Frame with a solid fill and symmetric inner padding.
pub(crate) fn panel_frame(fill: Color32, x: f32, y: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(x, y))
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// Resolved colors for editor chrome, decorations and syntax tokens.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Palette {
    /// Theme this palette was built for.
    pub(crate) mode: ThemeMode,
    /// Editor background.
    pub(crate) bg: Color32,
    /// Default text color.
    pub(crate) fg: Color32,
    /// Background of menus, panels and dialogs.
    pub(crate) chrome_bg: Color32,
    /// Toolbar background.
    pub(crate) toolbar_bg: Color32,
    /// Side bar background.
    pub(crate) sidebar_bg: Color32,
    /// Line-number gutter background.
    pub(crate) gutter_bg: Color32,
    /// Muted foreground used by chrome icons and dimmed Markdown markers.
    pub(crate) gutter_fg: Color32,
    /// Resting line-number text in the gutter, independent of the accent-like
    /// `gutter_fg` used elsewhere.
    pub(crate) line_number: Color32,
    /// Line number of the caret line.
    pub(crate) gutter_active: Color32,
    /// Highlight behind the caret line.
    pub(crate) current_line: Color32,
    /// Selection background.
    pub(crate) selection: Color32,
    /// Caret color.
    pub(crate) caret: Color32,
    /// Divider lines and borders between chrome regions.
    pub(crate) separator: Color32,
    /// Strong accent used for active tab markers, focus and selections.
    pub(crate) accent: Color32,
    /// Folder glyph color in the explorer trees.
    pub(crate) folder: Color32,
    /// Resting background of buttons and inputs.
    pub(crate) widget_bg: Color32,
    /// Hovered background of buttons.
    pub(crate) hover_bg: Color32,
    /// Pressed background of buttons.
    pub(crate) pressed_bg: Color32,
    /// Active tab background.
    pub(crate) tab_active: Color32,
    /// Inactive tab background.
    pub(crate) tab_inactive: Color32,
    /// Hovered tab background.
    pub(crate) tab_hover: Color32,
    /// Divider drawn between adjacent tabs.
    pub(crate) tab_separator: Color32,
    /// Active tab text.
    pub(crate) tab_fg: Color32,
    /// Inactive tab text.
    pub(crate) tab_inactive_fg: Color32,
    /// Unsaved-change dot and warning emphasis.
    pub(crate) dirty: Color32,
    /// Background of search match highlights.
    pub(crate) match_bg: Color32,
    /// Background of marked matches (the "mark" tab).
    pub(crate) mark_bg: Color32,
    /// Background of the matching bracket under the caret.
    pub(crate) bracket_bg: Color32,
    /// Color of visible whitespace markers.
    pub(crate) whitespace: Color32,
    /// Vertical indentation guides.
    pub(crate) indent_guide: Color32,
    /// Bookmark ribbon color.
    pub(crate) bookmark: Color32,
    /// Error text color.
    pub(crate) error: Color32,
    /// Background behind inline code and fenced code blocks.
    pub(crate) code_bg: Color32,
    /// Vertical bar marking blockquote lines.
    pub(crate) quote_bar: Color32,
}

impl Palette {
    /// Builds the palette for `mode`.
    pub(crate) fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                mode,
                bg: rgb(31, 31, 31),
                fg: rgb(212, 212, 212),
                chrome_bg: rgb(24, 24, 24),
                toolbar_bg: rgb(24, 24, 24),
                sidebar_bg: rgb(24, 24, 24),
                // Notepad++ DarkModeDefault: darker margin, neutral grey digits.
                gutter_bg: rgb(24, 24, 24),
                gutter_fg: rgb(110, 118, 129),
                line_number: rgb(138, 138, 138),
                gutter_active: rgb(225, 228, 232),
                current_line: rgb(42, 45, 46),
                selection: rgb(38, 79, 120),
                caret: rgb(220, 220, 220),
                separator: rgb(56, 56, 58),
                accent: rgb(0, 122, 204),
                folder: rgb(226, 184, 86),
                widget_bg: rgb(45, 45, 45),
                hover_bg: rgb(52, 52, 56),
                pressed_bg: rgb(66, 66, 72),
                tab_active: rgb(31, 31, 31),
                tab_inactive: rgb(28, 28, 29),
                tab_hover: rgb(36, 36, 38),
                tab_separator: rgb(60, 60, 64),
                tab_fg: rgb(228, 228, 228),
                tab_inactive_fg: rgb(150, 150, 155),
                dirty: rgb(232, 164, 64),
                match_bg: rgba(122, 96, 36, 92),
                mark_bg: rgba(78, 46, 122, 110),
                bracket_bg: rgb(58, 70, 86),
                whitespace: rgb(90, 95, 105),
                indent_guide: rgb(56, 56, 56),
                bookmark: rgb(80, 160, 240),
                error: rgb(240, 90, 90),
                code_bg: rgb(40, 43, 48),
                quote_bar: rgb(72, 94, 116),
            },
            ThemeMode::Light => Self {
                mode,
                bg: rgb(255, 255, 255),
                fg: rgb(31, 31, 31),
                chrome_bg: rgb(243, 243, 243),
                toolbar_bg: rgb(243, 243, 243),
                sidebar_bg: rgb(247, 247, 247),
                // Notepad++ default theme: line-number margin #E4E4E4 with
                // #808080 digits.
                gutter_bg: rgb(228, 228, 228),
                gutter_fg: rgb(160, 160, 160),
                line_number: rgb(128, 128, 128),
                gutter_active: rgb(31, 31, 31),
                current_line: rgb(237, 244, 250),
                selection: rgb(173, 214, 255),
                caret: rgb(31, 31, 31),
                separator: rgb(212, 212, 212),
                accent: rgb(0, 103, 184),
                folder: rgb(222, 162, 44),
                widget_bg: rgb(236, 236, 236),
                hover_bg: rgb(226, 226, 226),
                pressed_bg: rgb(212, 212, 212),
                tab_active: rgb(255, 255, 255),
                tab_inactive: rgb(238, 238, 238),
                tab_hover: rgb(230, 230, 230),
                tab_separator: rgb(204, 204, 208),
                tab_fg: rgb(31, 31, 31),
                tab_inactive_fg: rgb(100, 100, 100),
                dirty: rgb(196, 106, 0),
                match_bg: rgba(255, 214, 102, 130),
                mark_bg: rgba(66, 48, 104, 115),
                bracket_bg: rgb(222, 233, 247),
                whitespace: rgb(165, 165, 165),
                indent_guide: rgb(224, 224, 224),
                bookmark: rgb(0, 103, 184),
                error: rgb(196, 43, 28),
                code_bg: rgb(240, 242, 245),
                quote_bar: rgb(178, 194, 210),
            },
        }
    }

    /// Returns the accent color with an alpha channel, used for subtle
    /// selected-state fills in flat chips and toolbar buttons.
    pub(crate) fn accent_alpha(&self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), alpha)
    }

    /// Maps a lexer token kind to its display color.
    pub(crate) fn token_color(&self, kind: TokenKind) -> Color32 {
        match self.mode {
            ThemeMode::Dark => match kind {
                TokenKind::Plain => self.fg,
                TokenKind::Keyword => rgb(86, 156, 214),
                TokenKind::Type => rgb(78, 201, 176),
                TokenKind::Constant => rgb(79, 193, 255),
                TokenKind::Builtin => rgb(220, 220, 170),
                TokenKind::String => rgb(206, 145, 120),
                TokenKind::Number => rgb(181, 206, 168),
                TokenKind::Comment => rgb(106, 153, 85),
                TokenKind::Operator => rgb(212, 212, 212),
                TokenKind::Punctuation => rgb(170, 170, 170),
                TokenKind::Function => rgb(220, 220, 170),
                TokenKind::Attribute => rgb(156, 220, 254),
                TokenKind::Heading => rgb(86, 156, 214),
                TokenKind::Link => rgb(55, 148, 255),
            },
            ThemeMode::Light => match kind {
                TokenKind::Plain => self.fg,
                TokenKind::Keyword => rgb(0, 0, 255),
                TokenKind::Type => rgb(38, 127, 153),
                TokenKind::Constant => rgb(0, 112, 193),
                TokenKind::Builtin => rgb(121, 94, 38),
                TokenKind::String => rgb(163, 21, 21),
                TokenKind::Number => rgb(9, 134, 88),
                TokenKind::Comment => rgb(0, 128, 0),
                // Operators intentionally keep the default foreground color,
                // matching the VS Code Light+ palette this theme is based on.
                TokenKind::Operator => rgb(31, 31, 31),
                TokenKind::Punctuation => rgb(70, 70, 70),
                TokenKind::Function => rgb(121, 94, 38),
                TokenKind::Attribute => rgb(4, 81, 165),
                TokenKind::Heading => rgb(0, 0, 255),
                TokenKind::Link => rgb(0, 0, 238),
            },
        }
    }

    /// Builds the egui visuals matching this palette.
    pub(crate) fn visuals(&self) -> Visuals {
        let mut visuals = match self.mode {
            ThemeMode::Dark => Visuals::dark(),
            ThemeMode::Light => Visuals::light(),
        };
        visuals.panel_fill = self.chrome_bg;
        visuals.window_fill = self.chrome_bg;
        visuals.extreme_bg_color = self.bg;
        visuals.faint_bg_color = self.current_line;
        visuals.code_bg_color = self.widget_bg;
        visuals.selection.bg_fill = self.selection;
        visuals.selection.stroke = Stroke::new(1.0_f32, self.fg);
        visuals.hyperlink_color = self.token_color(TokenKind::Link);
        visuals.window_stroke = Stroke::new(1.0_f32, self.separator);
        visuals.window_rounding = egui::Rounding::same(8.0);
        visuals.menu_rounding = egui::Rounding::same(6.0);
        visuals.window_shadow = egui::epaint::Shadow {
            offset: egui::vec2(0.0, 6.0),
            blur: 18.0,
            spread: 0.0,
            color: Color32::from_black_alpha(96),
        };
        visuals.popup_shadow = egui::epaint::Shadow {
            offset: egui::vec2(0.0, 4.0),
            blur: 12.0,
            spread: 0.0,
            color: Color32::from_black_alpha(80),
        };

        let text = Stroke::new(1.0_f32, self.fg);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_fill = self.chrome_bg;
        widgets.noninteractive.weak_bg_fill = self.chrome_bg;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.separator);
        widgets.noninteractive.fg_stroke = text;
        widgets.noninteractive.rounding = egui::Rounding::same(4.0);

        widgets.inactive.bg_fill = self.widget_bg;
        widgets.inactive.weak_bg_fill = self.widget_bg;
        widgets.inactive.bg_stroke = Stroke::new(1.0_f32, self.separator);
        widgets.inactive.fg_stroke = text;
        widgets.inactive.rounding = egui::Rounding::same(4.0);

        widgets.hovered.bg_fill = self.hover_bg;
        widgets.hovered.weak_bg_fill = self.hover_bg;
        widgets.hovered.bg_stroke = Stroke::new(1.0_f32, self.accent);
        widgets.hovered.fg_stroke = Stroke::new(1.5_f32, self.fg);
        widgets.hovered.rounding = egui::Rounding::same(4.0);

        widgets.active.bg_fill = self.pressed_bg;
        widgets.active.weak_bg_fill = self.pressed_bg;
        widgets.active.bg_stroke = Stroke::new(1.0_f32, self.accent);
        widgets.active.fg_stroke = Stroke::new(1.5_f32, self.fg);
        widgets.active.rounding = egui::Rounding::same(4.0);

        widgets.open.bg_fill = self.pressed_bg;
        widgets.open.weak_bg_fill = self.pressed_bg;
        widgets.open.bg_stroke = Stroke::new(1.0_f32, self.separator);
        widgets.open.fg_stroke = text;
        widgets.open.rounding = egui::Rounding::same(4.0);
        visuals
    }

    /// Applies the palette and typography to an egui context.
    ///
    /// The egui theme preference is pinned to the palette's mode so that the
    /// operating system's light/dark setting cannot replace the custom widget
    /// visuals between frames.
    pub(crate) fn apply(&self, ctx: &egui::Context) {
        let theme = match self.mode {
            ThemeMode::Dark => egui::Theme::Dark,
            ThemeMode::Light => egui::Theme::Light,
        };
        ctx.set_theme(theme);
        ctx.set_visuals(self.visuals());
        ctx.style_mut(|style| {
            style.text_styles = [
                (
                    TextStyle::Heading,
                    FontId::new(17.0, FontFamily::Proportional),
                ),
                (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
                (
                    TextStyle::Monospace,
                    FontId::new(12.5, FontFamily::Monospace),
                ),
                (
                    TextStyle::Button,
                    FontId::new(12.5, FontFamily::Proportional),
                ),
                (
                    TextStyle::Small,
                    FontId::new(10.5, FontFamily::Proportional),
                ),
            ]
            .into();
            style.spacing.item_spacing = egui::vec2(6.0, 3.0);
            style.spacing.button_padding = egui::vec2(7.0, 2.0);
            style.spacing.interact_size = egui::vec2(30.0, 18.0);
            style.spacing.menu_margin = egui::Margin::same(4.0);
            style.spacing.window_margin = egui::Margin::same(10.0);
            style.spacing.indent = 15.0;
            style.spacing.scroll.bar_width = 9.0;
            style.spacing.scroll.floating = true;
            style.visuals = self.visuals();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_kind_is_colored_differently_from_plain() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = Palette::for_mode(mode);
            for kind in [
                TokenKind::Keyword,
                TokenKind::Type,
                TokenKind::Constant,
                TokenKind::Builtin,
                TokenKind::String,
                TokenKind::Number,
                TokenKind::Comment,
                TokenKind::Punctuation,
                TokenKind::Function,
                TokenKind::Attribute,
                TokenKind::Heading,
                TokenKind::Link,
            ] {
                assert_ne!(palette.token_color(kind), palette.fg, "{mode:?} {kind:?}");
            }
            // Operators deliberately share the plain text color (VS Code
            // Dark+/Light+ behavior), so they are checked separately.
            assert_eq!(
                palette.token_color(TokenKind::Operator),
                palette.fg,
                "{mode:?} Operator"
            );
        }
    }

    #[test]
    fn toggle_switches_back_and_forth() {
        assert_eq!(ThemeMode::Dark.toggled(), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.toggled(), ThemeMode::Dark);
        assert_eq!(ThemeMode::from_dark(true), ThemeMode::Dark);
        assert!(ThemeMode::Dark.is_dark());
        assert!(!ThemeMode::Light.is_dark());
    }

    #[test]
    fn chrome_colors_are_contrasting_in_both_themes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = Palette::for_mode(mode);
            assert_ne!(palette.bg, palette.fg);
            assert_ne!(palette.tab_active, palette.tab_inactive);
            assert_ne!(palette.tab_separator, palette.chrome_bg);
            assert_ne!(palette.tab_separator, palette.tab_inactive);
            assert_ne!(palette.selection, palette.bg);
            assert_ne!(palette.accent, palette.bg);
            // The gutter reads as its own quiet margin, like Notepad++.
            assert_ne!(palette.gutter_bg, palette.bg);
            assert_ne!(palette.line_number, palette.gutter_bg);
            assert_ne!(palette.gutter_active, palette.line_number);
        }
    }

    #[test]
    fn apply_pins_theme_and_installs_custom_widget_colors() {
        let ctx = egui::Context::default();
        let dark = Palette::for_mode(ThemeMode::Dark);
        dark.apply(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        let style = ctx.style();
        assert_eq!(
            style.visuals.widgets.inactive.fg_stroke.color, dark.fg,
            "menu/button text must use the palette foreground"
        );
        assert_eq!(
            style.visuals.widgets.noninteractive.bg_stroke.color, dark.separator,
            "separators must use the palette separator color"
        );
        let light = Palette::for_mode(ThemeMode::Light);
        light.apply(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Light);
        assert_eq!(ctx.style().visuals.panel_fill, light.chrome_bg);
    }
}
