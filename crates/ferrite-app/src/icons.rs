//! Vector toolbar and sidebar icons painted directly with egui primitives.
//!
//! Using hand-drawn vector strokes keeps the application independent of icon
//! fonts and image assets, scales cleanly with DPI and follows the active
//! theme color.

use eframe::egui::{pos2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke};

/// Icons shown in the toolbar and side panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    /// New document.
    New,
    /// Open file.
    Open,
    /// Open folder / workspace.
    Folder,
    /// Save.
    Save,
    /// Save all tabs.
    SaveAll,
    /// Close.
    Close,
    /// Cut.
    Cut,
    /// Copy.
    Copy,
    /// Paste.
    Paste,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Find.
    Find,
    /// Replace.
    Replace,
    /// Zoom in.
    ZoomIn,
    /// Zoom out.
    ZoomOut,
    /// Word wrap.
    Wrap,
    /// Show whitespace.
    Whitespace,
    /// Sidebar toggle.
    Sidebar,
    /// Collapse the workspace sidebar.
    CollapseSidebar,
    /// Theme switch.
    Theme,
    /// Preferences.
    Settings,
    /// Command palette.
    Command,
    /// Toggle bookmark.
    Bookmark,
    /// Fullscreen.
    Fullscreen,
    /// Run the current file.
    Play,
    /// Refresh.
    Refresh,
    /// New file in the workspace tree.
    File,
    /// Chevron pointing right (collapsed tree node).
    ChevronRight,
    /// Chevron pointing down (expanded tree node).
    ChevronDown,
    /// Plus sign (new tab / add).
    Plus,
    /// Column / rectangular selection mode.
    ColumnMode,
    /// Chevron pointing left (previous).
    ChevronLeft,
    /// Plain arrow pointing up.
    ArrowUp,
    /// Plain arrow pointing down.
    ArrowDown,
    /// Exit application (power symbol).
    Exit,
    /// Delete (trash can).
    Delete,
    /// Select all (marquee with handles).
    SelectAll,
    /// Duplicate the current line.
    DuplicateLine,
    /// Delete the current line.
    DeleteLine,
    /// Move the current line up.
    MoveLineUp,
    /// Move the current line down.
    MoveLineDown,
    /// Toggle line comment (speech bubble).
    Comment,
    /// Increase indentation.
    Indent,
    /// Decrease indentation.
    Unindent,
    /// Convert the selection to upper case.
    UpperCase,
    /// Convert the selection to lower case.
    LowerCase,
    /// Eraser: trim whitespace or clear marks.
    Eraser,
    /// Sort lines ascending.
    SortAsc,
    /// Sort lines descending.
    SortDesc,
    /// Collapse (fold) the current block.
    Fold,
    /// Collapse every foldable block.
    FoldAll,
    /// Expand every folded block.
    UnfoldAll,
    /// Pretty print / format the document.
    Format,
    /// Minify / compress the document.
    Minify,
    /// Go to a specific line.
    GotoLine,
    /// Find the next match.
    FindNext,
    /// Find the previous match.
    FindPrev,
    /// Find across files (folder with magnifier).
    FindInFiles,
    /// Count matches (number sign).
    Count,
    /// Mark all matches (marker pen).
    MarkAll,
    /// Line-number gutter.
    LineNumbers,
    /// Syntax highlighting.
    Highlight,
    /// Highlight the caret line.
    CurrentLine,
    /// Indentation guides.
    IndentGuides,
    /// Toggle the toolbar.
    Toolbar,
    /// Reset font size ("Aa").
    FontSize,
    /// Recently opened files (clock).
    Recent,
    /// Explorer search.
    Search,
    /// Hierarchical tree view.
    TreeView,
    /// Flat list view.
    ListView,
    /// Plugin (power plug).
    Plugin,
    /// Keyboard shortcuts.
    Keyboard,
    /// SSH remote explorer (server).
    Remote,
    /// About / information.
    Info,
}

fn point(rect: Rect, x: f32, y: f32) -> Pos2 {
    pos2(
        rect.left() + rect.width() * (x / 24.0),
        rect.top() + rect.height() * (y / 24.0),
    )
}

fn polyline(painter: &Painter, rect: Rect, points: &[(f32, f32)], stroke: Stroke) {
    let pts: Vec<Pos2> = points.iter().map(|&(x, y)| point(rect, x, y)).collect();
    painter.add(Shape::line(pts, stroke));
}

fn closed(painter: &Painter, rect: Rect, points: &[(f32, f32)], stroke: Stroke) {
    let pts: Vec<Pos2> = points.iter().map(|&(x, y)| point(rect, x, y)).collect();
    painter.add(Shape::closed_line(pts, stroke));
}

fn segment(painter: &Painter, rect: Rect, from: (f32, f32), to: (f32, f32), stroke: Stroke) {
    painter.line_segment(
        [point(rect, from.0, from.1), point(rect, to.0, to.1)],
        stroke,
    );
}

fn circle(painter: &Painter, rect: Rect, x: f32, y: f32, r: f32, stroke: Stroke) {
    let radius = rect.width() * (r / 24.0);
    painter.circle_stroke(point(rect, x, y), radius, stroke);
}

fn dot(painter: &Painter, rect: Rect, x: f32, y: f32, r: f32, color: Color32) {
    let radius = rect.width() * (r / 24.0);
    painter.circle_filled(point(rect, x, y), radius, color);
}

fn frame(painter: &Painter, rect: Rect, min: (f32, f32), max: (f32, f32), stroke: Stroke) {
    let r = Rect::from_min_max(point(rect, min.0, min.1), point(rect, max.0, max.1));
    painter.rect_stroke(r, 1.5, stroke);
}

fn floppy(painter: &Painter, rect: Rect, ox: f32, oy: f32, stroke: Stroke) {
    closed(
        painter,
        rect,
        &[
            (3.0 + ox, 3.0 + oy),
            (16.0 + ox, 3.0 + oy),
            (20.0 + ox, 7.0 + oy),
            (20.0 + ox, 20.0 + oy),
            (3.0 + ox, 20.0 + oy),
        ],
        stroke,
    );
    frame(
        painter,
        rect,
        (7.0 + ox, 3.0 + oy),
        (15.0 + ox, 9.0 + oy),
        stroke,
    );
    frame(
        painter,
        rect,
        (6.0 + ox, 13.0 + oy),
        (17.0 + ox, 20.0 + oy),
        stroke,
    );
}

