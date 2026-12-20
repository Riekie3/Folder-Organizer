//! WPF path mini-language parser, Direct2D geometry builder, and vector path
//! tables ported from `Themes/FolderGlyphs.xaml`, `Themes/Icons.xaml`, and
//! `UI/FolderPopup.xaml`.

use std::fmt;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_ALTERNATE, D2D1_FILL_MODE_WINDING,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1Factory,
    ID2D1PathGeometry,
};
use windows::core::Result as WinResult;

/// Fill rule for a parsed path (`F0` = `EvenOdd`, `F1` = `NonZero`).
///
/// WPF's `Geometry.Parse` defaults to `EvenOdd` (`F0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    #[default]
    EvenOdd,
    NonZero,
}

/// One absolute drawing segment produced by [`PathData::parse`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo {
        c1: (f32, f32),
        c2: (f32, f32),
        to: (f32, f32),
    },
    QuadTo {
        c: (f32, f32),
        to: (f32, f32),
    },
    ArcTo {
        rx: f32,
        ry: f32,
        rotation_deg: f32,
        large_arc: bool,
        sweep_clockwise: bool,
        to: (f32, f32),
    },
    Close,
}

/// Error returned when a WPF path mini-language string is malformed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathParseError {
    pub offset: usize,
    pub message: String,
}

impl fmt::Display for PathParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "path parse error at byte {}: {}",
            self.offset, self.message
        )
    }
}

impl std::error::Error for PathParseError {}

/// Parsed WPF path geometry (fill rule plus absolute commands).
#[derive(Clone, Debug, PartialEq)]
pub struct PathData {
    fill_rule: FillRule,
    commands: Vec<PathCommand>,
}

