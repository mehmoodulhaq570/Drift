//! Toolbar and caption glyphs as Direct2D paths (tokens.md §6), transcribed from the approved
//! mockups' SVGs. Each icon is authored on its own grid and scales to the rectangle it is drawn in.

use crate::{
    models::{Color, RectF},
    platform::canvas::{Frame, PathOp},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Back,
    Forward,
    Reload,
    Stop,
    Menu,
    Lock,
    Warning,
    Search,
    /// Tab close.
    Close,
    /// New tab.
    Plus,
    Minimize,
    Maximize,
    Restore,
    CaptionClose,
    /// Sleeping tab (filled).
    Moon,
    Speaker,
    SpeakerMuted,
    /// Bookmark this page (outline) / bookmarked (filled).
    Star,
    StarFilled,
    /// A bookmark folder.
    Folder,
    /// » : more bookmarks than fit on the bar.
    Overflow,
    /// The downloads button: an arrow down onto a tray.
    Download,
    Pause,
    /// Resume a download.
    Play,
    /// A downloaded file.
    File,
}

impl Icon {
    /// Size of the grid the icon is authored on, and its stroke width on that grid.
    fn grid(self) -> (f32, f32) {
        match self {
            Self::Minimize | Self::Maximize | Self::Restore | Self::CaptionClose => (10.0, 1.0),
            Self::Close => (16.0, 1.8),
            // The mockup's star uses a lighter stroke: at 1.6 its points look blunt.
            Self::Star | Self::StarFilled => (16.0, 1.3),
            _ => (16.0, 1.6),
        }
    }