/// Paints `icon` centered inside `rect`.
pub(crate) fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let width = (rect.width() * 0.075).clamp(1.2, 2.0);
    let stroke = Stroke::new(width, color);
    match icon {
        Icon::New => {
            closed(
                painter,
                rect,
                &[
                    (6.0, 3.0),
                    (14.0, 3.0),
                    (18.0, 7.0),
                    (18.0, 21.0),
                    (6.0, 21.0),
                ],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(14.0, 3.0), (14.0, 7.0), (18.0, 7.0)],
                stroke,
            );
            segment(painter, rect, (12.0, 12.0), (12.0, 18.0), stroke);
            segment(painter, rect, (9.0, 15.0), (15.0, 15.0), stroke);
        }
        Icon::Open => {
            closed(
                painter,
                rect,
                &[
                    (3.0, 6.0),
                    (9.0, 6.0),
                    (11.0, 8.0),
                    (21.0, 8.0),
                    (21.0, 19.0),
                    (3.0, 19.0),
                ],
                stroke,
            );
            segment(painter, rect, (3.0, 11.0), (21.0, 11.0), stroke);
        }
        Icon::Folder => {
            closed(
                painter,
                rect,
                &[
                    (3.0, 6.0),
                    (9.0, 6.0),
                    (11.0, 8.5),
                    (21.0, 8.5),
                    (21.0, 19.0),
                    (3.0, 19.0),
                ],
                stroke,
            );
        }
        Icon::Remote => {
            closed(
                painter,
                rect,
                &[(4.0, 5.0), (20.0, 5.0), (20.0, 19.0), (4.0, 19.0)],
                stroke,
            );
            segment(painter, rect, (4.0, 10.0), (20.0, 10.0), stroke);
            dot(painter, rect, 8.0, 7.5, 1.1, color);
            dot(painter, rect, 12.0, 7.5, 1.1, color);
            segment(painter, rect, (12.0, 10.0), (12.0, 19.0), stroke);
        }
        Icon::Save => floppy(painter, rect, 0.0, 0.0, stroke),
        Icon::SaveAll => {
            floppy(painter, rect, 0.0, 2.0, stroke);
            polyline(
                painter,
                rect,
                &[(2.0, 4.0), (2.0, 19.0), (14.0, 19.0)],
                stroke,
            );
        }
        Icon::Close => {
            segment(painter, rect, (6.0, 6.0), (18.0, 18.0), stroke);
            segment(painter, rect, (18.0, 6.0), (6.0, 18.0), stroke);
        }
        Icon::Cut => {
            circle(painter, rect, 7.0, 6.0, 2.6, stroke);
            circle(painter, rect, 7.0, 18.0, 2.6, stroke);
            segment(painter, rect, (9.0, 7.5), (19.0, 19.0), stroke);
            segment(painter, rect, (9.0, 16.5), (19.0, 5.0), stroke);
        }
        Icon::Copy => {
            frame(painter, rect, (8.0, 8.0), (20.0, 20.0), stroke);
            polyline(
                painter,
                rect,
                &[(5.0, 16.0), (5.0, 4.0), (16.0, 4.0)],
                stroke,
            );
        }
        Icon::Paste => {
            frame(painter, rect, (5.0, 5.0), (19.0, 21.0), stroke);
            frame(painter, rect, (9.0, 3.0), (15.0, 6.0), stroke);
            segment(painter, rect, (9.0, 11.0), (15.0, 11.0), stroke);
            segment(painter, rect, (9.0, 15.0), (15.0, 15.0), stroke);
        }
        Icon::Undo => {
            polyline(
                painter,
                rect,
                &[
                    (7.0, 7.0),
                    (13.0, 6.0),
                    (18.0, 9.0),
                    (19.0, 14.0),
                    (15.0, 18.0),
                    (9.0, 18.0),
                ],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(11.0, 3.0), (7.0, 7.0), (11.0, 11.0)],
                stroke,
            );
        }
        Icon::Redo => {
            polyline(
                painter,
                rect,
                &[
                    (17.0, 7.0),
                    (11.0, 6.0),
                    (6.0, 9.0),
                    (5.0, 14.0),
                    (9.0, 18.0),
                    (15.0, 18.0),
                ],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(13.0, 3.0), (17.0, 7.0), (13.0, 11.0)],
                stroke,
            );
        }
        Icon::Find => {
            circle(painter, rect, 10.0, 10.0, 5.5, stroke);
            segment(painter, rect, (14.2, 14.2), (20.0, 20.0), stroke);
        }
        Icon::Replace => {
            segment(painter, rect, (4.0, 8.0), (19.0, 8.0), stroke);
            polyline(
                painter,
                rect,
                &[(16.0, 5.0), (19.0, 8.0), (16.0, 11.0)],
                stroke,
            );
            segment(painter, rect, (20.0, 16.0), (5.0, 16.0), stroke);
            polyline(
                painter,
                rect,
                &[(8.0, 13.0), (5.0, 16.0), (8.0, 19.0)],
                stroke,
            );
        }
        Icon::ZoomIn => {
            circle(painter, rect, 10.0, 10.0, 5.5, stroke);
            segment(painter, rect, (14.2, 14.2), (20.0, 20.0), stroke);
            segment(painter, rect, (7.5, 10.0), (12.5, 10.0), stroke);
            segment(painter, rect, (10.0, 7.5), (10.0, 12.5), stroke);
        }
        Icon::ZoomOut => {
            circle(painter, rect, 10.0, 10.0, 5.5, stroke);
            segment(painter, rect, (14.2, 14.2), (20.0, 20.0), stroke);
            segment(painter, rect, (7.5, 10.0), (12.5, 10.0), stroke);
        }
        Icon::Wrap => {
            segment(painter, rect, (4.0, 6.0), (20.0, 6.0), stroke);
            polyline(
                painter,
                rect,
                &[(4.0, 11.0), (19.0, 11.0), (19.0, 16.0), (8.0, 16.0)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(11.0, 13.0), (8.0, 16.0), (11.0, 19.0)],
                stroke,
            );
            segment(painter, rect, (4.0, 21.0), (13.0, 21.0), stroke);
        }
        Icon::Whitespace => {
            for row in 0..2 {
                let y = 8.0 + row as f32 * 8.0;
                for x in [7.0, 12.0, 17.0] {
                    dot(painter, rect, x, y, 1.2, color);
                }
            }
        }
        Icon::Sidebar => {
            frame(painter, rect, (3.0, 4.0), (21.0, 20.0), stroke);
            segment(painter, rect, (9.0, 4.0), (9.0, 20.0), stroke);
            segment(painter, rect, (5.5, 8.0), (7.0, 8.0), stroke);
            segment(painter, rect, (5.5, 11.0), (7.0, 11.0), stroke);
        }
        Icon::CollapseSidebar => {
            frame(painter, rect, (3.0, 4.0), (21.0, 20.0), stroke);
            segment(painter, rect, (9.0, 4.0), (9.0, 20.0), stroke);
            polyline(
                painter,
                rect,
                &[(17.0, 9.0), (14.0, 12.0), (17.0, 15.0)],
                stroke,
            );
        }
        Icon::Theme => {
            circle(painter, rect, 12.0, 12.0, 4.5, stroke);
            for (dx, dy) in [
                (0.0_f32, -9.0_f32),
                (0.0, 9.0),
                (-9.0, 0.0),
                (9.0, 0.0),
                (-6.4, -6.4),
                (6.4, -6.4),
                (-6.4, 6.4),
                (6.4, 6.4),
            ] {
                let inner = if dx == 0.0 || dy == 0.0 { 7.0 } else { 5.5 };
                let len = (dx * dx + dy * dy).sqrt();
                if len > 0.0 {
                    segment(
                        painter,
                        rect,
                        (12.0 + dx / len * inner, 12.0 + dy / len * inner),
                        (12.0 + dx / len * 9.0, 12.0 + dy / len * 9.0),
                        stroke,
                    );
                }
            }
        }
        Icon::Settings => {
            circle(painter, rect, 12.0, 12.0, 3.2, stroke);
            circle(painter, rect, 12.0, 12.0, 6.2, stroke);
            for step in 0..8 {
                let angle = std::f32::consts::TAU * step as f32 / 8.0;
                let (sin, cos) = angle.sin_cos();
                segment(
                    painter,
                    rect,
                    (12.0 + cos * 6.2, 12.0 + sin * 6.2),
                    (12.0 + cos * 8.6, 12.0 + sin * 8.6),
                    stroke,
                );
            }
        }
        Icon::Command => {
            polyline(
                painter,
                rect,
                &[(6.0, 6.0), (13.0, 12.0), (6.0, 18.0)],
                stroke,
            );
            segment(painter, rect, (14.0, 18.0), (20.0, 18.0), stroke);
        }
        Icon::Bookmark => {
            closed(
                painter,
                rect,
                &[
                    (7.0, 4.0),
                    (17.0, 4.0),
                    (17.0, 20.0),
                    (12.0, 16.0),
                    (7.0, 20.0),
                ],
                stroke,
            );
        }
        Icon::Fullscreen => {
            polyline(painter, rect, &[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)], stroke);
            polyline(
                painter,
                rect,
                &[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)],
                stroke,
            );
        }
        Icon::Play => {
            let points = vec![
                point(rect, 7.5, 4.8),
                point(rect, 19.0, 12.0),
                point(rect, 7.5, 19.2),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Icon::Refresh => {
            let mut points = Vec::with_capacity(10);
            for step in 0..10 {
                let angle =
                    -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * step as f32 / 12.0;
                let (sin, cos) = angle.sin_cos();
                points.push((12.0 + cos * 6.5, 12.0 + sin * 6.5));
            }
            polyline(painter, rect, &points, stroke);
            polyline(
                painter,
                rect,
                &[(14.0, 3.0), (19.0, 6.0), (14.0, 9.0)],
                stroke,
            );
        }
        Icon::File => {
            closed(
                painter,
                rect,
                &[
                    (6.0, 3.0),
                    (14.0, 3.0),
                    (18.0, 7.0),
                    (18.0, 21.0),
                    (6.0, 21.0),
                ],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(14.0, 3.0), (14.0, 7.0), (18.0, 7.0)],
                stroke,
            );
        }
        Icon::ChevronRight => {
            polyline(
                painter,
                rect,
                &[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)],
                stroke,
            );
        }
        Icon::ChevronDown => {
            polyline(
                painter,
                rect,
                &[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)],
                stroke,
            );
        }
        Icon::Plus => {
            segment(painter, rect, (12.0, 5.0), (12.0, 19.0), stroke);
            segment(painter, rect, (5.0, 12.0), (19.0, 12.0), stroke);
        }
        Icon::ColumnMode => {
            frame(painter, rect, (4.0, 5.0), (20.0, 19.0), stroke);
            segment(painter, rect, (9.0, 5.0), (9.0, 19.0), stroke);
            segment(painter, rect, (15.0, 5.0), (15.0, 19.0), stroke);
            segment(painter, rect, (5.5, 12.0), (7.8, 12.0), stroke);
            segment(painter, rect, (10.5, 12.0), (13.8, 12.0), stroke);
        }
        Icon::ChevronLeft => {
            polyline(
                painter,
                rect,
                &[(15.0, 6.0), (9.0, 12.0), (15.0, 18.0)],
                stroke,
            );
        }
        Icon::ArrowUp => {
            segment(painter, rect, (12.0, 20.0), (12.0, 5.0), stroke);
            polyline(
                painter,
                rect,
                &[(6.5, 10.5), (12.0, 5.0), (17.5, 10.5)],
                stroke,
            );
        }
        Icon::ArrowDown => {
            segment(painter, rect, (12.0, 4.0), (12.0, 19.0), stroke);
            polyline(
                painter,
                rect,
                &[(6.5, 13.5), (12.0, 19.0), (17.5, 13.5)],
                stroke,
            );
        }
        Icon::Exit => {
            let mut points = Vec::with_capacity(20);
            let start = -std::f32::consts::FRAC_PI_2 + 0.75;
            let sweep = std::f32::consts::TAU - 1.5;
            for step in 0..=18 {
                let angle = start + sweep * step as f32 / 18.0;
                let (sin, cos) = angle.sin_cos();
                points.push((12.0 + cos * 6.8, 13.0 + sin * 6.8));
            }
            polyline(painter, rect, &points, stroke);
            segment(painter, rect, (12.0, 3.2), (12.0, 11.5), stroke);
        }
        Icon::Delete => {
            segment(painter, rect, (4.5, 6.5), (19.5, 6.5), stroke);
            polyline(
                painter,
                rect,
                &[(9.5, 6.5), (9.5, 4.3), (14.5, 4.3), (14.5, 6.5)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(6.2, 6.5), (7.2, 20.3), (16.8, 20.3), (17.8, 6.5)],
                stroke,
            );
            segment(painter, rect, (10.0, 10.2), (10.0, 17.2), stroke);
            segment(painter, rect, (14.0, 10.2), (14.0, 17.2), stroke);
        }
        Icon::SelectAll => {
            frame(painter, rect, (4.0, 5.0), (20.0, 19.0), stroke);
            for (x, y) in [(6.2, 7.2), (17.8, 7.2), (6.2, 16.8), (17.8, 16.8)] {
                dot(painter, rect, x, y, 1.5, color);
            }
        }
        Icon::DuplicateLine => {
            segment(painter, rect, (4.0, 7.2), (15.6, 7.2), stroke);
            segment(painter, rect, (4.0, 11.8), (15.6, 11.8), stroke);
            segment(painter, rect, (15.5, 18.5), (21.5, 18.5), stroke);
            segment(painter, rect, (18.5, 15.5), (18.5, 21.5), stroke);
        }
        Icon::DeleteLine => {
            segment(painter, rect, (4.0, 12.0), (13.5, 12.0), stroke);
            segment(painter, rect, (16.0, 8.5), (21.5, 14.0), stroke);
            segment(painter, rect, (21.5, 8.5), (16.0, 14.0), stroke);
        }
        Icon::MoveLineUp => {
            segment(painter, rect, (5.0, 4.5), (19.0, 4.5), stroke);
            segment(painter, rect, (12.0, 20.0), (12.0, 8.5), stroke);
            polyline(
                painter,
                rect,
                &[(7.0, 13.0), (12.0, 8.5), (17.0, 13.0)],
                stroke,
            );
        }
        Icon::MoveLineDown => {
            segment(painter, rect, (5.0, 19.5), (19.0, 19.5), stroke);
            segment(painter, rect, (12.0, 4.0), (12.0, 15.5), stroke);
            polyline(
                painter,
                rect,
                &[(7.0, 11.0), (12.0, 15.5), (17.0, 11.0)],
                stroke,
            );
        }
        Icon::Comment => {
            frame(painter, rect, (3.5, 4.5), (20.5, 16.5), stroke);
            polyline(
                painter,
                rect,
                &[(8.0, 16.5), (8.0, 20.5), (12.5, 16.5)],
                stroke,
            );
            segment(painter, rect, (7.5, 9.0), (16.5, 9.0), stroke);
            segment(painter, rect, (7.5, 12.4), (13.5, 12.4), stroke);
        }
        Icon::Indent => {
            segment(painter, rect, (4.0, 5.0), (20.0, 5.0), stroke);
            segment(painter, rect, (11.0, 12.0), (20.0, 12.0), stroke);
            segment(painter, rect, (4.0, 19.0), (20.0, 19.0), stroke);
            segment(painter, rect, (4.0, 12.0), (9.0, 12.0), stroke);
            polyline(
                painter,
                rect,
                &[(6.8, 9.8), (9.0, 12.0), (6.8, 14.2)],
                stroke,
            );
        }
        Icon::Unindent => {
            segment(painter, rect, (4.0, 5.0), (20.0, 5.0), stroke);
            segment(painter, rect, (4.0, 12.0), (12.0, 12.0), stroke);
            segment(painter, rect, (4.0, 19.0), (20.0, 19.0), stroke);
            polyline(
                painter,
                rect,
                &[(6.2, 9.8), (4.0, 12.0), (6.2, 14.2)],
                stroke,
            );
        }
        Icon::UpperCase => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "A",
                FontId::proportional(rect.height() * 0.86),
                color,
            );
        }
        Icon::LowerCase => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "a",
                FontId::proportional(rect.height() * 0.92),
                color,
            );
        }
        Icon::Eraser => {
            polyline(
                painter,
                rect,
                &[
                    (9.6, 20.8),
                    (4.2, 15.4),
                    (14.2, 5.4),
                    (19.6, 10.8),
                    (9.6, 20.8),
                ],
                stroke,
            );
            segment(painter, rect, (9.2, 10.4), (14.6, 15.8), stroke);
        }
        Icon::SortAsc => {
            segment(painter, rect, (4.0, 6.0), (10.0, 6.0), stroke);
            segment(painter, rect, (4.0, 10.5), (12.5, 10.5), stroke);
            segment(painter, rect, (4.0, 15.0), (15.0, 15.0), stroke);
            segment(painter, rect, (17.5, 5.0), (17.5, 19.0), stroke);
            polyline(
                painter,
                rect,
                &[(14.0, 15.5), (17.5, 19.0), (21.0, 15.5)],
                stroke,
            );
        }
        Icon::SortDesc => {
            segment(painter, rect, (4.0, 6.0), (15.0, 6.0), stroke);
            segment(painter, rect, (4.0, 10.5), (12.5, 10.5), stroke);
            segment(painter, rect, (4.0, 15.0), (10.0, 15.0), stroke);
            segment(painter, rect, (17.5, 19.0), (17.5, 5.0), stroke);
            polyline(
                painter,
                rect,
                &[(14.0, 8.5), (17.5, 5.0), (21.0, 8.5)],
                stroke,
            );
        }
        Icon::Fold => {
            frame(painter, rect, (4.0, 5.0), (20.0, 19.0), stroke);
            segment(painter, rect, (8.5, 12.0), (15.5, 12.0), stroke);
        }
        Icon::FoldAll => {
            polyline(
                painter,
                rect,
                &[(5.5, 11.0), (12.0, 4.5), (18.5, 11.0)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(5.5, 19.0), (12.0, 12.5), (18.5, 19.0)],
                stroke,
            );
        }
        Icon::UnfoldAll => {
            polyline(
                painter,
                rect,
                &[(5.5, 5.0), (12.0, 11.5), (18.5, 5.0)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(5.5, 13.0), (12.0, 19.5), (18.5, 13.0)],
                stroke,
            );
        }
        Icon::Format => {
            polyline(
                painter,
                rect,
                &[
                    (8.5, 3.5),
                    (6.5, 3.5),
                    (6.5, 9.5),
                    (4.5, 12.0),
                    (6.5, 14.5),
                    (6.5, 20.5),
                    (8.5, 20.5),
                ],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[
                    (15.5, 3.5),
                    (17.5, 3.5),
                    (17.5, 9.5),
                    (19.5, 12.0),
                    (17.5, 14.5),
                    (17.5, 20.5),
                    (15.5, 20.5),
                ],
                stroke,
            );
            segment(painter, rect, (10.5, 8.0), (13.5, 8.0), stroke);
            segment(painter, rect, (10.5, 12.0), (13.5, 12.0), stroke);
            segment(painter, rect, (10.5, 16.0), (13.5, 16.0), stroke);
        }
        Icon::Minify => {
            segment(painter, rect, (3.5, 12.0), (9.5, 12.0), stroke);
            polyline(
                painter,
                rect,
                &[(6.5, 9.0), (9.5, 12.0), (6.5, 15.0)],
                stroke,
            );
            segment(painter, rect, (20.5, 12.0), (14.5, 12.0), stroke);
            polyline(
                painter,
                rect,
                &[(17.5, 9.0), (14.5, 12.0), (17.5, 15.0)],
                stroke,
            );
            segment(painter, rect, (12.0, 4.0), (12.0, 7.5), stroke);
            segment(painter, rect, (12.0, 16.5), (12.0, 20.0), stroke);
        }
        Icon::GotoLine => {
            segment(painter, rect, (4.0, 12.0), (14.0, 12.0), stroke);
            polyline(
                painter,
                rect,
                &[(10.5, 8.5), (14.0, 12.0), (10.5, 15.5)],
                stroke,
            );
            segment(painter, rect, (18.0, 4.5), (18.0, 19.5), stroke);
        }
        Icon::FindNext | Icon::FindPrev => {
            circle(painter, rect, 10.5, 10.5, 6.0, stroke);
            segment(painter, rect, (15.0, 15.0), (20.5, 20.5), stroke);
            let points = if matches!(icon, Icon::FindNext) {
                [(8.2, 9.6), (10.5, 12.4), (12.8, 9.6)]
            } else {
                [(8.2, 12.4), (10.5, 9.6), (12.8, 12.4)]
            };
            polyline(painter, rect, &points, stroke);
        }
        Icon::FindInFiles => {
            closed(
                painter,
                rect,
                &[
                    (3.0, 5.5),
                    (6.8, 5.5),
                    (8.4, 7.2),
                    (12.4, 7.2),
                    (12.4, 12.4),
                    (3.0, 12.4),
                ],
                stroke,
            );
            circle(painter, rect, 16.6, 15.6, 4.2, stroke);
            segment(painter, rect, (19.7, 18.7), (21.8, 20.8), stroke);
        }
        Icon::Count => {
            segment(painter, rect, (9.6, 5.0), (8.2, 19.0), stroke);
            segment(painter, rect, (15.8, 5.0), (14.4, 19.0), stroke);
            segment(painter, rect, (5.0, 9.4), (19.4, 9.4), stroke);
            segment(painter, rect, (4.6, 14.6), (19.0, 14.6), stroke);
        }
        Icon::MarkAll => {
            closed(
                painter,
                rect,
                &[(5.0, 15.0), (14.6, 5.4), (18.8, 9.6), (9.2, 19.2)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(5.0, 15.0), (3.8, 20.2), (9.2, 19.2)],
                stroke,
            );
        }
        Icon::LineNumbers => {
            segment(painter, rect, (10.0, 4.0), (10.0, 20.0), stroke);
            segment(painter, rect, (3.6, 7.0), (6.8, 7.0), stroke);
            segment(painter, rect, (3.6, 12.0), (6.8, 12.0), stroke);
            segment(painter, rect, (3.6, 17.0), (6.8, 17.0), stroke);
            segment(painter, rect, (13.0, 7.0), (20.0, 7.0), stroke);
            segment(painter, rect, (13.0, 12.0), (18.0, 12.0), stroke);
            segment(painter, rect, (13.0, 17.0), (20.0, 17.0), stroke);
        }
        Icon::Highlight => {
            polyline(
                painter,
                rect,
                &[(9.4, 7.6), (4.6, 12.0), (9.4, 16.4)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(14.6, 7.6), (19.4, 12.0), (14.6, 16.4)],
                stroke,
            );
            segment(painter, rect, (13.2, 5.6), (10.8, 18.4), stroke);
        }
        Icon::CurrentLine => {
            segment(painter, rect, (4.0, 6.2), (20.0, 6.2), stroke);
            segment(painter, rect, (4.0, 18.6), (20.0, 18.6), stroke);
            painter.rect_filled(
                tint_rect(rect, (3.6, 9.6), (20.4, 14.8)),
                1.4 * rect.width() / 24.0,
                color,
            );
        }
        Icon::IndentGuides => {
            segment(painter, rect, (6.0, 4.0), (6.0, 20.0), stroke);
            segment(painter, rect, (11.5, 4.0), (11.5, 20.0), stroke);
            segment(painter, rect, (14.5, 7.0), (20.0, 7.0), stroke);
            segment(painter, rect, (14.5, 12.0), (19.0, 12.0), stroke);
            segment(painter, rect, (14.5, 17.0), (20.0, 17.0), stroke);
        }
        Icon::Toolbar => {
            frame(painter, rect, (3.0, 5.0), (21.0, 19.0), stroke);
            segment(painter, rect, (3.8, 9.6), (20.2, 9.6), stroke);
            dot(painter, rect, 6.4, 7.3, 1.15, color);
            dot(painter, rect, 10.0, 7.3, 1.15, color);
            dot(painter, rect, 13.6, 7.3, 1.15, color);
        }
        Icon::FontSize => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Aa",
                FontId::proportional(rect.height() * 0.78),
                color,
            );
        }
        Icon::Recent => {
            polyline(painter, rect, &[(3.5, 8.0), (3.5, 5.0), (8.5, 5.0)], stroke);
            circle(painter, rect, 12.5, 12.5, 7.0, stroke);
            segment(painter, rect, (12.5, 8.0), (12.5, 12.5), stroke);
            segment(painter, rect, (12.5, 12.5), (16.0, 14.5), stroke);
        }
        Icon::Search => {
            circle(painter, rect, 10.0, 10.0, 5.7, stroke);
            segment(painter, rect, (14.3, 14.3), (20.0, 20.0), stroke);
        }
        Icon::TreeView => {
            segment(painter, rect, (20.5, 6.0), (8.0, 6.0), stroke);
            segment(painter, rect, (20.5, 12.0), (13.0, 12.0), stroke);
            segment(painter, rect, (20.5, 18.0), (8.0, 18.0), stroke);
            polyline(
                painter,
                rect,
                &[(3.5, 6.0), (3.5, 11.0), (4.8, 12.0), (8.0, 12.0)],
                stroke,
            );
            polyline(
                painter,
                rect,
                &[(3.5, 10.5), (3.5, 17.0), (4.8, 18.0), (8.0, 18.0)],
                stroke,
            );
        }
        Icon::ListView => {
            for y in [5.0, 12.0, 19.0] {
                dot(painter, rect, 4.0, y, 0.9, color);
                segment(painter, rect, (8.0, y), (20.0, y), stroke);
            }
        }
        Icon::Plugin => {
            segment(painter, rect, (9.0, 3.6), (9.0, 7.6), stroke);
            segment(painter, rect, (15.0, 3.6), (15.0, 7.6), stroke);
            polyline(
                painter,
                rect,
                &[
                    (6.4, 7.6),
                    (6.4, 12.0),
                    (9.0, 14.8),
                    (15.0, 14.8),
                    (17.6, 12.0),
                    (17.6, 7.6),
                    (6.4, 7.6),
                ],
                stroke,
            );
            segment(painter, rect, (12.0, 14.8), (12.0, 18.4), stroke);
            polyline(painter, rect, &[(12.0, 18.4), (10.6, 20.6)], stroke);
        }
        Icon::Keyboard => {
            frame(painter, rect, (3.0, 6.0), (21.0, 18.0), stroke);
            for x in [6.4, 9.8, 13.2, 16.6] {
                dot(painter, rect, x, 9.4, 1.0, color);
                dot(painter, rect, x, 12.4, 1.0, color);
            }
            segment(painter, rect, (8.2, 15.4), (15.8, 15.4), stroke);
        }
        Icon::Info => {
            circle(painter, rect, 12.0, 12.0, 8.0, stroke);
            dot(painter, rect, 12.0, 8.0, 1.15, color);
            segment(painter, rect, (12.0, 10.8), (12.0, 16.6), stroke);
        }
    }
}