impl PathData {
    /// Parses a WPF path mini-language string (`F0`/`F1`, `M`/`m`, `L`/`l`,
    /// `H`/`h`, `V`/`v`, `C`/`c`, `S`/`s`, `Q`/`q`, `A`/`a`, `Z`/`z`).
    pub fn parse(input: &str) -> Result<Self, PathParseError> {
        let mut cursor = Cursor::new(input);
        let mut fill_rule = FillRule::EvenOdd;
        let mut commands = Vec::new();

        cursor.skip_ws_and_commas();
        if matches!(cursor.peek(), Some(b'F' | b'f')) {
            cursor.bump();
            cursor.skip_ws();
            match cursor.peek() {
                Some(b'0') => {
                    cursor.bump();
                    fill_rule = FillRule::EvenOdd;
                }
                Some(b'1') => {
                    cursor.bump();
                    fill_rule = FillRule::NonZero;
                }
                _ => return Err(cursor.err("expected '0' or '1' after fill rule 'F'")),
            }
        }

        let mut current = (0.0f32, 0.0f32);
        let mut figure_start = (0.0f32, 0.0f32);
        let mut last_cubic_ctrl: Option<(f32, f32)> = None;
        let mut last_quad_ctrl: Option<(f32, f32)> = None;
        let mut active_cmd: Option<u8> = None;

        loop {
            cursor.skip_ws_and_commas();
            let Some(next) = cursor.peek() else {
                break;
            };
            let cmd = if next.is_ascii_alphabetic() {
                cursor.bump();
                next
            } else if let Some(prev) = active_cmd {
                prev
            } else {
                return Err(cursor.err("expected path command"));
            };

            match cmd {
                b'M' | b'm' => {
                    let (x, y) = cursor.read_pair()?;
                    let to = if cmd == b'm' {
                        (current.0 + x, current.1 + y)
                    } else {
                        (x, y)
                    };
                    commands.push(PathCommand::MoveTo(to.0, to.1));
                    current = to;
                    figure_start = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    // Subsequent coordinate pairs after M/m are implicit L/l.
                    active_cmd = Some(if cmd == b'm' { b'l' } else { b'L' });
                }
                b'L' | b'l' => {
                    let (x, y) = cursor.read_pair()?;
                    let to = if cmd == b'l' {
                        (current.0 + x, current.1 + y)
                    } else {
                        (x, y)
                    };
                    commands.push(PathCommand::LineTo(to.0, to.1));
                    current = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = Some(cmd);
                }
                b'H' | b'h' => {
                    let x = cursor.read_number()?;
                    let to = if cmd == b'h' {
                        (current.0 + x, current.1)
                    } else {
                        (x, current.1)
                    };
                    commands.push(PathCommand::LineTo(to.0, to.1));
                    current = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = Some(cmd);
                }
                b'V' | b'v' => {
                    let y = cursor.read_number()?;
                    let to = if cmd == b'v' {
                        (current.0, current.1 + y)
                    } else {
                        (current.0, y)
                    };
                    commands.push(PathCommand::LineTo(to.0, to.1));
                    current = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = Some(cmd);
                }
                b'C' | b'c' => {
                    let p1 = cursor.read_pair()?;
                    let p2 = cursor.read_pair()?;
                    let p3 = cursor.read_pair()?;
                    let (c1, c2, to) = if cmd == b'c' {
                        (
                            (current.0 + p1.0, current.1 + p1.1),
                            (current.0 + p2.0, current.1 + p2.1),
                            (current.0 + p3.0, current.1 + p3.1),
                        )
                    } else {
                        (p1, p2, p3)
                    };
                    commands.push(PathCommand::CubicTo { c1, c2, to });
                    current = to;
                    last_cubic_ctrl = Some(c2);
                    last_quad_ctrl = None;
                    active_cmd = Some(cmd);
                }
                b'S' | b's' => {
                    let p2 = cursor.read_pair()?;
                    let p3 = cursor.read_pair()?;
                    let c1 = match last_cubic_ctrl {
                        Some(prev) => (2.0 * current.0 - prev.0, 2.0 * current.1 - prev.1),
                        None => current,
                    };
                    let (c2, to) = if cmd == b's' {
                        (
                            (current.0 + p2.0, current.1 + p2.1),
                            (current.0 + p3.0, current.1 + p3.1),
                        )
                    } else {
                        (p2, p3)
                    };
                    commands.push(PathCommand::CubicTo { c1, c2, to });
                    current = to;
                    last_cubic_ctrl = Some(c2);
                    last_quad_ctrl = None;
                    active_cmd = Some(cmd);
                }
                b'Q' | b'q' => {
                    let p1 = cursor.read_pair()?;
                    let p2 = cursor.read_pair()?;
                    let (c, to) = if cmd == b'q' {
                        (
                            (current.0 + p1.0, current.1 + p1.1),
                            (current.0 + p2.0, current.1 + p2.1),
                        )
                    } else {
                        (p1, p2)
                    };
                    commands.push(PathCommand::QuadTo { c, to });
                    current = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = Some(c);
                    active_cmd = Some(cmd);
                }
                b'T' | b't' => {
                    let p = cursor.read_pair()?;
                    let c = match last_quad_ctrl {
                        Some(prev) => (2.0 * current.0 - prev.0, 2.0 * current.1 - prev.1),
                        None => current,
                    };
                    let to = if cmd == b't' {
                        (current.0 + p.0, current.1 + p.1)
                    } else {
                        p
                    };
                    commands.push(PathCommand::QuadTo { c, to });
                    current = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = Some(c);
                    active_cmd = Some(cmd);
                }
                b'A' | b'a' => {
                    let rx = cursor.read_number()?;
                    let ry = cursor.read_number()?;
                    let rotation_deg = cursor.read_number()?;
                    let large_arc = cursor.read_flag()?;
                    let sweep_clockwise = cursor.read_flag()?;
                    let p = cursor.read_pair()?;
                    let to = if cmd == b'a' {
                        (current.0 + p.0, current.1 + p.1)
                    } else {
                        p
                    };
                    commands.push(PathCommand::ArcTo {
                        rx,
                        ry,
                        rotation_deg,
                        large_arc,
                        sweep_clockwise,
                        to,
                    });
                    current = to;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = Some(cmd);
                }
                b'Z' | b'z' => {
                    commands.push(PathCommand::Close);
                    current = figure_start;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = None;
                }
                other => {
                    return Err(
                        cursor.err(&format!("unsupported path command '{}'", other as char))
                    );
                }
            }
        }

        Ok(Self {
            fill_rule,
            commands,
        })
    }

