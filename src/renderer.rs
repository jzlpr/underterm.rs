use crate::terminal::{CursorShape, LineMode, Terminal};
use anyhow::{Result, anyhow};
use fontdb::{Database, Family, Query, Stretch, Style, Weight};
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;

const PADDING: usize = 12;
const DEFAULT_FG: u32 = 0xeeeeee;
const DEFAULT_BG: u32 = 0x111318;

pub struct Renderer {
    font: Font,
    glyphs: HashMap<char, (Metrics, Vec<u8>)>,
    cell_width: usize,
    cell_height: usize,
    baseline: usize,
    font_size: f32,
    foreground: u32,
    background: u32,
    cursor_color: u32,
}

impl Renderer {
    pub fn new(font_size: f32, font_family: Option<&str>) -> Result<Self> {
        let font = load_font(font_family)?;
        let metrics = font.metrics('M', font_size);
        let line = font
            .horizontal_line_metrics(font_size)
            .ok_or_else(|| anyhow!("font has no horizontal line metrics"))?;
        Ok(Self {
            font,
            glyphs: HashMap::new(),
            cell_width: metrics.advance_width.ceil().max(1.0) as usize,
            cell_height: line.new_line_size.ceil().max(1.0) as usize,
            baseline: line.ascent.ceil().max(1.0) as usize,
            font_size,
            foreground: DEFAULT_FG,
            background: DEFAULT_BG,
            cursor_color: 0xe5c07b,
        })
    }

    pub fn set_font_family(&mut self, font_family: Option<&str>) -> Result<()> {
        self.font = load_font(font_family)?;
        self.glyphs.clear();
        self.set_font_size(self.font_size);
        Ok(())
    }

    pub fn set_colors(&mut self, foreground: u32, background: u32, cursor_color: u32) {
        self.foreground = foreground;
        self.background = background;
        self.cursor_color = cursor_color;
    }

    pub fn window_size(&self, columns: usize, rows: usize) -> (u32, u32) {
        (
            (columns * self.cell_width + PADDING * 2) as u32,
            (rows * self.cell_height + PADDING * 2) as u32,
        )
    }

    pub fn cell_size(&self) -> (usize, usize) {
        (self.cell_width, self.cell_height)
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        if !font_size.is_finite() || !(6.0..=48.0).contains(&font_size) {
            return;
        }
        let metrics = self.font.metrics('M', font_size);
        let Some(line) = self.font.horizontal_line_metrics(font_size) else {
            return;
        };
        self.font_size = font_size;
        self.cell_width = metrics.advance_width.ceil().max(1.0) as usize;
        self.cell_height = line.new_line_size.ceil().max(1.0) as usize;
        self.baseline = line.ascent.ceil().max(1.0) as usize;
        self.glyphs.clear();
    }

    pub fn grid_size(&self, width: u32, height: u32) -> (usize, usize) {
        let columns = (width as usize).saturating_sub(PADDING * 2) / self.cell_width;
        let rows = (height as usize).saturating_sub(PADDING * 2) / self.cell_height;
        (columns.max(1), rows.max(1))
    }

    pub fn cell_at(&self, x: f64, y: f64, terminal: &Terminal) -> (usize, usize) {
        let column = ((x.max(PADDING as f64) as usize - PADDING) / self.cell_width)
            .min(terminal.columns() - 1);
        let row = ((y.max(PADDING as f64) as usize - PADDING) / self.cell_height)
            .min(terminal.rows() - 1);
        (row, column)
    }

    pub fn scrollbar_offset_at(
        &self,
        x: f64,
        y: f64,
        width: usize,
        height: usize,
        terminal: &Terminal,
    ) -> Option<usize> {
        let bar_left = width.saturating_sub(10);
        (x >= bar_left as f64 && self.scrollbar_offset_from_y(y, height, terminal).is_some())
            .then(|| self.scrollbar_offset_from_y(y, height, terminal))
            .flatten()
    }