/// Paints a crisp vector check mark filling `rect`.
///
/// Menu toggles and radio lists use this instead of the Unicode tick glyph,
/// which is missing from the UI fonts and would render as an empty box.
pub(crate) fn paint_check_mark(painter: &Painter, rect: Rect, color: Color32) {
    let width = (rect.height() * 0.14).clamp(1.4, 2.0);
    let points = vec![
        point(rect, 3.5, 12.8),
        point(rect, 9.0, 18.4),
        point(rect, 20.5, 5.6),
    ];
    painter.add(Shape::line(points, Stroke::new(width, color)));
}

/// Paints `icon` centered inside `rect` using a two-tone colored style for
/// toolbar buttons. `base` is used for neutral outlines and monochrome icons,
/// `bg` is the surface behind the icon (used to carve cut-outs such as the
/// bookmark notch, crescent or setting hole).
pub(crate) fn paint_icon_tinted(
    painter: &Painter,
    rect: Rect,
    icon: Icon,
    base: Color32,
    bg: Color32,
) {
    match icon {
        Icon::New => tinted_new(painter, rect),
        Icon::Open => tinted_open(painter, rect),
        Icon::Folder => tinted_folder(painter, rect),
        Icon::Save => tinted_floppy(painter, rect, 0.0, 0.0, t::BLUE, true),
        Icon::SaveAll => {
            tinted_floppy(painter, rect, -2.2, -1.6, t::BLUE_LIGHT, false);
            tinted_floppy(painter, rect, 1.6, 1.4, t::BLUE, true);
        }
        Icon::Cut => tinted_cut(painter, rect),
        Icon::Copy => tinted_copy(painter, rect),
        Icon::Paste => tinted_paste(painter, rect),
        Icon::Undo => tinted_arrow(painter, rect, t::BLUE, false),
        Icon::Redo => tinted_arrow(painter, rect, t::GREEN, true),
        Icon::Find => tinted_magnifier(painter, rect, t::BLUE, None),
        Icon::ZoomIn => tinted_magnifier(painter, rect, t::STEEL, Some(true)),
        Icon::ZoomOut => tinted_magnifier(painter, rect, t::STEEL, Some(false)),
        Icon::Replace => tinted_replace(painter, rect),
        Icon::Wrap => tinted_wrap(painter, rect, base),
        Icon::Sidebar => tinted_sidebar(painter, rect, base),
        Icon::Theme => tinted_sun(painter, rect),
        Icon::Settings => tinted_gear(painter, rect, bg),
        Icon::Command => tinted_command(painter, rect),
        Icon::Bookmark => tinted_bookmark(painter, rect, bg),
        Icon::Fullscreen => tinted_fullscreen(painter, rect),
        Icon::Play => tinted_play(painter, rect),
        Icon::Refresh => tinted_refresh(painter, rect),
        Icon::File => tinted_file(painter, rect),
        Icon::ColumnMode => tinted_column(painter, rect, base),
        Icon::Close
        | Icon::Whitespace
        | Icon::ChevronRight
        | Icon::ChevronDown
        | Icon::ChevronLeft
        | Icon::Plus
        | Icon::ArrowUp
        | Icon::ArrowDown
        | Icon::Exit
        | Icon::Delete
        | Icon::SelectAll
        | Icon::DuplicateLine
        | Icon::DeleteLine
        | Icon::MoveLineUp
        | Icon::MoveLineDown
        | Icon::Comment
        | Icon::Indent
        | Icon::Unindent
        | Icon::UpperCase
        | Icon::LowerCase
        | Icon::Eraser
        | Icon::SortAsc
        | Icon::SortDesc
        | Icon::Fold
        | Icon::FoldAll
        | Icon::UnfoldAll
        | Icon::Format
        | Icon::Minify
        | Icon::GotoLine
        | Icon::FindNext
        | Icon::FindPrev
        | Icon::FindInFiles
        | Icon::Count
        | Icon::MarkAll
        | Icon::LineNumbers
        | Icon::Highlight
        | Icon::CurrentLine
        | Icon::IndentGuides
        | Icon::Toolbar
        | Icon::FontSize
        | Icon::Recent
        | Icon::CollapseSidebar
        | Icon::Search
        | Icon::TreeView
        | Icon::ListView
        | Icon::Plugin
        | Icon::Keyboard
        | Icon::Remote
        | Icon::Info => paint_icon(painter, rect, icon, base),
    }
}