    pub fn fill_rule(&self) -> FillRule {
        self.fill_rule
    }

    pub fn commands(&self) -> &[PathCommand] {
        &self.commands
    }

    /// Converts this parsed path into a Direct2D `ID2D1PathGeometry`.
    pub(crate) fn to_d2d(&self, factory: &ID2D1Factory) -> WinResult<ID2D1PathGeometry> {
        // SAFETY: `factory` is a live single-threaded Direct2D factory on this UI thread.
        let geometry = unsafe { factory.CreatePathGeometry() }?;
        // SAFETY: opens the freshly created empty path geometry for populating.
        let sink = unsafe { geometry.Open() }?;

        let fill_mode = match self.fill_rule {
            FillRule::EvenOdd => D2D1_FILL_MODE_ALTERNATE,
            FillRule::NonZero => D2D1_FILL_MODE_WINDING,
        };
        // SAFETY: `sink` is open and no figures have been begun yet.
        unsafe { sink.SetFillMode(fill_mode) };

        let mut in_figure = false;
        for &command in &self.commands {
            match command {
                PathCommand::MoveTo(x, y) => {
                    if in_figure {
                        // SAFETY: closes the previous open figure before starting a new one.
                        unsafe { sink.EndFigure(D2D1_FIGURE_END_OPEN) };
                    }
                    // SAFETY: begins a new figure at `(x, y)`.
                    unsafe { sink.BeginFigure(Vector2 { x, y }, D2D1_FIGURE_BEGIN_FILLED) };
                    in_figure = true;
                }
                PathCommand::LineTo(x, y) => {
                    if in_figure {
                        // SAFETY: adds a line segment inside the open figure.
                        unsafe { sink.AddLine(Vector2 { x, y }) };
                    }
                }
                PathCommand::CubicTo { c1, c2, to } => {
                    if in_figure {
                        let segment = D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { x: c1.0, y: c1.1 },
                            point2: Vector2 { x: c2.0, y: c2.1 },
                            point3: Vector2 { x: to.0, y: to.1 },
                        };
                        // SAFETY: `segment` lives for the call inside the open figure.
                        unsafe { sink.AddBezier(&segment) };
                    }
                }
                PathCommand::QuadTo { c, to } => {
                    if in_figure {
                        let segment = D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: Vector2 { x: c.0, y: c.1 },
                            point2: Vector2 { x: to.0, y: to.1 },
                        };
                        // SAFETY: `segment` lives for the call inside the open figure.
                        unsafe { sink.AddQuadraticBezier(&segment) };
                    }
                }
                PathCommand::ArcTo {
                    rx,
                    ry,
                    rotation_deg,
                    large_arc,
                    sweep_clockwise,
                    to,
                } => {
                    if in_figure {
                        if rx == 0.0 || ry == 0.0 {
                            // SAFETY: degenerate zero-radius arc becomes a straight line.
                            unsafe { sink.AddLine(Vector2 { x: to.0, y: to.1 }) };
                        } else {
                            let segment = D2D1_ARC_SEGMENT {
                                point: Vector2 { x: to.0, y: to.1 },
                                size: D2D_SIZE_F {
                                    width: rx.abs(),
                                    height: ry.abs(),
                                },
                                rotationAngle: rotation_deg,
                                sweepDirection: if sweep_clockwise {
                                    D2D1_SWEEP_DIRECTION_CLOCKWISE
                                } else {
                                    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                                },
                                arcSize: if large_arc {
                                    D2D1_ARC_SIZE_LARGE
                                } else {
                                    D2D1_ARC_SIZE_SMALL
                                },
                            };
                            // SAFETY: `segment` lives for the call inside the open figure.
                            unsafe { sink.AddArc(&segment) };
                        }
                    }
                }
                PathCommand::Close => {
                    if in_figure {
                        // SAFETY: closes the open figure with a line back to its start.
                        unsafe { sink.EndFigure(D2D1_FIGURE_END_CLOSED) };
                        in_figure = false;
                    }
                }
            }
        }

        if in_figure {
            // SAFETY: ends the trailing unclosed figure.
            unsafe { sink.EndFigure(D2D1_FIGURE_END_OPEN) };
        }
        // SAFETY: finalises the path geometry sink before returning the geometry.
        unsafe { sink.Close() }?;
        Ok(geometry)
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn skip_ws_and_commas(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n' | b',')) {
            self.pos += 1;
        }
    }

    fn read_flag(&mut self) -> Result<bool, PathParseError> {
        self.skip_ws_and_commas();
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.pos += 1;
                Ok(true)
            }
            _ => Err(self.err("expected arc flag '0' or '1'")),
        }
    }

    fn read_pair(&mut self) -> Result<(f32, f32), PathParseError> {
        let x = self.read_number()?;
        let y = self.read_number()?;
        Ok((x, y))
    }

    fn read_number(&mut self) -> Result<f32, PathParseError> {
        self.skip_ws_and_commas();
        let start = self.pos;

        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }

        let mut has_digits = false;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            has_digits = true;
            self.pos += 1;
        }

        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                has_digits = true;
                self.pos += 1;
            }
        }

        if !has_digits {
            return Err(self.err("expected number"));
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            let exp_start = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut has_exp_digits = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                has_exp_digits = true;
                self.pos += 1;
            }
            if !has_exp_digits {
                self.pos = exp_start;
            }
        }

        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.err("invalid UTF-8 in number"))?;
        let value: f32 = slice
            .parse()
            .map_err(|_| self.err(&format!("invalid number '{slice}'")))?;
        if !value.is_finite() {
            return Err(self.err(&format!("non-finite number '{slice}'")));
        }
        Ok(value)
    }

    fn err(&self, message: &str) -> PathParseError {
        PathParseError {
            offset: self.pos,
            message: message.to_owned(),
        }
    }
}