    pub fn scrollbar_offset_from_y(
        &self,
        y: f64,
        height: usize,
        terminal: &Terminal,
    ) -> Option<usize> {
        let history = terminal.scrollback_len();
        if history == 0 {
            return None;
        }
        let track_top = PADDING;
        let track_height = height.saturating_sub(PADDING * 2).max(1);
        let y = (y as usize).clamp(track_top, track_top + track_height - 1);
        let travel = track_height.saturating_sub(1);
        if travel == 0 {
            return Some(0);
        }
        let fraction = (y - track_top) as f64 / travel as f64;
        Some(((1.0 - fraction) * history as f64).round() as usize)
    }

    pub fn draw(&mut self, pixels: &mut [u32], width: usize, height: usize, terminal: &Terminal) {
        pixels.fill(if terminal.reverse_video() {
            self.foreground
        } else {
            self.background
        });
        for row in 0..terminal.rows() {
            let line_mode = terminal.line_mode(row);
            let scale_x = if line_mode == LineMode::SingleWidth {
                1
            } else {
                2
            };
            let scale_y = if matches!(
                line_mode,
                LineMode::DoubleHeightTop | LineMode::DoubleHeightBottom
            ) {
                2
            } else {
                1
            };
            let vertical_offset = if line_mode == LineMode::DoubleHeightBottom {
                self.cell_height
            } else {
                0
            };
            for column in 0..terminal.columns() {
                let cell = terminal.cell(row, column);
                let cell_foreground = if cell.foreground == DEFAULT_FG {
                    self.foreground
                } else {
                    cell.foreground
                };
                let cell_background = if cell.background == DEFAULT_BG {
                    self.background
                } else {
                    cell.background
                };
                let (mut foreground, mut background) = if cell.inverse {
                    (cell_background, cell_foreground)
                } else {
                    (cell_foreground, cell_background)
                };
                if terminal.reverse_video() {
                    std::mem::swap(&mut foreground, &mut background);
                }
                if cell.faint {
                    foreground = dim_color(foreground, background);
                }
                if terminal.is_selected(row, column) {
                    foreground = 0x0011_1318;
                    background = 0x006d_a8ff;
                } else if terminal.is_active_search_match(row, column) {
                    foreground = 0x0011_1318;
                    background = 0x00e5_c07b;
                } else if terminal.is_search_match(row, column) {
                    foreground = 0x0011_1318;
                    background = 0x0098_c379;
                }
                let left = PADDING + column * self.cell_width * scale_x;
                let top = PADDING + row * self.cell_height;
                let text_visible = !cell.blink || terminal.text_blink_phase();
                fill_rect(
                    pixels,
                    width,
                    height,
                    left,
                    top,
                    self.cell_width * scale_x,
                    self.cell_height,
                    background,
                );
                if cell.character != ' ' && !cell.concealed && text_visible {
                    self.draw_glyph_scaled(
                        pixels,
                        width,
                        height,
                        cell.character,
                        left,
                        top,
                        foreground,
                        cell.bold,
                        cell.italic,
                        scale_x,
                        scale_y,
                        vertical_offset,
                    );
                }
                let underline_style = if cell.underline_style > 0 {
                    cell.underline_style
                } else if cell.double_underline {
                    2
                } else if cell.underline || cell.link_id.is_some() {
                    1
                } else {
                    0
                };
                if text_visible && !cell.concealed && underline_style > 0 {
                    let underline_color = cell.underline_color.unwrap_or(foreground);
                    let underline_y = top + self.cell_height.saturating_sub(2);
                    match underline_style {
                        3 => {
                            for x in 0..self.cell_width {
                                let y = if (x / 2) % 2 == 0 {
                                    underline_y
                                } else {
                                    underline_y.saturating_sub(1)
                                };
                                fill_rect(
                                    pixels,
                                    width,
                                    height,
                                    left + x,
                                    y,
                                    1,
                                    1,
                                    underline_color,
                                );
                            }
                        }
                        4 => {
                            for x in (0..self.cell_width).step_by(2) {
                                fill_rect(
                                    pixels,
                                    width,
                                    height,
                                    left + x,
                                    underline_y,
                                    1,
                                    1,
                                    underline_color,
                                );
                            }
                        }
                        5 => {
                            for x in (0..self.cell_width).step_by(4) {
                                fill_rect(
                                    pixels,
                                    width,
                                    height,
                                    left + x,
                                    underline_y,
                                    2.min(self.cell_width - x),
                                    1,
                                    underline_color,
                                );
                            }
                        }
                        _ => fill_rect(
                            pixels,
                            width,
                            height,
                            left,
                            underline_y,
                            self.cell_width,
                            1,
                            underline_color,
                        ),
                    }
                    if underline_style == 2 {
                        fill_rect(
                            pixels,
                            width,
                            height,
                            left,
                            top + self.cell_height.saturating_sub(4),
                            self.cell_width,
                            1,
                            underline_color,
                        );
                    }
                }
                if text_visible && !cell.concealed && cell.overline {
                    fill_rect(
                        pixels,
                        width,
                        height,
                        left,
                        top,
                        self.cell_width,
                        1,
                        foreground,
                    );
                }
                if text_visible && !cell.concealed && cell.strikethrough {
                    fill_rect(
                        pixels,
                        width,
                        height,
                        left,
                        top + self.cell_height / 2,
                        self.cell_width,
                        1,
                        foreground,
                    );
                }
                if text_visible && !cell.concealed && cell.framed {
                    draw_frame(
                        pixels,
                        width,
                        height,
                        left,
                        top,
                        self.cell_width,
                        self.cell_height,
                        foreground,
                    );
                }
                if text_visible && !cell.concealed && cell.encircled {
                    draw_ellipse_outline(
                        pixels,
                        width,
                        height,
                        left,
                        top,
                        self.cell_width,
                        self.cell_height,
                        foreground,
                    );
                }
            }
        }
        if terminal.scrollback_len() > 0 {
            let track_top = PADDING;
            let track_height = height.saturating_sub(PADDING * 2).max(1);
            let thumb_height = (track_height * terminal.rows()
                / (terminal.rows() + terminal.scrollback_len()))
            .max(8)
            .min(track_height);
            let travel = track_height - thumb_height;
            let scrollback = terminal.scrollback_len();
            let thumb_top = track_top
                + (scrollback.saturating_sub(terminal.scrollback_offset()) * travel / scrollback);
            let bar_left = width.saturating_sub(5);
            fill_rect(
                pixels,
                width,
                height,
                bar_left,
                track_top,
                2,
                track_height,
                0x00303844,
            );
            fill_rect(
                pixels,
                width,
                height,
                bar_left.saturating_sub(1),
                thumb_top,
                4,
                thumb_height,
                0x008993a2,
            );
        }
        if terminal.cursor_is_visible() {
            let (row, column) = terminal.cursor();
            let line_mode = terminal.line_mode(row);
            let scale_x = if line_mode == LineMode::SingleWidth {
                1
            } else {
                2
            };
            let scale_y = if matches!(
                line_mode,
                LineMode::DoubleHeightTop | LineMode::DoubleHeightBottom
            ) {
                2
            } else {
                1
            };
            let vertical_offset = if line_mode == LineMode::DoubleHeightBottom {
                self.cell_height
            } else {
                0
            };
            let left = PADDING + column * self.cell_width * scale_x;
            let top = PADDING + row * self.cell_height;
            let cursor_color = self.cursor_color;
            match terminal.cursor_shape() {
                CursorShape::Block => {
                    fill_rect(
                        pixels,
                        width,
                        height,
                        left,
                        top,
                        self.cell_width * scale_x,
                        self.cell_height,
                        cursor_color,
                    );
                    let cell = terminal.cell(row, column);
                    let text_visible = !cell.blink || terminal.text_blink_phase();
                    if cell.character != ' ' && !cell.concealed && text_visible {
                        let cell_foreground = if cell.foreground == DEFAULT_FG {
                            self.foreground
                        } else {
                            cell.foreground
                        };
                        let cell_background = if cell.background == DEFAULT_BG {
                            self.background
                        } else {
                            cell.background
                        };
                        let (mut glyph_foreground, mut glyph_background) = if cell.inverse {
                            (cell_background, cell_foreground)
                        } else {
                            (cell_foreground, cell_background)
                        };
                        if terminal.reverse_video() {
                            std::mem::swap(&mut glyph_foreground, &mut glyph_background);
                        }
                        let glyph_color = glyph_background;
                        self.draw_glyph_scaled(
                            pixels,
                            width,
                            height,
                            cell.character,
                            left,
                            top,
                            glyph_color,
                            cell.bold,
                            cell.italic,
                            scale_x,
                            scale_y,
                            vertical_offset,
                        );
                    }
                }
                CursorShape::Underline => fill_rect(
                    pixels,
                    width,
                    height,
                    left,
                    top + self.cell_height.saturating_sub(2),
                    self.cell_width * scale_x,
                    2,
                    cursor_color,
                ),
                CursorShape::Bar => fill_rect(
                    pixels,
                    width,
                    height,
                    left,
                    top,
                    2.min(self.cell_width),
                    self.cell_height,
                    cursor_color,
                ),
            }
        }
        if let Some(prompt) = terminal
            .search_prompt()
            .map(|query| format!("Search: {query}_"))
            .or_else(|| terminal.copy_notice_active().then(|| "Copied".to_owned()))
        {
            let top = height.saturating_sub(self.cell_height + PADDING / 2);
            fill_rect(
                pixels,
                width,
                height,
                0,
                top,
                width,
                self.cell_height + PADDING / 2,
                0x0020_242b,
            );
            for (column, character) in prompt.chars().enumerate() {
                let left = PADDING + column * self.cell_width;
                if left >= width {
                    break;
                }
                self.draw_glyph(
                    pixels,
                    width,
                    height,
                    character,
                    left,
                    top,
                    0x00dc_dfe4,
                    false,
                    false,
                );
            }
        }
    }