/// Fixed colors used by the colored toolbar icons; chosen to stay readable on
/// both the dark and the light theme.
mod t {
    use eframe::egui::Color32;

    pub(super) const PAPER: Color32 = Color32::from_rgb(240, 243, 247);
    pub(super) const PAPER_EDGE: Color32 = Color32::from_rgb(132, 140, 152);
    pub(super) const BLUE: Color32 = Color32::from_rgb(64, 132, 235);
    pub(super) const BLUE_LIGHT: Color32 = Color32::from_rgb(128, 176, 244);
    pub(super) const GREEN: Color32 = Color32::from_rgb(76, 175, 80);
    pub(super) const AMBER: Color32 = Color32::from_rgb(240, 172, 60);
    pub(super) const AMBER_DARK: Color32 = Color32::from_rgb(205, 138, 40);
    pub(super) const RED: Color32 = Color32::from_rgb(229, 83, 75);
    pub(super) const STEEL: Color32 = Color32::from_rgb(134, 144, 158);
    pub(super) const WHITE: Color32 = Color32::from_rgb(250, 250, 252);
}

fn tinted_play(painter: &Painter, rect: Rect) {
    let points = vec![
        point(rect, 7.2, 4.6),
        point(rect, 19.4, 12.0),
        point(rect, 7.2, 19.4),
    ];
    painter.add(Shape::convex_polygon(points, t::GREEN, Stroke::NONE));
}