    /// The icon's strokes, in grid units.
    fn strokes(self) -> Vec<PathOp> {
        use PathOp::{Close, Line, Move};
        match self {
            Self::Back => vec![
                Move(13.0, 8.0),
                Line(3.0, 8.0),
                Move(7.0, 4.0),
                Line(3.0, 8.0),
                Line(7.0, 12.0),
            ],
            Self::Forward => vec![
                Move(3.0, 8.0),
                Line(13.0, 8.0),
                Move(9.0, 4.0),
                Line(13.0, 8.0),
                Line(9.0, 12.0),
            ],
            Self::Reload => vec![
                Move(13.0, 8.0),
                PathOp::Arc {
                    x: 11.5,
                    y: 4.4,
                    radius: 5.0,
                    clockwise: true,
                    large: true,
                },
                Move(13.0, 2.5),
                Line(13.0, 5.5),
                Line(10.0, 5.5),
            ],
            Self::Stop => vec![
                Move(4.0, 4.0),
                Line(12.0, 12.0),
                Move(12.0, 4.0),
                Line(4.0, 12.0),
            ],
            Self::Lock => {
                let mut ops = rounded_rect(3.5, 7.0, 9.0, 6.5, 1.5);
                ops.extend([
                    Move(5.5, 7.0),
                    Line(5.5, 5.5),
                    PathOp::Arc {
                        x: 10.5,
                        y: 5.5,
                        radius: 2.5,
                        clockwise: true,
                        large: false,
                    },
                    Line(10.5, 7.0),
                ]);
                ops
            }
            Self::Warning => vec![
                Move(8.0, 2.5),
                Line(14.5, 13.5),
                Line(1.5, 13.5),
                Close,
                Move(8.0, 6.5),
                Line(8.0, 9.5),
                // A zero-length stroke with round caps draws the dot.
                Move(8.0, 11.6),
                Line(8.0, 11.61),
            ],
            Self::Search => vec![
                Move(11.5, 7.0),
                PathOp::Arc {
                    x: 2.5,
                    y: 7.0,
                    radius: 4.5,
                    clockwise: true,
                    large: false,
                },
                PathOp::Arc {
                    x: 11.5,
                    y: 7.0,
                    radius: 4.5,
                    clockwise: true,
                    large: false,
                },
                Move(10.5, 10.5),
                Line(14.0, 14.0),
            ],
            Self::Close => vec![
                Move(3.0, 3.0),
                Line(13.0, 13.0),
                Move(13.0, 3.0),
                Line(3.0, 13.0),
            ],
            Self::Plus => vec![
                Move(8.0, 2.5),
                Line(8.0, 13.5),
                Move(2.5, 8.0),
                Line(13.5, 8.0),
            ],
            Self::Minimize => vec![Move(0.0, 5.0), Line(10.0, 5.0)],
            Self::Maximize => rounded_rect(0.5, 0.5, 9.0, 9.0, 1.5),
            Self::Restore => {
                let mut ops = rounded_rect(0.5, 2.5, 7.0, 7.0, 1.2);
                ops.extend([
                    Move(2.5, 2.5),
                    Line(2.5, 0.5),
                    Line(9.5, 0.5),
                    Line(9.5, 7.5),
                    Line(7.5, 7.5),
                ]);
                ops
            }
            Self::CaptionClose => vec![
                Move(0.0, 0.0),
                Line(10.0, 10.0),
                Move(10.0, 0.0),
                Line(0.0, 10.0),
            ],
            // From the mockup: M8 2.2l1.8 3.7 4 .6-2.9 2.8.7 4L8 11.4l-3.6 1.9.7-4L2.2 6.5l4-.6z
            Self::Star | Self::StarFilled => vec![
                Move(8.0, 2.2),
                Line(9.8, 5.9),
                Line(13.8, 6.5),
                Line(10.9, 9.3),
                Line(11.6, 13.3),
                Line(8.0, 11.4),
                Line(4.4, 13.3),
                Line(5.1, 9.3),
                Line(2.2, 6.5),
                Line(6.2, 5.9),
                Close,
            ],
            Self::Folder => vec![
                Move(2.0, 4.0),
                Line(6.2, 4.0),
                Line(7.7, 5.5),
                Line(14.0, 5.5),
                Line(14.0, 12.5),
                Line(2.0, 12.5),
                Close,
            ],
            Self::Download => vec![
                Move(8.0, 2.5),
                Line(8.0, 10.0),
                Move(4.5, 6.5),
                Line(8.0, 10.0),
                Line(11.5, 6.5),
                Move(3.0, 13.0),
                Line(13.0, 13.0),
            ],
            Self::Pause => vec![
                Move(5.5, 3.5),
                Line(5.5, 12.5),
                Move(10.5, 3.5),
                Line(10.5, 12.5),
            ],
            Self::Play => vec![Move(5.0, 3.0), Line(12.5, 8.0), Line(5.0, 13.0), Close],
            Self::File => vec![
                Move(4.0, 1.75),
                Line(9.5, 1.75),
                Line(12.5, 4.75),
                Line(12.5, 14.25),
                Line(4.0, 14.25),
                Close,
                Move(9.5, 1.75),
                Line(9.5, 4.75),
                Line(12.5, 4.75),
            ],
            Self::Overflow => vec![
                Move(4.0, 4.5),
                Line(7.5, 8.0),
                Line(4.0, 11.5),
                Move(8.5, 4.5),
                Line(12.0, 8.0),
                Line(8.5, 11.5),
            ],
            // From the mockup: M12.5 10.5 A5.5 5.5 0 0 1 5.5 3.5 a5.5 5.5 0 1 0 7 7 z
            Self::Moon => vec![
                Move(12.5, 10.5),
                PathOp::Arc {
                    x: 5.5,
                    y: 3.5,
                    radius: 5.5,
                    clockwise: true,
                    large: false,
                },
                PathOp::Arc {
                    x: 12.5,
                    y: 10.5,
                    radius: 5.5,
                    clockwise: false,
                    large: true,
                },
                Close,
            ],
            Self::Speaker | Self::SpeakerMuted => {
                let mut ops = vec![
                    Move(2.5, 6.0),
                    Line(5.0, 6.0),
                    Line(8.5, 3.0),
                    Line(8.5, 13.0),
                    Line(5.0, 10.0),
                    Line(2.5, 10.0),
                    Close,
                ];
                if self == Self::Speaker {
                    ops.extend([
                        Move(11.0, 5.5),
                        PathOp::Arc {
                            x: 11.0,
                            y: 10.5,
                            radius: 3.5,
                            clockwise: true,
                            large: false,
                        },
                        Move(12.8, 3.5),
                        PathOp::Arc {
                            x: 12.8,
                            y: 12.5,
                            radius: 6.0,
                            clockwise: true,
                            large: false,
                        },
                    ]);
                } else {
                    ops.extend([
                        Move(11.0, 6.0),
                        Line(14.0, 9.0),
                        Move(14.0, 6.0),
                        Line(11.0, 9.0),
                    ]);
                }
                ops
            }
            // Drawn as filled dots.
            Self::Menu => Vec::new(),
        }
    }
}