/// Solid glyphs on a 64-unit grid, centred near `(32, 34)`, ported verbatim
/// from `src/GlassFolders.App/Themes/FolderGlyphs.xaml`.
pub mod folder_glyphs {
    pub const FOLDER: &str = "M24,28 A2,2 0 0 1 26,26 L38,26 A2,2 0 0 1 40,28 L40,42 A2,2 0 0 1 38,44 L26,44 A2,2 0 0 1 24,42 Z";
    pub const BRIEFCASE: &str = "F0 M25,24 L25,21 A3.5,3.5 0 0 1 28.5,17.5 L35.5,17.5 A3.5,3.5 0 0 1 39,21 L39,24 L44,24 A4,4 0 0 1 48,28 L48,34.5 L36,34.5 L36,32 L28,32 L28,34.5 L16,34.5 L16,28 A4,4 0 0 1 20,24 Z M28.5,24 L35.5,24 L35.5,21 L28.5,21 Z M16,37 L28,37 L28,40 L36,40 L36,37 L48,37 L48,45 A4,4 0 0 1 44,49 L20,49 A4,4 0 0 1 16,45 Z";
    pub const GAMEPAD: &str = "F0 M23,22 L41,22 C47,22 50,26 51,31 L53,41 C54,46 50,49 46.5,47.5 C44.5,46.5 43,44.5 41,42 L39.5,40 L24.5,40 L23,42 C21,44.5 19.5,46.5 17.5,47.5 C14,49 10,46 11,41 L13,31 C14,26 17,22 23,22 Z M21.5,27 L21.5,30 L18.5,30 L18.5,33.5 L21.5,33.5 L21.5,36.5 L25,36.5 L25,33.5 L28,33.5 L28,30 L25,30 L25,27 Z M38,31 A2.3,2.3 0 1 0 42.6,31 A2.3,2.3 0 1 0 38,31 Z M42.5,35.5 A2.3,2.3 0 1 0 47.1,35.5 A2.3,2.3 0 1 0 42.5,35.5 Z";
    pub const PLAY: &str = "M24,22 C24,19.5 26.5,18 28.8,19.3 L46.5,31 C48.6,32.3 48.6,35.5 46.5,36.9 L28.8,48.7 C26.5,50 24,48.5 24,46 Z";
    pub const GEAR: &str = "F0 M29.2,23.4 L29.5,19.2 L34.5,19.2 L34.8,23.4 L37.9,24.6 L41.1,21.9 L44.6,25.4 L41.9,28.6 L43.1,31.7 L47.3,32.0 L47.3,37.0 L43.1,37.3 L41.9,40.4 L44.6,43.6 L41.1,47.1 L37.9,44.4 L34.8,45.6 L34.5,49.8 L29.5,49.8 L29.2,45.6 L26.1,44.4 L22.9,47.1 L19.4,43.6 L22.1,40.4 L20.9,37.3 L16.7,37.0 L16.7,32.0 L20.9,31.7 L22.1,28.6 L19.4,25.4 L22.9,21.9 L26.1,24.6 Z M27,34.5 A5,5 0 1 0 37,34.5 A5,5 0 1 0 27,34.5 Z";
    pub const CODE: &str = "M24.5,23 L27.8,26.3 L19.6,34.5 L27.8,42.7 L24.5,46 L13,34.5 Z M39.5,23 L51,34.5 L39.5,46 L36.2,42.7 L44.4,34.5 L36.2,26.3 Z M34.2,20 L38.2,21.2 L29.8,49 L25.8,47.8 Z";
    pub const PALETTE: &str = "F0 M32,19 C23,19 16,26 16,34 C16,43 23,50 31,50 C34,50 35.5,48 35.5,46 C35.5,44 34,43 34,41 C34,39 36,37.5 38,37.5 L41.5,37.5 C45.5,37.5 48.5,34.5 48.5,30.5 C48.5,24 41,19 32,19 Z M21.5,31 A2.8,2.8 0 1 0 27.1,31 A2.8,2.8 0 1 0 21.5,31 Z M27,24.5 A2.8,2.8 0 1 0 32.6,24.5 A2.8,2.8 0 1 0 27,24.5 Z M35.5,24.5 A2.8,2.8 0 1 0 41.1,24.5 A2.8,2.8 0 1 0 35.5,24.5 Z M22.5,40 A2.8,2.8 0 1 0 28.1,40 A2.8,2.8 0 1 0 22.5,40 Z";
    pub const DOCUMENT: &str = "F0 M23,18 L36,18 L46,28 L46,47 A3,3 0 0 1 43,50 L23,50 A3,3 0 0 1 20,47 L20,21 A3,3 0 0 1 23,18 Z M26,33 L26,36 L40,36 L40,33 Z M26,40 L26,43 L36,43 L36,40 Z M35,21 L35,29 L43,29 Z";