fn tint_rect(rect: Rect, min: (f32, f32), max: (f32, f32)) -> Rect {
    Rect::from_min_max(point(rect, min.0, min.1), point(rect, max.0, max.1))
}

fn fill_box(
    painter: &Painter,
    rect: Rect,
    min: (f32, f32),
    max: (f32, f32),
    radius: f32,
    color: Color32,
) {
    painter.rect_filled(
        tint_rect(rect, min, max),
        radius * rect.width() / 24.0,
        color,
    );
}

fn stroke_box(
    painter: &Painter,
    rect: Rect,
    min: (f32, f32),
    max: (f32, f32),
    radius: f32,
    color: Color32,
    width: f32,
) {
    painter.rect_stroke(
        tint_rect(rect, min, max),
        radius * rect.width() / 24.0,
        Stroke::new(width * rect.width() / 24.0, color),
    );
}

fn fill_poly(painter: &Painter, rect: Rect, points: &[(f32, f32)], color: Color32) {
    let pts: Vec<Pos2> = points.iter().map(|&(x, y)| point(rect, x, y)).collect();
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn tint_line(
    painter: &Painter,
    rect: Rect,
    from: (f32, f32),
    to: (f32, f32),
    color: Color32,
    width: f32,
) {
    painter.line_segment(
        [point(rect, from.0, from.1), point(rect, to.0, to.1)],
        Stroke::new(width * rect.width() / 24.0, color),
    );
}

fn tint_path(painter: &Painter, rect: Rect, points: &[(f32, f32)], color: Color32, width: f32) {
    let pts: Vec<Pos2> = points.iter().map(|&(x, y)| point(rect, x, y)).collect();
    painter.add(Shape::line(
        pts,
        Stroke::new(width * rect.width() / 24.0, color),
    ));
}

fn tint_disc(painter: &Painter, rect: Rect, x: f32, y: f32, radius: f32, color: Color32) {
    painter.circle_filled(point(rect, x, y), rect.width() * (radius / 24.0), color);
}

fn tint_ring(
    painter: &Painter,
    rect: Rect,
    x: f32,
    y: f32,
    radius: f32,
    color: Color32,
    width: f32,
) {
    painter.circle_stroke(
        point(rect, x, y),
        rect.width() * (radius / 24.0),
        Stroke::new(width * rect.width() / 24.0, color),
    );
}

fn tint_page(painter: &Painter, rect: Rect, min: (f32, f32), max: (f32, f32)) {
    fill_box(painter, rect, min, max, 1.6, t::PAPER);
    stroke_box(painter, rect, min, max, 1.6, t::PAPER_EDGE, 1.2);
}

fn tinted_new(painter: &Painter, rect: Rect) {
    tint_page(painter, rect, (5.5, 2.5), (16.0, 21.0));
    fill_poly(
        painter,
        rect,
        &[(12.0, 2.6), (16.0, 6.6), (12.0, 6.6)],
        t::PAPER_EDGE,
    );
    fill_poly(
        painter,
        rect,
        &[(12.6, 2.9), (15.7, 6.0), (12.6, 6.0)],
        t::PAPER,
    );
    tint_line(painter, rect, (8.2, 10.0), (13.2, 10.0), t::PAPER_EDGE, 1.1);
    tint_line(painter, rect, (8.2, 13.0), (11.2, 13.0), t::PAPER_EDGE, 1.1);
    tint_disc(painter, rect, 16.8, 16.8, 4.8, t::GREEN);
    tint_line(painter, rect, (16.8, 14.4), (16.8, 19.2), t::WHITE, 1.7);
    tint_line(painter, rect, (14.4, 16.8), (19.2, 16.8), t::WHITE, 1.7);
}

fn tinted_open(painter: &Painter, rect: Rect) {
    fill_box(painter, rect, (3.0, 5.4), (11.5, 9.5), 1.0, t::AMBER_DARK);
    fill_box(painter, rect, (3.0, 7.6), (20.0, 19.5), 1.4, t::AMBER_DARK);
    fill_poly(
        painter,
        rect,
        &[(5.6, 10.6), (21.4, 10.6), (19.2, 19.8), (3.2, 19.8)],
        t::AMBER,
    );
}

fn tinted_folder(painter: &Painter, rect: Rect) {
    fill_box(painter, rect, (3.0, 5.4), (11.5, 9.5), 1.0, t::AMBER_DARK);
    fill_box(painter, rect, (3.0, 7.8), (21.0, 19.6), 1.4, t::AMBER);
    tint_line(painter, rect, (5.0, 10.0), (19.0, 10.0), t::AMBER_DARK, 1.0);
}

fn tinted_floppy(painter: &Painter, rect: Rect, ox: f32, oy: f32, body: Color32, detail: bool) {
    fill_box(
        painter,
        rect,
        (3.6 + ox, 3.6 + oy),
        (20.4 + ox, 20.4 + oy),
        2.0,
        body,
    );
    // Top shutter.
    fill_box(
        painter,
        rect,
        (7.8 + ox, 3.8 + oy),
        (14.4 + ox, 9.6 + oy),
        0.6,
        t::PAPER,
    );
    if detail {
        fill_box(
            painter,
            rect,
            (10.9 + ox, 3.8 + oy),
            (12.9 + ox, 8.4 + oy),
            0.4,
            t::STEEL,
        );
    }
    // Label.
    fill_box(
        painter,
        rect,
        (7.2 + ox, 12.6 + oy),
        (17.0 + ox, 20.0 + oy),
        0.8,
        t::PAPER,
    );
    if detail {
        tint_line(
            painter,
            rect,
            (9.2 + ox, 15.2 + oy),
            (15.0 + ox, 15.2 + oy),
            t::BLUE,
            1.0,
        );
        tint_line(
            painter,
            rect,
            (9.2 + ox, 17.4 + oy),
            (13.4 + ox, 17.4 + oy),
            t::STEEL,
            1.0,
        );
    }
}

fn tinted_cut(painter: &Painter, rect: Rect) {
    tint_ring(painter, rect, 6.4, 7.0, 2.6, t::RED, 1.9);
    tint_ring(painter, rect, 6.4, 17.0, 2.6, t::RED, 1.9);
    tint_line(painter, rect, (8.8, 8.6), (19.6, 18.4), t::STEEL, 1.7);
    tint_line(painter, rect, (8.8, 15.4), (19.6, 5.6), t::STEEL, 1.7);
}

fn tinted_copy(painter: &Painter, rect: Rect) {
    fill_box(painter, rect, (4.4, 3.4), (14.2, 15.8), 1.6, t::BLUE);
    tint_page(painter, rect, (9.4, 8.4), (19.6, 20.6));
    tint_line(
        painter,
        rect,
        (12.0, 12.6),
        (17.0, 12.6),
        t::PAPER_EDGE,
        1.1,
    );
    tint_line(
        painter,
        rect,
        (12.0, 15.4),
        (17.0, 15.4),
        t::PAPER_EDGE,
        1.1,
    );
}

fn tinted_paste(painter: &Painter, rect: Rect) {
    fill_box(painter, rect, (4.0, 4.4), (20.0, 21.0), 1.8, t::AMBER);
    tint_page(painter, rect, (7.2, 6.8), (16.8, 19.4));
    fill_box(painter, rect, (8.8, 2.4), (15.2, 6.0), 1.0, t::BLUE);
    tint_line(painter, rect, (9.6, 10.6), (14.4, 10.6), t::PAPER_EDGE, 1.1);
    tint_line(painter, rect, (9.6, 13.4), (14.4, 13.4), t::PAPER_EDGE, 1.1);
    tint_line(painter, rect, (9.6, 16.2), (13.0, 16.2), t::PAPER_EDGE, 1.1);
}

fn tinted_arrow(painter: &Painter, rect: Rect, color: Color32, mirrored: bool) {
    let mx = |x: f32| if mirrored { 24.0 - x } else { x };
    let points: Vec<(f32, f32)> = vec![
        (9.0, 8.2),
        (14.0, 8.2),
        (17.2, 9.3),
        (18.4, 12.5),
        (17.2, 15.7),
        (14.0, 16.8),
        (9.4, 16.8),
    ]
    .into_iter()
    .map(|(x, y)| (mx(x), y))
    .collect();
    tint_path(painter, rect, &points, color, 2.3);
    let head = [(mx(4.2), 8.2), (mx(9.6), 4.4), (mx(9.6), 12.0)];
    fill_poly(painter, rect, &head, color);
}

fn tinted_magnifier(painter: &Painter, rect: Rect, lens: Color32, badge: Option<bool>) {
    tint_ring(painter, rect, 10.0, 10.0, 5.4, lens, 1.9);
    tint_line(painter, rect, (14.0, 14.0), (20.2, 20.2), lens, 2.4);
    match badge {
        Some(true) => {
            tint_line(painter, rect, (7.6, 10.0), (12.4, 10.0), t::BLUE, 1.9);
            tint_line(painter, rect, (10.0, 7.6), (10.0, 12.4), t::BLUE, 1.9);
        }
        Some(false) => {
            tint_line(painter, rect, (7.6, 10.0), (12.4, 10.0), t::BLUE, 1.9);
        }
        None => {}
    }
}

fn tinted_replace(painter: &Painter, rect: Rect) {
    tint_line(painter, rect, (4.2, 7.8), (18.6, 7.8), t::BLUE, 2.0);
    fill_poly(
        painter,
        rect,
        &[(21.2, 7.8), (17.2, 4.6), (17.2, 11.0)],
        t::BLUE,
    );
    tint_line(painter, rect, (19.8, 16.2), (5.4, 16.2), t::GREEN, 2.0);
    fill_poly(
        painter,
        rect,
        &[(2.8, 16.2), (6.8, 13.0), (6.8, 19.4)],
        t::GREEN,
    );
}

fn tinted_wrap(painter: &Painter, rect: Rect, base: Color32) {
    tint_line(painter, rect, (4.0, 5.0), (20.0, 5.0), base, 1.5);
    tint_path(
        painter,
        rect,
        &[
            (4.0, 10.2),
            (18.0, 10.2),
            (20.8, 11.7),
            (20.8, 13.9),
            (18.0, 15.4),
            (9.4, 15.4),
        ],
        t::BLUE,
        1.9,
    );
    fill_poly(
        painter,
        rect,
        &[(5.2, 15.4), (9.6, 12.4), (9.6, 18.4)],
        t::BLUE,
    );
    tint_line(painter, rect, (4.0, 20.2), (12.0, 20.2), base, 1.5);
}

fn tinted_sidebar(painter: &Painter, rect: Rect, base: Color32) {
    fill_box(painter, rect, (3.4, 4.4), (9.4, 19.6), 1.2, t::BLUE);
    stroke_box(painter, rect, (3.2, 4.2), (20.8, 19.8), 1.8, base, 1.4);
    tint_line(painter, rect, (4.6, 8.2), (8.0, 8.2), t::WHITE, 1.1);
    tint_line(painter, rect, (4.6, 11.2), (8.0, 11.2), t::WHITE, 1.1);
    tint_line(painter, rect, (4.6, 14.2), (7.2, 14.2), t::WHITE, 1.1);
}

fn tinted_sun(painter: &Painter, rect: Rect) {
    tint_disc(painter, rect, 12.0, 12.0, 4.3, t::AMBER);
    for step in 0..8 {
        let angle = std::f32::consts::TAU * step as f32 / 8.0;
        let (sin, cos) = angle.sin_cos();
        tint_line(
            painter,
            rect,
            (12.0 + cos * 6.6, 12.0 + sin * 6.6),
            (12.0 + cos * 9.2, 12.0 + sin * 9.2),
            t::AMBER,
            1.8,
        );
    }
}

fn tinted_gear(painter: &Painter, rect: Rect, bg: Color32) {
    // Eight stubby rounded teeth around a hub ring, so the cog still reads as
    // a gear at 16 px instead of collapsing into an X.
    for step in 0..8 {
        let angle = std::f32::consts::TAU * step as f32 / 8.0;
        let (sin, cos) = angle.sin_cos();
        let inner = 5.6_f32;
        let outer = 9.2_f32;
        tint_line(
            painter,
            rect,
            (12.0 + cos * inner, 12.0 + sin * inner),
            (12.0 + cos * outer, 12.0 + sin * outer),
            t::STEEL,
            2.9,
        );
    }
    tint_ring(painter, rect, 12.0, 12.0, 5.7, t::STEEL, 2.8);
    tint_disc(painter, rect, 12.0, 12.0, 2.5, bg);
}

fn tinted_command(painter: &Painter, rect: Rect) {
    tint_path(
        painter,
        rect,
        &[(6.0, 6.2), (12.8, 12.0), (6.0, 17.8)],
        t::GREEN,
        2.2,
    );
    tint_line(painter, rect, (13.6, 18.0), (20.0, 18.0), t::GREEN, 2.2);
}

fn tinted_bookmark(painter: &Painter, rect: Rect, bg: Color32) {
    fill_box(painter, rect, (6.6, 3.4), (17.4, 20.6), 1.2, t::BLUE);
    fill_poly(
        painter,
        rect,
        &[(6.6, 20.6), (17.4, 20.6), (12.0, 15.0)],
        bg,
    );
}

fn tinted_fullscreen(painter: &Painter, rect: Rect) {
    let color = t::BLUE;
    let width = 2.1;
    tint_path(
        painter,
        rect,
        &[(4.2, 9.0), (4.2, 4.2), (9.0, 4.2)],
        color,
        width,
    );
    tint_path(
        painter,
        rect,
        &[(15.0, 4.2), (19.8, 4.2), (19.8, 9.0)],
        color,
        width,
    );
    tint_path(
        painter,
        rect,
        &[(19.8, 15.0), (19.8, 19.8), (15.0, 19.8)],
        color,
        width,
    );
    tint_path(
        painter,
        rect,
        &[(9.0, 19.8), (4.2, 19.8), (4.2, 15.0)],
        color,
        width,
    );
}

fn tinted_refresh(painter: &Painter, rect: Rect) {
    let mut points = Vec::with_capacity(12);
    for step in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * step as f32 / 11.0;
        let (sin, cos) = angle.sin_cos();
        points.push((12.0 + cos * 6.4, 12.0 + sin * 6.4));
    }
    tint_path(painter, rect, &points, t::GREEN, 2.0);
    fill_poly(
        painter,
        rect,
        &[(13.0, 2.6), (19.4, 5.8), (12.8, 9.4)],
        t::GREEN,
    );
}