/// A rounded rectangle outline in grid units.
fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<PathOp> {
    let arc = |x, y| PathOp::Arc {
        x,
        y,
        radius: r,
        clockwise: true,
        large: false,
    };
    vec![
        PathOp::Move(x + r, y),
        PathOp::Line(x + w - r, y),
        arc(x + w, y + r),
        PathOp::Line(x + w, y + h - r),
        arc(x + w - r, y + h),
        PathOp::Line(x + r, y + h),
        arc(x, y + h - r),
        PathOp::Line(x, y + r),
        arc(x + r, y),
        PathOp::Close,
    ]
}

/// Maps grid-space ops into `r`.
fn place(ops: &[PathOp], r: RectF, scale: f32) -> Vec<PathOp> {
    let (x0, y0) = (r.x, r.y);
    ops.iter()
        .map(|op| match *op {
            PathOp::Move(x, y) => PathOp::Move(x0 + x * scale, y0 + y * scale),
            PathOp::Line(x, y) => PathOp::Line(x0 + x * scale, y0 + y * scale),
            PathOp::Arc {
                x,
                y,
                radius,
                clockwise,
                large,
            } => PathOp::Arc {
                x: x0 + x * scale,
                y: y0 + y * scale,
                radius: radius * scale,
                clockwise,
                large,
            },
            PathOp::Close => PathOp::Close,
        })
        .collect()
}

/// Draws `icon` filling the square `r`.
pub fn draw(f: &Frame, icon: Icon, r: RectF, color: Color) {
    let (grid, stroke) = icon.grid();
    let scale = r.width / grid;
    if icon == Icon::Menu {
        for x in [3.5, 8.0, 12.5] {
            f.fill_circle((r.x + x * scale, r.y + 8.0 * scale), 1.3 * scale, color);
        }
        return;
    }
    if icon == Icon::Moon {
        f.fill_path(&place(&icon.strokes(), r, scale), color);
        return;
    }
    if icon == Icon::StarFilled {
        // Filled and stroked, so it is exactly as big as the outline star.
        f.fill_path(&place(&icon.strokes(), r, scale), color);
    }
    f.stroke_path(&place(&icon.strokes(), r, scale), stroke * scale, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_stay_inside_their_grid() {
        for icon in [
            Icon::Back,
            Icon::Forward,
            Icon::Reload,
            Icon::Stop,
            Icon::Lock,
            Icon::Warning,
            Icon::Search,
            Icon::Close,
            Icon::Plus,
            Icon::Minimize,
            Icon::Maximize,
            Icon::Restore,
            Icon::CaptionClose,
            Icon::Moon,
            Icon::Speaker,
            Icon::SpeakerMuted,
            Icon::Star,
            Icon::StarFilled,
            Icon::Folder,
            Icon::Overflow,
        ] {
            let (grid, _) = icon.grid();
            let ops = icon.strokes();
            assert!(!ops.is_empty(), "{icon:?}");
            for op in ops {
                if let PathOp::Move(x, y) | PathOp::Line(x, y) | PathOp::Arc { x, y, .. } = op {
                    assert!(
                        (0.0..=grid).contains(&x) && (0.0..=grid).contains(&y),
                        "{icon:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn placing_scales_and_offsets() {
        let placed = place(
            &[PathOp::Line(8.0, 4.0)],
            RectF::new(10.0, 20.0, 32.0, 32.0),
            2.0,
        );
        assert!(matches!(placed[0], PathOp::Line(x, y) if x == 26.0 && y == 28.0));
    }
}