    fn draw_glyph(
        &mut self,
        pixels: &mut [u32],
        width: usize,
        height: usize,
        character: char,
        left: usize,
        top: usize,
        color: u32,
        bold: bool,
        italic: bool,
    ) {
        self.draw_glyph_scaled(
            pixels, width, height, character, left, top, color, bold, italic, 1, 1, 0,
        );
    }

    fn draw_glyph_scaled(
        &mut self,
        pixels: &mut [u32],
        width: usize,
        height: usize,
        character: char,
        left: usize,
        top: usize,
        color: u32,
        bold: bool,
        italic: bool,
        scale_x: usize,
        scale_y: usize,
        vertical_offset: usize,
    ) {
        let (metrics, bitmap) = self
            .glyphs
            .entry(character)
            .or_insert_with(|| self.font.rasterize(character, self.font_size));
        let draw_left = left as isize + metrics.xmin as isize * scale_x as isize;
        let draw_top = top as isize
            + (self.baseline as isize - metrics.ymin as isize - metrics.height as isize)
                * scale_y as isize
            - vertical_offset as isize;
        for y in 0..metrics.height {
            let shear = if italic {
                (metrics.height.saturating_sub(y + 1) / 5) as isize
            } else {
                0
            };
            for x in 0..metrics.width {
                let alpha = bitmap[y * metrics.width + x] as u32;
                if alpha == 0 {
                    continue;
                }
                let px = draw_left + (x as isize + shear) * scale_x as isize;
                let py = draw_top + y as isize * scale_y as isize;
                for dy in 0..scale_y {
                    for dx in 0..scale_x {
                        let scaled_x = px + dx as isize;
                        let scaled_y = py + dy as isize;
                        if scaled_x >= 0
                            && scaled_y >= 0
                            && (scaled_x as usize) < width
                            && (scaled_y as usize) < height
                        {
                            blend_pixel(
                                pixels,
                                width,
                                scaled_x as usize,
                                scaled_y as usize,
                                color,
                                alpha,
                            );
                            if bold && (scaled_x as usize + scale_x) < width {
                                blend_pixel(
                                    pixels,
                                    width,
                                    scaled_x as usize + scale_x,
                                    scaled_y as usize,
                                    color,
                                    alpha / 2,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

fn load_font(font_family: Option<&str>) -> Result<Font> {
    let mut database = Database::new();
    database.load_system_fonts();
    let id = if let Some(font_family) = font_family {
        database
            .faces()
            .find(|face| {
                face.monospaced
                    && face
                        .families
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(font_family))
            })
            .map(|face| face.id)
            .ok_or_else(|| anyhow!("monospace font family `{font_family}` was not found"))?
    } else {
        database
            .query(&Query {
                families: &[Family::Monospace],
                weight: Weight::NORMAL,
                stretch: Stretch::Normal,
                style: Style::Normal,
            })
            .or_else(|| {
                database
                    .faces()
                    .find(|face| {
                        face.monospaced
                            && face.style == Style::Normal
                            && face.weight == Weight::NORMAL
                    })
                    .or_else(|| database.faces().find(|face| face.monospaced))
                    .map(|face| face.id)
            })
            .ok_or_else(|| anyhow!("no monospace face was found in the scanned system fonts"))?
    };
    database
        .with_face_data(id, |bytes, face_index| {
            Font::from_bytes(
                bytes,
                FontSettings {
                    collection_index: face_index,
                    ..FontSettings::default()
                },
            )
            .ok()
        })
        .flatten()
        .ok_or_else(|| anyhow!("could not load the selected monospace font"))
}

fn fill_rect(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    rect_width: usize,
    rect_height: usize,
    color: u32,
) {
    let right = x.saturating_add(rect_width).min(width);
    let bottom = y.saturating_add(rect_height).min(height);
    for py in y.min(height)..bottom {
        let start = py * width + x.min(width);
        let end = py * width + right;
        pixels[start..end].fill(color);
    }
}

fn draw_frame(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    left: usize,
    top: usize,
    cell_width: usize,
    cell_height: usize,
    color: u32,
) {
    if cell_width == 0 || cell_height == 0 {
        return;
    }
    fill_rect(pixels, width, height, left, top, cell_width, 1, color);
    fill_rect(
        pixels,
        width,
        height,
        left,
        top + cell_height.saturating_sub(1),
        cell_width,
        1,
        color,
    );
    fill_rect(pixels, width, height, left, top, 1, cell_height, color);
    fill_rect(
        pixels,
        width,
        height,
        left + cell_width.saturating_sub(1),
        top,
        1,
        cell_height,
        color,
    );
}

fn draw_ellipse_outline(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    left: usize,
    top: usize,
    cell_width: usize,
    cell_height: usize,
    color: u32,
) {
    if cell_width == 0 || cell_height == 0 {
        return;
    }
    let center_x = (cell_width - 1) as f32 / 2.0;
    let center_y = (cell_height - 1) as f32 / 2.0;
    let radius_x = (cell_width as f32 / 2.0).max(1.0);
    let radius_y = (cell_height as f32 / 2.0).max(1.0);
    for y in 0..cell_height {
        for x in 0..cell_width {
            let dx = (x as f32 - center_x) / radius_x;
            let dy = (y as f32 - center_y) / radius_y;
            let distance = dx * dx + dy * dy;
            if (0.72..=1.15).contains(&distance) {
                let px = left + x;
                let py = top + y;
                if px < width && py < height {
                    pixels[py * width + px] = color;
                }
            }
        }
    }
}

fn dim_color(foreground: u32, background: u32) -> u32 {
    let dim_channel = |shift: u32| {
        ((((foreground >> shift) & 0xff_u32) + ((background >> shift) & 0xff_u32)) / 2) << shift
    };
    dim_channel(16) | dim_channel(8) | dim_channel(0)
}

fn blend_pixel(pixels: &mut [u32], width: usize, x: usize, y: usize, color: u32, alpha: u32) {
    let index = y * width + x;
    let old = pixels[index];
    let inverse_alpha = 255 - alpha;
    let blend = |shift| {
        (((color >> shift) & 0xff_u32) * alpha + ((old >> shift) & 0xff_u32) * inverse_alpha)
            / 255_u32
    };
    pixels[index] = (blend(16) << 16) | (blend(8) << 8) | blend(0);
}