    /// Looks up a glyph by its C# `FolderDef.Glyph` name (`"Briefcase"`, etc.).
    pub fn by_name(name: &str) -> Option<&'static str> {
        match name {
            "Folder" => Some(FOLDER),
            "Briefcase" => Some(BRIEFCASE),
            "Gamepad" => Some(GAMEPAD),
            "Play" => Some(PLAY),
            "Gear" => Some(GEAR),
            "Code" => Some(CODE),
            "Palette" => Some(PALETTE),
            "Document" => Some(DOCUMENT),
            _ => None,
        }
    }
}

/// Line icons on a 24-unit grid (stroke 1.6, round caps/joins, no fill),
/// ported verbatim from `src/GlassFolders.App/Themes/Icons.xaml`, plus the
/// 30-unit expand/collapse icons from `src/GlassFolders.App/UI/FolderPopup.xaml`.
pub mod icons {
    /// Coordinate grid width/height of the `Icons.xaml` line icons.
    pub const GRID_SIZE: f32 = 24.0;
    /// Default stroke width from `Icons.xaml` ("Drawn with a 1.6 stroke, no fill").
    pub const STROKE_WIDTH: f32 = 1.6;
    /// Coordinate grid width/height of `EXPAND` and `COLLAPSE` from `FolderPopup.xaml`.
    pub const POPUP_GRID_SIZE: f32 = 30.0;
    /// Default stroke width for `FolderPopup.xaml` header icons.
    pub const POPUP_STROKE_WIDTH: f32 = 2.0;