fn tinted_file(painter: &Painter, rect: Rect) {
    tint_page(painter, rect, (5.6, 2.6), (16.6, 21.2));
    fill_poly(
        painter,
        rect,
        &[(12.6, 2.8), (16.5, 6.7), (12.6, 6.7)],
        t::PAPER_EDGE,
    );
    tint_line(painter, rect, (8.4, 10.4), (13.8, 10.4), t::PAPER_EDGE, 1.2);
    tint_line(painter, rect, (8.4, 13.6), (13.8, 13.6), t::PAPER_EDGE, 1.2);
    tint_line(painter, rect, (8.4, 16.8), (12.2, 16.8), t::PAPER_EDGE, 1.2);
}

fn tinted_column(painter: &Painter, rect: Rect, base: Color32) {
    fill_box(painter, rect, (9.2, 5.2), (14.8, 18.8), 0.0, t::BLUE);
    stroke_box(painter, rect, (4.0, 5.0), (20.0, 19.0), 1.6, base, 1.5);
    tint_line(painter, rect, (9.2, 5.0), (9.2, 19.0), base, 1.3);
    tint_line(painter, rect, (14.8, 5.0), (14.8, 19.0), base, 1.3);
    tint_line(painter, rect, (6.2, 12.0), (7.6, 12.0), base, 1.2);
    tint_line(painter, rect, (10.6, 12.0), (13.4, 12.0), t::WHITE, 1.2);
    tint_line(painter, rect, (16.4, 12.0), (17.8, 12.0), base, 1.2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_paint_into_a_generic_context() {
        // A headless egui context lets us verify every icon path without
        // requiring a window or GPU.
        let ctx = eframe::egui::Context::default();
        let output = ctx.run(Default::default(), |ctx| {
            eframe::egui::CentralPanel::default().show(ctx, |ui| {
                let (response, painter) = ui
                    .allocate_painter(eframe::egui::vec2(24.0, 24.0), eframe::egui::Sense::hover());
                for icon in [
                    Icon::New,
                    Icon::Open,
                    Icon::Folder,
                    Icon::Save,
                    Icon::SaveAll,
                    Icon::Close,
                    Icon::Cut,
                    Icon::Copy,
                    Icon::Paste,
                    Icon::Undo,
                    Icon::Redo,
                    Icon::Find,
                    Icon::Replace,
                    Icon::ZoomIn,
                    Icon::ZoomOut,
                    Icon::Wrap,
                    Icon::Whitespace,
                    Icon::Sidebar,
                    Icon::CollapseSidebar,
                    Icon::Theme,
                    Icon::Settings,
                    Icon::Command,
                    Icon::Bookmark,
                    Icon::Fullscreen,
                    Icon::Refresh,
                    Icon::File,
                    Icon::ChevronRight,
                    Icon::ChevronDown,
                    Icon::Plus,
                    Icon::ColumnMode,
                    Icon::ChevronLeft,
                    Icon::ArrowUp,
                    Icon::ArrowDown,
                    Icon::Exit,
                    Icon::Delete,
                    Icon::SelectAll,
                    Icon::DuplicateLine,
                    Icon::DeleteLine,
                    Icon::MoveLineUp,
                    Icon::MoveLineDown,
                    Icon::Comment,
                    Icon::Indent,
                    Icon::Unindent,
                    Icon::UpperCase,
                    Icon::LowerCase,
                    Icon::Eraser,
                    Icon::SortAsc,
                    Icon::SortDesc,
                    Icon::Fold,
                    Icon::FoldAll,
                    Icon::UnfoldAll,
                    Icon::Format,
                    Icon::Minify,
                    Icon::GotoLine,
                    Icon::FindNext,
                    Icon::FindPrev,
                    Icon::FindInFiles,
                    Icon::Count,
                    Icon::MarkAll,
                    Icon::LineNumbers,
                    Icon::Highlight,
                    Icon::CurrentLine,
                    Icon::IndentGuides,
                    Icon::Toolbar,
                    Icon::FontSize,
                    Icon::Recent,
                    Icon::Search,
                    Icon::TreeView,
                    Icon::ListView,
                    Icon::Plugin,
                    Icon::Keyboard,
                    Icon::Info,
                ] {
                    paint_icon(&painter, response.rect, icon, Color32::WHITE);
                    paint_icon_tinted(
                        &painter,
                        response.rect,
                        icon,
                        Color32::from_gray(160),
                        Color32::from_gray(24),
                    );
                }
            });
        });
        assert!(!output.shapes.is_empty());
    }
}