    pub const GENERAL: &str = "M4,8 L20,8 M4,16 L20,16 M9,5 A3,3 0 1 0 9,11 A3,3 0 1 0 9,5 M15,13 A3,3 0 1 0 15,19 A3,3 0 1 0 15,13";
    pub const APPEARANCE: &str = "M12,3 A9,9 0 1 0 12,21 A9,9 0 1 0 12,3 M12,3 L12,21 M12,7 L16,7 M12,12 L18,12 M12,17 L16,17";
    pub const LAYOUT: &str = "M3,5 L21,5 L21,16 L3,16 Z M8,20 L16,20 M12,16 L12,20";
    pub const ANIMATION: &str = "M11,3 L12.9,9.1 L19,11 L12.9,12.9 L11,19 L9.1,12.9 L3,11 L9.1,9.1 Z M19,15 L19,21 M16,18 L22,18";
    pub const RECOVERY: &str = "M20,12 A8,8 0 1 1 17.7,6.3 M20,4 L20,9 L15,9";
    pub const BACKUP: &str = "M3,5 L21,5 L21,9 L3,9 Z M5,9 L5,19 L19,19 L19,9 M10,13.5 L14,13.5";
    pub const ABOUT: &str =
        "M12,3 A9,9 0 1 0 12,21 A9,9 0 1 0 12,3 M12,11 L12,16.5 M12,7.6 L12,7.7";
    pub const GLOBE: &str = "M12,3 A9,9 0 1 0 12,21 A9,9 0 1 0 12,3 M3,12 L21,12 M12,3 C8,7 8,17 12,21 M12,3 C16,7 16,17 12,21";
    pub const CLOSE: &str = "M5,5 L19,19 M19,5 L5,19";
    pub const PLUS: &str = "M12,5 L12,19 M5,12 L19,12";
    pub const CHECK: &str = "M4,12.5 L9.5,18 L20,6.5";
    pub const WARNING: &str = "M12,3.5 L21.5,20 L2.5,20 Z M12,10 L12,14.5 M12,17.2 L12,17.3";
    pub const QUESTION: &str = "M12,3 A9,9 0 1 0 12,21 A9,9 0 1 0 12,3 M9.3,9.5 C9.3,6.7 14.7,6.7 14.7,9.7 C14.7,12 12,12 12,14.5 M12,17.2 L12,17.3";
    pub const ERROR: &str = "M12,3 A9,9 0 1 0 12,21 A9,9 0 1 0 12,3 M9,9 L15,15 M15,9 L9,15";

    // From `UI/FolderPopup.xaml` (30-unit grid, stroke 2.0).
    pub const EXPAND: &str = "M3,27 L27,3 M15,3 L27,3 L27,15 M3,15 L3,27 L15,27";
    pub const COLLAPSE: &str = "M27,3 L17,13 M17,4 L17,13 L26,13 M3,27 L13,17 M4,17 L13,17 L13,26";

    /// Looks up an icon path by its XAML resource key (`"IconGeneral"`, etc.).
    pub fn by_key(key: &str) -> Option<&'static str> {
        match key {
            "IconGeneral" => Some(GENERAL),
            "IconAppearance" => Some(APPEARANCE),
            "IconLayout" => Some(LAYOUT),
            "IconAnimation" => Some(ANIMATION),
            "IconRecovery" => Some(RECOVERY),
            "IconBackup" => Some(BACKUP),
            "IconAbout" => Some(ABOUT),
            "IconGlobe" => Some(GLOBE),
            "IconClose" => Some(CLOSE),
            "IconPlus" => Some(PLUS),
            "IconCheck" => Some(CHECK),
            "IconWarning" => Some(WARNING),
            "IconQuestion" => Some(QUESTION),
            "IconError" => Some(ERROR),
            "IconExpand" => Some(EXPAND),
            "IconCollapse" => Some(COLLAPSE),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fill_rule_and_basic_commands() {
        let parsed = PathData::parse("F1 M 1,2 L 3,4 H 10 V 20 Z").unwrap();
        assert_eq!(parsed.fill_rule(), FillRule::NonZero);
        assert_eq!(
            parsed.commands(),
            &[
                PathCommand::MoveTo(1.0, 2.0),
                PathCommand::LineTo(3.0, 4.0),
                PathCommand::LineTo(10.0, 4.0),
                PathCommand::LineTo(10.0, 20.0),
                PathCommand::Close,
            ]
        );
    }

    #[test]
    fn parses_relative_commands_implicit_repeats_and_smooth_curves() {
        let parsed =
            PathData::parse("m10,5 4,0 h2 v-3 c1,2 3,4 5,6 s2,2 4,0 q1,-2 2,0 t2,0 z").unwrap();
        assert_eq!(parsed.fill_rule(), FillRule::EvenOdd);
        assert_eq!(
            parsed.commands(),
            &[
                PathCommand::MoveTo(10.0, 5.0),
                PathCommand::LineTo(14.0, 5.0),
                PathCommand::LineTo(16.0, 5.0),
                PathCommand::LineTo(16.0, 2.0),
                PathCommand::CubicTo {
                    c1: (17.0, 4.0),
                    c2: (19.0, 6.0),
                    to: (21.0, 8.0),
                },
                // Reflected c1 = 2*(21,8) - (19,6) = (23, 10).
                PathCommand::CubicTo {
                    c1: (23.0, 10.0),
                    c2: (23.0, 10.0),
                    to: (25.0, 8.0),
                },
                PathCommand::QuadTo {
                    c: (26.0, 6.0),
                    to: (27.0, 8.0),
                },
                // Reflected c = 2*(27,8) - (26,6) = (28, 10).
                PathCommand::QuadTo {
                    c: (28.0, 10.0),
                    to: (29.0, 8.0),
                },
                PathCommand::Close,
            ]
        );
    }

    #[test]
    fn parses_compact_arc_flags_and_negative_separators() {
        let parsed = PathData::parse("M0,6A6,6 0 016-2").unwrap();
        assert_eq!(
            parsed.commands(),
            &[
                PathCommand::MoveTo(0.0, 6.0),
                PathCommand::ArcTo {
                    rx: 6.0,
                    ry: 6.0,
                    rotation_deg: 0.0,
                    large_arc: false,
                    sweep_clockwise: true,
                    to: (6.0, -2.0),
                },
            ]
        );
    }

    #[test]
    fn all_folder_glyphs_parse_cleanly() {
        for name in [
            "Folder",
            "Briefcase",
            "Gamepad",
            "Play",
            "Gear",
            "Code",
            "Palette",
            "Document",
        ] {
            let src = folder_glyphs::by_name(name).expect("known glyph");
            let parsed = PathData::parse(src).expect("glyph must parse");
            assert!(!parsed.commands().is_empty(), "empty commands for {name}");
        }
        assert_eq!(folder_glyphs::by_name("Unknown"), None);
        let briefcase = PathData::parse(folder_glyphs::BRIEFCASE).unwrap();
        assert_eq!(briefcase.fill_rule(), FillRule::EvenOdd);
    }

    #[test]
    fn rejects_invalid_syntax() {
        assert!(PathData::parse("F2 M0,0").is_err());
        assert!(PathData::parse("10,20").is_err());
        assert!(PathData::parse("M0,0 X 1,2").is_err());
        assert!(PathData::parse("M0,0 A5,5 0 2 1 10,10").is_err());
        assert!(PathData::parse("M0").is_err());
    }

    fn extract_xaml_geometries(rel_path: &str) -> std::collections::BTreeMap<String, String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..");
        let text = std::fs::read_to_string(root.join(rel_path))
            .unwrap_or_else(|e| panic!("failed to read {rel_path}: {e}"));
        let mut map = std::collections::BTreeMap::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(after_key) = trimmed.split("<Geometry x:Key=\"").nth(1)
                && let Some((key, rest)) = after_key.split_once("\">")
                && let Some((value, _)) = rest.split_once("</Geometry>")
            {
                map.insert(key.to_owned(), value.to_owned());
            }
        }
        map
    }

    #[test]
    fn icons_and_folder_glyphs_match_xaml_verbatim_and_build_d2d_geometries() {
        let icons_xaml = extract_xaml_geometries("src/GlassFolders.App/Themes/Icons.xaml");
        assert_eq!(icons_xaml.len(), 14);
        let popup_xaml = extract_xaml_geometries("src/GlassFolders.App/UI/FolderPopup.xaml");
        assert_eq!(popup_xaml.len(), 2);
        let glyphs_xaml = extract_xaml_geometries("src/GlassFolders.App/Themes/FolderGlyphs.xaml");
        assert_eq!(glyphs_xaml.len(), 8);

        let mut surface = crate::graphics::OffscreenSurface::new(32, 32).unwrap();

        for (key, xaml_data) in icons_xaml.iter().chain(popup_xaml.iter()) {
            let rust_data = icons::by_key(key)
                .unwrap_or_else(|| panic!("missing icon key '{key}' in geometry::icons"));
            assert_eq!(rust_data, xaml_data, "path mismatch for '{key}'");
            let parsed = PathData::parse(rust_data)
                .unwrap_or_else(|e| panic!("failed to parse '{key}': {e}"));
            assert!(!parsed.commands().is_empty(), "empty commands for '{key}'");
            let grid = if key == "IconExpand" || key == "IconCollapse" {
                icons::POPUP_GRID_SIZE
            } else {
                icons::GRID_SIZE
            };
            surface
                .paint(96, |canvas| {
                    canvas.draw_line_icon(
                        rust_data,
                        crate::graphics::Rect::from_xywh(4.0, 4.0, 24.0, 24.0),
                        grid,
                        icons::STROKE_WIDTH,
                        crate::graphics::Color::WHITE,
                    );
                })
                .unwrap();
            let lit = surface
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(lit > 0, "icon '{key}' rendered no visible pixels");
        }

        for (key, xaml_data) in &glyphs_xaml {
            let short = key
                .strip_prefix("Glyph")
                .unwrap_or_else(|| panic!("unexpected glyph key '{key}'"));
            let rust_data = folder_glyphs::by_name(short)
                .unwrap_or_else(|| panic!("missing folder glyph '{short}'"));
            assert_eq!(rust_data, xaml_data, "path mismatch for '{key}'");
            let parsed = PathData::parse(rust_data)
                .unwrap_or_else(|e| panic!("failed to parse '{key}': {e}"));
            assert!(!parsed.commands().is_empty(), "empty commands for '{key}'");
        }
    }
}
