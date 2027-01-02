use std::collections::VecDeque;
use std::ops::Deref;
use std::sync::OnceLock;
use unicode_width::UnicodeWidthChar;
use vte::{Params, Parser, Perform};

const DEFAULT_FG: u32 = 0xeeeeee;
const DEFAULT_BG: u32 = 0x111318;
const KITTY_KEYBOARD_SUPPORTED_FLAGS: u16 = 0b11011;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    #[default]
    Underline,
    Bar,
}

#[derive(Clone, Copy, Default)]
enum CharacterSet {
    #[default]
    Ascii,
    UnitedKingdom,
    DecSpecialGraphics,
    Dutch,
    Finnish,
    French,
    FrenchCanadian,
    German,
    Italian,
    NorwegianDanish,
    Portuguese,
    Spanish,
    Swedish,
    Swiss,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum LineMode {
    #[default]
    SingleWidth,
    DoubleWidth,
    DoubleHeightTop,
    DoubleHeightBottom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub character: char,
    pub foreground: u32,
    pub background: u32,
    pub bold: bool,
    pub faint: bool,
    pub blink: bool,
    pub concealed: bool,
    pub protected: bool,
    pub italic: bool,
    pub underline: bool,
    pub underline_style: u8,
    pub underline_color: Option<u32>,
    pub double_underline: bool,
    pub overline: bool,
    pub framed: bool,
    pub encircled: bool,
    pub strikethrough: bool,
    pub inverse: bool,
    pub link_id: Option<usize>,
}

// Cold rows keep characters separately from runs of identical attributes.
// Only accessed rows materialize full cells; idle maintenance drops that cache.
struct HistoryRow {
    raw: Option<Vec<Cell>>,
    packed: Option<(Vec<char>, Vec<(usize, Cell)>)>,
    decoded: OnceLock<Vec<Cell>>,
    dec_clip: usize,
}
impl From<Vec<Cell>> for HistoryRow {
    fn from(cells: Vec<Cell>) -> Self {
        Self {
            raw: Some(cells),
            packed: None,
            decoded: OnceLock::new(),
            dec_clip: usize::MAX,
        }
    }
}
impl Deref for HistoryRow {
    type Target = [Cell];
    fn deref(&self) -> &[Cell] {
        if let Some(raw) = &self.raw {
            return raw;
        }
        self.decoded.get_or_init(|| {
            let (chars, runs) = self.packed.as_ref().unwrap();
            let mut cells = Vec::with_capacity(chars.len());
            let mut start = 0;
            for &(end, style) in runs {
                cells.extend(
                    chars[start..end]
                        .iter()
                        .map(|&character| Cell { character, ..style }),
                );
                start = end;
            }
            cells
        })
    }
}
impl HistoryRow {
    fn compress(&mut self) {
        self.decoded.take();
        let Some(raw) = &self.raw else {
            return;
        };
        let chars: Vec<char> = raw.iter().map(|c| c.character).collect();
        let mut runs: Vec<(usize, Cell)> = Vec::new();
        for (i, cell) in raw.iter().enumerate() {
            let style = Cell {
                character: ' ',
                ..*cell
            };
            if let Some((end, previous)) = runs.last_mut() {
                if *previous == style {
                    *end = i + 1;
                    continue;
                }
            }
            runs.push((i + 1, style));
        }
        if chars.capacity() * std::mem::size_of::<char>()
            + runs.capacity() * std::mem::size_of::<(usize, Cell)>()
            < raw.len() * std::mem::size_of::<Cell>()
        {
            self.packed = Some((chars, runs));
            self.raw = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TextPosition {
    row: usize,
    column: usize,
}

#[derive(Clone, Copy)]
struct Selection {
    anchor: TextPosition,
    focus: TextPosition,
    include_single: bool,
    rectangular: bool,
}

#[derive(Clone)]
struct SearchMatch {
    row: usize,
    end_row: usize,
    start_column: usize,
    end_column: usize,
}

struct SearchState {
    query: String,
    matches: Vec<SearchMatch>,
    active_match: Option<usize>,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            character: ' ',
            foreground: DEFAULT_FG,
            background: DEFAULT_BG,
            bold: false,
            faint: false,
            blink: false,
            concealed: false,
            protected: false,
            italic: false,
            underline: false,
            underline_style: 0,
            underline_color: None,
            double_underline: false,
            overline: false,
            framed: false,
            encircled: false,
            strikethrough: false,
            inverse: false,
            link_id: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Attributes {
    foreground: u32,
    background: u32,
    bold: bool,
    faint: bool,
    blink: bool,
    concealed: bool,
    protected: bool,
    italic: bool,
    underline: bool,
    underline_style: u8,
    underline_color: Option<u32>,
    double_underline: bool,
    overline: bool,
    framed: bool,
    encircled: bool,
    strikethrough: bool,
    inverse: bool,
}

impl Default for Attributes {
    fn default() -> Self {
        Self {
            foreground: DEFAULT_FG,
            background: DEFAULT_BG,
            bold: false,
            faint: false,
            blink: false,
            concealed: false,
            protected: false,
            italic: false,
            underline: false,
            underline_style: 0,
            underline_color: None,
            double_underline: false,
            overline: false,
            framed: false,
            encircled: false,
            strikethrough: false,
            inverse: false,
        }
    }
}

pub struct Terminal {
    parser: Parser,
    rows: usize,
    columns: usize,
    pixel_width: u32,
    pixel_height: u32,
    cell_width: usize,
    cell_height: usize,
    scroll_top: usize,
    scroll_bottom: usize,
    origin_mode: bool,
    left_right_margin_mode: bool,
    left_margin: usize,
    right_margin: usize,
    scrollback_limit: usize,
    lines: Vec<Vec<Cell>>,
    line_wrapped: Vec<bool>,
    line_modes: Vec<LineMode>,
    scrollback: VecDeque<HistoryRow>,
    pending_reflow: usize,
    compression_cursor: usize,
    copy_notice: Option<std::time::Instant>,
    scrollback_wrapped: VecDeque<bool>,
    scrollback_line_modes: VecDeque<LineMode>,
    prompt_marks: VecDeque<usize>,
    view_offset: usize,
    saved_main_screen: Option<(Vec<Vec<Cell>>, Vec<bool>, usize, usize, Attributes)>,
    saved_main_line_modes: Option<Vec<LineMode>>,
    cursor_row: usize,
    cursor_column: usize,
    saved_cursor: (usize, usize),
    saved_attributes: Attributes,
    last_printed_character: Option<char>,
    tab_stops: Vec<bool>,
    attributes: Attributes,
    responses: Vec<Vec<u8>>,
    selection: Option<Selection>,
    bracketed_paste: bool,
    links: Vec<String>,
    active_link: Option<usize>,
    search: Option<SearchState>,
    application_cursor_keys: bool,
    application_keypad: bool,
    backarrow_sends_bs: bool,
    focus_reporting: bool,
    mouse_tracking_mode: u8,
    sgr_mouse_mode: bool,
    utf8_mouse_mode: bool,
    urxvt_mouse_mode: bool,
    pixel_mouse_mode: bool,
    alternate_scroll_mode: bool,
    synchronized_output: bool,
    reverse_video: bool,
    auto_wrap: bool,
    reverse_wrap: bool,
    wrap_pending: bool,
    insert_mode: bool,
    keyboard_action_mode: bool,
    send_receive_mode: bool,
    keyboard_leds: u8,
    keyboard_leds_set: bool,
    attribute_change_extent: u8,
    newline_mode: bool,
    cursor_blink_phase: bool,
    text_blink_phase: bool,
    cursor_shape: CursorShape,
    default_cursor_shape: CursorShape,
    cursor_blink_override: Option<bool>,
    allow_132_columns: bool,
    column_mode_132: bool,
    pub cursor_visible: bool,
    pub title: Option<String>,
    title_stack: Vec<Option<String>>,
    window_resize_request: Option<(usize, usize)>,
    pixel_window_resize_request: Option<(u32, u32)>,
    bell_pending: bool,
    decrqss_active: bool,
    dcs_payload: Vec<u8>,
    sgr_stack: Vec<Attributes>,
    window_position_report_pending: bool,
    clipboard_set_requests: Vec<Vec<u8>>,
    clipboard_query_requests: Vec<Vec<u8>>,
    kitty_keyboard_flags: u8,
    kitty_keyboard_stack: Vec<u8>,
    charsets: [CharacterSet; 4],
    active_charset: usize,
    right_charset: Option<usize>,
    utf8_mode: bool,
    single_shift: Option<usize>,
    saved_dec_modes: Vec<(u16, bool)>,
    modify_other_keys_level: u8,
    conformance_level: u8,
    c1_8bit_output: bool,
    utf8_continuation_bytes: u8,
}

impl Terminal {
    pub fn new(rows: usize, columns: usize, scrollback_limit: usize) -> Self {
        let rows = rows.max(1);
        let columns = columns.max(1);
        Self {
            parser: Parser::new(),
            rows,
            columns,
            pixel_width: 0,
            pixel_height: 0,
            cell_width: 0,
            cell_height: 0,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            origin_mode: false,
            left_right_margin_mode: false,
            left_margin: 0,
            right_margin: columns - 1,
            scrollback_limit,
            lines: vec![vec![Cell::default(); columns]; rows],
            line_wrapped: vec![false; rows],
            line_modes: vec![LineMode::SingleWidth; rows],
            scrollback: VecDeque::new(),
            pending_reflow: 0,
            compression_cursor: 0,
            copy_notice: None,
            scrollback_wrapped: VecDeque::new(),
            scrollback_line_modes: VecDeque::new(),
            prompt_marks: VecDeque::new(),
            view_offset: 0,
            saved_main_screen: None,
            saved_main_line_modes: None,
            cursor_row: 0,
            cursor_column: 0,
            saved_cursor: (0, 0),
            saved_attributes: Attributes::default(),
            last_printed_character: None,
            tab_stops: (0..columns)
                .map(|column| column > 0 && column % 8 == 0)
                .collect(),
            attributes: Attributes::default(),
            responses: Vec::new(),
            selection: None,
            bracketed_paste: false,
            links: Vec::new(),
            active_link: None,
            search: None,
            application_cursor_keys: false,
            application_keypad: false,
            backarrow_sends_bs: false,
            focus_reporting: false,
            mouse_tracking_mode: 0,
            sgr_mouse_mode: false,
            utf8_mouse_mode: false,
            urxvt_mouse_mode: false,
            pixel_mouse_mode: false,
            alternate_scroll_mode: false,
            synchronized_output: false,
            reverse_video: false,
            auto_wrap: true,
            reverse_wrap: false,
            wrap_pending: false,
            insert_mode: false,
            keyboard_action_mode: false,
            send_receive_mode: true,
            keyboard_leds: 0,
            keyboard_leds_set: false,
            attribute_change_extent: 0,
            newline_mode: false,
            cursor_blink_phase: true,
            text_blink_phase: true,
            cursor_shape: CursorShape::default(),
            default_cursor_shape: CursorShape::default(),
            cursor_blink_override: None,
            allow_132_columns: false,
            column_mode_132: false,
            cursor_visible: true,
            title: None,
            title_stack: Vec::new(),
            window_resize_request: None,
            pixel_window_resize_request: None,
            bell_pending: false,
            decrqss_active: false,
            dcs_payload: Vec::new(),
            sgr_stack: Vec::new(),
            window_position_report_pending: false,
            clipboard_set_requests: Vec::new(),
            clipboard_query_requests: Vec::new(),
            kitty_keyboard_flags: 0,
            kitty_keyboard_stack: Vec::new(),
            charsets: [CharacterSet::Ascii; 4],
            active_charset: 0,
            right_charset: None,
            utf8_mode: true,
            single_shift: None,
            saved_dec_modes: Vec::new(),
            modify_other_keys_level: 0,
            conformance_level: 65,
            c1_8bit_output: false,
            utf8_continuation_bytes: 0,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.cursor_blink_phase = true;
        let mut parser = std::mem::replace(&mut self.parser, Parser::new());
        let mut normalized = Vec::new();
        // Parse ASCII first so a coding-system switch applies to the very next byte.
        for chunk in bytes.chunk_by(|a, b| a.is_ascii() == b.is_ascii()) {
            if chunk[0].is_ascii() {
                self.utf8_continuation_bytes = 0;
                parser.advance(self, chunk);
            } else {
                normalized.clear();
                self.normalize_high_bytes(chunk, &mut normalized);
                parser.advance(self, &normalized);
            }
        }
        self.parser = parser;
        if self.search.is_some() {
            self.refresh_search();
        }
    }

    fn normalize_high_bytes(&mut self, bytes: &[u8], normalized: &mut Vec<u8>) {
        for &byte in bytes {
            if self.utf8_continuation_bytes > 0 {
                if byte & 0xc0 == 0x80 {
                    normalized.push(byte);
                    self.utf8_continuation_bytes -= 1;
                    continue;
                }
                self.utf8_continuation_bytes = 0;
            }
            if (0x80..=0x9f).contains(&byte) {
                normalized.extend_from_slice(&[0x1b, byte - 0x40]);
                continue;
            }
            if !self.utf8_mode {
                // Transport the original GR byte through the UTF-8 parser as Latin-1.
                let mut encoded = [0; 2];
                normalized.extend_from_slice(char::from(byte).encode_utf8(&mut encoded).as_bytes());
                continue;
            }
            self.utf8_continuation_bytes = match byte {
                0xc2..=0xdf => 1,
                0xe0..=0xef => 2,
                0xf0..=0xf4 => 3,
                _ => 0,
            };
            normalized.push(byte);
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn set_pixel_size(&mut self, width: u32, height: u32) {
        self.pixel_width = width;
        self.pixel_height = height;
    }

    pub fn set_cell_size(&mut self, width: usize, height: usize) {
        self.cell_width = width;
        self.cell_height = height;
    }

    pub fn cell(&self, row: usize, column: usize) -> Cell {
        let line = self.scrollback.len() + row - self.view_offset;
        if line < self.scrollback.len() {
            self.scrollback[line]
                .get(column)
                .copied()
                .unwrap_or_default()
        } else {
            self.lines[line - self.scrollback.len()][column]
        }
    }

    pub fn line_mode(&self, row: usize) -> LineMode {
        let line = self.scrollback.len() + row - self.view_offset;
        if line < self.scrollback.len() {
            self.scrollback_line_modes
                .get(line)
                .copied()
                .unwrap_or_default()
        } else {
            self.line_modes
                .get(line - self.scrollback.len())
                .copied()
                .unwrap_or_default()
        }
    }

    fn absolute_line(&self, row: usize) -> &[Cell] {
        if row < self.scrollback.len() {
            &self.scrollback[row]
        } else {
            &self.lines[row - self.scrollback.len()]
        }
    }

    fn absolute_wrapped(&self, row: usize) -> bool {
        if row < self.scrollback.len() {
            self.scrollback_wrapped[row]
        } else {
            self.line_wrapped[row - self.scrollback.len()]
        }
    }

    pub fn link_at(&self, row: usize, column: usize) -> Option<String> {
        if let Some(id) = self.cell(row, column).link_id {
            return self.links.get(id).cloned();
        }
        let absolute = self.scrollback.len() + row - self.view_offset;
        let mut first = absolute;
        while first > 0 && self.absolute_wrapped(first - 1) {
            first -= 1;
        }
        let mut last = absolute;
        while last + 1 < self.scrollback.len() + self.rows && self.absolute_wrapped(last) {
            last += 1;
        }
        let mut line = Vec::new();
        let mut offset = 0;
        for r in first..=last {
            if r < absolute {
                offset += self.absolute_line(r).len();
            }
            line.extend_from_slice(self.absolute_line(r));
        }
        let column = column + offset;
        let boundary = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '\"' | '\'');
        let mut start = column.min(line.len().saturating_sub(1));
        while start > 0 && !boundary(line[start - 1].character) {
            start -= 1;
        }
        let mut end = column.min(line.len());
        while end < line.len() && !boundary(line[end].character) {
            end += 1;
        }
        let token: String = line[start..end].iter().map(|cell| cell.character).collect();
        let trimmed_start = token.trim_start_matches(['(', '[', '{']);
        let prefix = token.chars().count() - trimmed_start.chars().count();
        let token = trimmed_start.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
        if column < start + prefix || column >= start + prefix + token.chars().count() {
            return None;
        }
        ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| token.starts_with(scheme) && token.len() > scheme.len())
            .then(|| token.to_owned())
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor_row, self.cursor_column)
    }

    pub fn cursor_is_visible(&self) -> bool {
        self.cursor_visible && self.cursor_blink_phase && self.view_offset == 0
    }

    pub fn cursor_blink_phase(&self) -> bool {
        self.cursor_blink_phase
    }

    pub fn cursor_shape(&self) -> CursorShape {
        self.cursor_shape
    }

    pub fn set_cursor_shape(&mut self, shape: CursorShape) {
        self.cursor_shape = shape;
        self.default_cursor_shape = shape;
    }

    pub fn cursor_blink_override(&self) -> Option<bool> {
        self.cursor_blink_override
    }

    pub fn set_cursor_blink_phase(&mut self, visible: bool) {
        self.cursor_blink_phase = visible;
    }

    pub fn text_blink_phase(&self) -> bool {
        self.text_blink_phase
    }

    pub fn set_text_blink_phase(&mut self, visible: bool) {
        self.text_blink_phase = visible;
    }

    pub fn has_blinking_text(&self) -> bool {
        self.lines.iter().flatten().any(|cell| cell.blink)
    }

    pub fn application_cursor_keys(&self) -> bool {
        self.application_cursor_keys
    }

    pub fn application_keypad(&self) -> bool {
        self.application_keypad
    }

    pub fn keyboard_action_mode(&self) -> bool {
        self.keyboard_action_mode
    }

    pub fn send_receive_mode(&self) -> bool {
        self.send_receive_mode
    }

    pub fn keyboard_leds(&self) -> u8 {
        self.keyboard_leds
    }

    pub fn keyboard_leds_set(&self) -> bool {
        self.keyboard_leds_set
    }

    pub fn kitty_keyboard_flags(&self) -> u8 {
        self.kitty_keyboard_flags
    }

    pub fn modify_other_keys_level(&self) -> u8 {
        self.modify_other_keys_level
    }

    pub fn backarrow_sends_bs(&self) -> bool {
        self.backarrow_sends_bs
    }

    pub fn focus_reporting(&self) -> bool {
        self.focus_reporting
    }

    pub fn reverse_video(&self) -> bool {
        self.reverse_video
    }

    pub fn mouse_tracking_mode(&self) -> u8 {
        self.mouse_tracking_mode
    }

    pub fn sgr_mouse_mode(&self) -> bool {
        self.sgr_mouse_mode
    }

    pub fn utf8_mouse_mode(&self) -> bool {
        self.utf8_mouse_mode
    }

    pub fn urxvt_mouse_mode(&self) -> bool {
        self.urxvt_mouse_mode
    }

    pub fn pixel_mouse_mode(&self) -> bool {
        self.pixel_mouse_mode
    }

    pub fn alternate_scroll_mode(&self) -> bool {
        self.alternate_scroll_mode
    }

    pub fn alternate_screen_active(&self) -> bool {
        self.saved_main_screen.is_some()
    }

    pub fn synchronized_output(&self) -> bool {
        self.synchronized_output
    }

    pub fn end_synchronized_output(&mut self) {
        self.synchronized_output = false;
    }

    pub fn begin_selection(&mut self, row: usize, column: usize) {
        self.finish_history_reflow();
        let position = self.clamp_position(row, column);
        self.selection = Some(Selection {
            anchor: position,
            focus: position,
            include_single: false,
            rectangular: false,
        });
    }

    pub fn begin_rectangular_selection(&mut self, row: usize, column: usize) {
        self.begin_selection(row, column);
        if let Some(selection) = &mut self.selection {
            selection.rectangular = true;
        }
    }

    pub fn select_word(&mut self, row: usize, column: usize) {
        self.finish_history_reflow();
        let position = self.clamp_position(row, column);
        let is_delimiter = is_word_delimiter(self.cell(position.row, position.column).character);
        let line = self.visible_line(position.row);
        let mut start = position.column;
        while start > 0 && is_word_delimiter(line[start - 1].character) == is_delimiter {
            start -= 1;
        }
        let mut end = position.column;
        while end + 1 < self.columns && is_word_delimiter(line[end + 1].character) == is_delimiter {
            end += 1;
        }
        self.selection = Some(Selection {
            anchor: TextPosition {
                row: position.row,
                column: start,
            },
            focus: TextPosition {
                row: position.row,
                column: end,
            },
            include_single: true,
            rectangular: false,
        });
    }

    pub fn select_line(&mut self, row: usize) {
        self.finish_history_reflow();
        let row = row.min(self.rows - 1);
        let line = self.visible_line(row);
        let end = line
            .iter()
            .rposition(|cell| cell.character != ' ')
            .unwrap_or(0);
        self.selection = Some(Selection {
            anchor: TextPosition { row, column: 0 },
            focus: TextPosition { row, column: end },
            include_single: true,
            rectangular: false,
        });
    }

    pub fn extend_selection(&mut self, row: usize, column: usize) {
        if let Some(mut selection) = self.selection {
            selection.focus = self.clamp_position(row, column);
            self.selection = Some(selection);
        }
    }

    pub fn is_selected(&self, row: usize, column: usize) -> bool {
        let Some(selection) = self.selection else {
            return false;
        };
        if selection.rectangular {
            return (selection.anchor.row.min(selection.focus.row)
                ..=selection.anchor.row.max(selection.focus.row))
                .contains(&row)
                && (selection.anchor.column.min(selection.focus.column)
                    ..=selection.anchor.column.max(selection.focus.column))
                    .contains(&column);
        }
        let (start, end) = if selection.anchor <= selection.focus {
            (selection.anchor, selection.focus)
        } else {
            (selection.focus, selection.anchor)
        };
        let position = TextPosition { row, column };
        position >= start && position <= end
    }

    pub fn begin_search(&mut self) {
        self.finish_history_reflow();
        self.selection = None;
        self.search = Some(SearchState {
            query: String::new(),
            matches: Vec::new(),
            active_match: None,
        });
    }

    pub fn search_active(&self) -> bool {
        self.search.is_some()
    }

    pub fn search_prompt(&self) -> Option<&str> {
        self.search.as_ref().map(|search| search.query.as_str())
    }

    pub fn search_append(&mut self, text: &str) {
        if let Some(search) = &mut self.search {
            search.query.push_str(text);
        }
        self.refresh_search();
    }

    pub fn search_backspace(&mut self) {
        if let Some(search) = &mut self.search {
            search.query.pop();
        }
        self.refresh_search();
    }

    pub fn end_search(&mut self) {
        self.search = None;
    }

    pub fn search_next(&mut self, older: bool) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.matches.is_empty() {
            self.view_offset = 0;
            return;
        }
        let next = match (search.active_match, older) {
            (Some(index), true) => index.saturating_sub(1),
            (Some(index), false) => (index + 1).min(search.matches.len() - 1),
            (None, true) => search.matches.len() - 1,
            (None, false) => 0,
        };
        search.active_match = Some(next);
        let row = search.matches[next].row;
        self.view_offset = self
            .scrollback
            .len()
            .saturating_add(self.rows)
            .saturating_sub(1)
            .saturating_sub(row)
            .min(self.scrollback.len());
    }

    pub fn is_search_match(&self, row: usize, column: usize) -> bool {
        let absolute_row = self.scrollback.len() + row - self.view_offset;
        self.search.as_ref().is_some_and(|search| {
            search.matches.iter().any(|found| {
                (absolute_row, column) >= (found.row, found.start_column)
                    && (absolute_row, column) < (found.end_row, found.end_column)
            })
        })
    }

    pub fn is_active_search_match(&self, row: usize, column: usize) -> bool {
        let absolute_row = self.scrollback.len() + row - self.view_offset;
        self.search.as_ref().is_some_and(|search| {
            search
                .active_match
                .and_then(|index| search.matches.get(index))
                .is_some_and(|found| {
                    (absolute_row, column) >= (found.row, found.start_column)
                        && (absolute_row, column) < (found.end_row, found.end_column)
                })
        })
    }

    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection?;
        if selection.anchor == selection.focus && !selection.include_single {
            return None;
        }
        if selection.rectangular {
            let mut rows = Vec::new();
            for row in selection.anchor.row.min(selection.focus.row)
                ..=selection.anchor.row.max(selection.focus.row)
            {
                rows.push(
                    (selection.anchor.column.min(selection.focus.column)
                        ..=selection.anchor.column.max(selection.focus.column))
                        .map(|column| self.cell(row, column).character)
                        .collect::<String>(),
                );
            }
            return Some(rows.join("\n"));
        }
        let (start, end) = if selection.anchor <= selection.focus {
            (selection.anchor, selection.focus)
        } else {
            (selection.focus, selection.anchor)
        };
        let mut text = String::new();
        for row in start.row..=end.row {
            let first_column = if row == start.row { start.column } else { 0 };
            let last_column = if row == end.row {
                end.column
            } else {
                self.columns - 1
            };
            for column in first_column..=last_column {
                text.push(self.cell(row, column).character);
            }
            let absolute_row = self.scrollback.len() + row - self.view_offset;
            if row != end.row && !self.absolute_wrapped(absolute_row) {
                while text.ends_with(' ') {
                    text.pop();
                }
                text.push('\n');
            }
        }
        Some(text)
    }

    pub fn paste_bytes(&self, text: &str) -> Vec<u8> {
        // Clipboard text has platform-specific newlines. A terminal Enter is CR.
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        self.paste_raw_bytes(normalized.as_bytes())
    }

    pub fn paste_raw_bytes(&self, text: &[u8]) -> Vec<u8> {
        if self.bracketed_paste {
            let mut bytes = b"\x1b[200~".to_vec();
            bytes.extend_from_slice(text);
            bytes.extend_from_slice(b"\x1b[201~");
            bytes
        } else {
            text.to_vec()
        }
    }

    pub fn scroll_by(&mut self, rows: isize) {
        self.finish_history_reflow();
        if self.saved_main_screen.is_some() {
            return;
        }
        if rows > 0 {
            self.view_offset = self
                .view_offset
                .saturating_add(rows as usize)
                .min(self.scrollback.len());
        } else {
            self.view_offset = self.view_offset.saturating_sub(rows.unsigned_abs());
        }
        self.selection = None;
    }

    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }

    pub fn scrollback_offset(&self) -> usize {
        self.view_offset
    }

    pub fn set_scrollback_offset(&mut self, offset: usize) {
        self.finish_history_reflow();
        if self.saved_main_screen.is_some() {
            return;
        }
        self.view_offset = offset.min(self.scrollback.len());
        self.selection = None;
    }

    pub fn jump_prompt(&mut self, older: bool) -> bool {
        self.finish_history_reflow();
        if self.saved_main_screen.is_some() || self.prompt_marks.is_empty() {
            return false;
        }
        let current_bottom = self.scrollback.len() + self.rows - 1 - self.view_offset;
        let target = if older {
            self.prompt_marks
                .iter()
                .copied()
                .filter(|row| *row < current_bottom)
                .next_back()
        } else {
            self.prompt_marks
                .iter()
                .copied()
                .find(|row| *row > current_bottom)
        };
        let Some(target) = target else {
            return false;
        };
        self.view_offset = self
            .scrollback
            .len()
            .saturating_add(self.rows)
            .saturating_sub(1)
            .saturating_sub(target)
            .min(self.scrollback.len());
        self.selection = None;
        true
    }

    pub fn set_scrollback_limit(&mut self, limit: usize) {
        self.scrollback_limit = limit;
        self.trim_scrollback();
        self.view_offset = self.view_offset.min(self.scrollback.len());
        if self.search.is_some() {
            self.refresh_search();
        }
    }

    fn trim_scrollback(&mut self) {
        while self.scrollback.len() > self.scrollback_limit {
            self.scrollback.pop_front();
            self.pending_reflow = self.pending_reflow.saturating_sub(1);
            self.scrollback_wrapped.pop_front();
            self.scrollback_line_modes.pop_front();
            while self.prompt_marks.front() == Some(&0) {
                self.prompt_marks.pop_front();
            }
            for mark in &mut self.prompt_marks {
                *mark -= 1;
            }
        }
    }

    fn mark_prompt(&mut self) {
        if self.saved_main_screen.is_some() {
            return;
        }
        let row = self.scrollback.len() + self.cursor_row;
        if self.prompt_marks.back() != Some(&row) {
            self.prompt_marks.push_back(row);
        }
    }

    fn adjust_prompt_marks_for_region_lines(&mut self, row: usize, count: usize, inserting: bool) {
        let screen_start = self.scrollback.len();
        let start = screen_start + row;
        let region_end = screen_start + self.scroll_bottom + 1;
        let edit_end = start + count;
        self.prompt_marks = self
            .prompt_marks
            .iter()
            .filter_map(|mark| {
                if *mark < start || *mark >= region_end {
                    Some(*mark)
                } else if inserting {
                    mark.checked_add(count)
                        .filter(|shifted| *shifted < region_end)
                } else if *mark < edit_end {
                    None
                } else {
                    Some(mark - count)
                }
            })
            .collect();
    }

    fn adjust_prompt_marks_for_screen_scroll(&mut self, down: bool) {
        let screen_start = self.scrollback.len();
        let region_start = screen_start + self.scroll_top;
        let region_end = screen_start + self.scroll_bottom + 1;
        self.prompt_marks = self
            .prompt_marks
            .iter()
            .filter_map(|mark| {
                if *mark < region_start || *mark >= region_end {
                    Some(*mark)
                } else if down {
                    mark.checked_add(1).filter(|shifted| *shifted < region_end)
                } else if *mark == region_start {
                    None
                } else {
                    Some(mark - 1)
                }
            })
            .collect();
    }

    pub fn drain_responses(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.responses)
            .iter()
            .map(|response| self.encode_response(response))
            .collect()
    }

    pub fn encode_response(&self, bytes: &[u8]) -> Vec<u8> {
        if !self.c1_8bit_output {
            return bytes.to_vec();
        }
        let mut encoded = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == 0x1b
                && let Some(&next) = bytes.get(index + 1)
                && matches!(next, b'[' | b']' | b'P' | b'\\' | b'^' | b'_' | b'X')
            {
                encoded.push(next + 0x40);
                index += 2;
            } else {
                encoded.push(bytes[index]);
                index += 1;
            }
        }
        encoded
    }

    pub fn take_window_resize_request(&mut self) -> Option<(usize, usize)> {
        self.window_resize_request.take()
    }

    pub fn take_pixel_window_resize_request(&mut self) -> Option<(u32, u32)> {
        self.pixel_window_resize_request.take()
    }

    pub fn take_window_position_report_request(&mut self) -> bool {
        std::mem::take(&mut self.window_position_report_pending)
    }

    pub fn drain_clipboard_set_requests(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.clipboard_set_requests)
    }

    pub fn drain_clipboard_query_requests(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.clipboard_query_requests)
    }

    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell_pending)
    }

    pub fn resize(&mut self, rows: usize, columns: usize) {
        self.selection = None;
        let rows = rows.max(1);
        let columns = columns.max(1);
        self.left_margin = 0;
        self.right_margin = columns - 1;
        let had_full_scroll_region = self.scroll_top == 0 && self.scroll_bottom + 1 == self.rows;
        self.scroll_top = self.scroll_top.min(rows - 1);
        self.scroll_bottom = if had_full_scroll_region {
            rows - 1
        } else {
            self.scroll_bottom.min(rows - 1)
        };
        if self.scroll_top >= self.scroll_bottom {
            self.scroll_top = 0;
            self.scroll_bottom = rows - 1;
        }
        self.resize_tab_stops(columns);
        if columns != self.columns {
            for row in &mut self.scrollback {
                row.dec_clip = row.dec_clip.min(columns);
            }
        }
        if columns != self.columns && self.saved_main_screen.is_none() {
            self.reflow_recent(columns, rows);
            return;
        }
        if columns != self.columns {
            for line in &mut self.lines {
                line.resize(columns, Cell::default());
            }
            self.pending_reflow = self.scrollback.len();
            if let Some((main_screen, _, _, _, _)) = &mut self.saved_main_screen {
                for line in main_screen {
                    line.resize(columns, Cell::default());
                }
            }
        }
        if rows > self.rows {
            self.lines
                .extend((self.rows..rows).map(|_| vec![Cell::default(); columns]));
            self.line_wrapped.extend((self.rows..rows).map(|_| false));
            self.line_modes
                .extend((self.rows..rows).map(|_| LineMode::SingleWidth));
        } else if rows < self.rows {
            let remove = self.rows - rows;
            for _ in 0..remove {
                if !self.lines.is_empty() {
                    let line = self.lines.remove(0);
                    let wrapped = self.line_wrapped.remove(0);
                    let line_mode = self.line_modes.remove(0);
                    if self.saved_main_screen.is_none() {
                        self.scrollback.push_back(line.into());
                        self.scrollback_wrapped.push_back(wrapped);
                        self.scrollback_line_modes.push_back(line_mode);
                    }
                }
            }
        }
        if let Some((main_screen, main_wrapped, _, _, _)) = &mut self.saved_main_screen {
            if main_screen.len() > rows {
                main_screen.truncate(rows);
                main_wrapped.truncate(rows);
            } else {
                main_screen
                    .extend((main_screen.len()..rows).map(|_| vec![Cell::default(); columns]));
                main_wrapped.extend((main_wrapped.len()..rows).map(|_| false));
            }
        }
        if let Some(main_modes) = &mut self.saved_main_line_modes {
            main_modes.resize(rows, LineMode::SingleWidth);
        }
        self.trim_scrollback();
        self.view_offset = self.view_offset.min(self.scrollback.len());
        self.rows = rows;
        self.columns = columns;
        self.cursor_row = self.cursor_row.min(rows - 1);
        self.cursor_column = self.cursor_column.min(columns - 1);
    }

    fn resize_tab_stops(&mut self, columns: usize) {
        let previous_len = self.tab_stops.len();
        self.tab_stops.resize(columns, false);
        for column in previous_len..columns {
            self.tab_stops[column] = column > 0 && column % 8 == 0;
        }
    }

    fn reset_tab_stops(&mut self) {
        self.tab_stops = (0..self.columns)
            .map(|column| column > 0 && column % 8 == 0)
            .collect();
    }

    fn tab_forward(&mut self) {
        let right = if self.left_right_margin_mode {
            self.right_margin
        } else {
            self.columns - 1
        };
        self.cursor_column = self
            .tab_stops
            .get(self.cursor_column + 1..=right)
            .unwrap_or(&[])
            .iter()
            .position(|stop| *stop)
            .map_or(right, |offset| self.cursor_column + offset + 1);
    }

    fn tab_backward(&mut self) {
        let left = if self.left_right_margin_mode {
            self.left_margin
        } else {
            0
        };
        self.cursor_column = self.tab_stops[left..self.cursor_column]
            .iter()
            .rposition(|stop| *stop)
            .map_or(left, |offset| left + offset);
    }

    fn reflow_recent(&mut self, columns: usize, rows: usize) {
        self.selection = None;
        // Old rows retain their original widths until their batch is visited.
        let mut cut = self.scrollback.len().saturating_sub(1500);
        while cut > 0 && self.scrollback_wrapped[cut - 1] {
            cut -= 1;
        }
        let recent = self.scrollback.split_off(cut);
        let wraps = self.scrollback_wrapped.split_off(cut);
        let modes = self.scrollback_line_modes.split_off(cut);
        let mut prefix = std::mem::replace(&mut self.scrollback, recent);
        let mut prefix_wraps = std::mem::replace(&mut self.scrollback_wrapped, wraps);
        let mut prefix_modes = std::mem::replace(&mut self.scrollback_line_modes, modes);
        let old_marks = std::mem::take(&mut self.prompt_marks);
        self.prompt_marks = old_marks
            .iter()
            .filter(|&&m| m >= cut)
            .map(|m| m - cut)
            .collect();
        self.reflow(columns, rows);
        prefix.append(&mut self.scrollback);
        prefix_wraps.append(&mut self.scrollback_wrapped);
        prefix_modes.append(&mut self.scrollback_line_modes);
        self.scrollback = prefix;
        self.scrollback_wrapped = prefix_wraps;
        self.scrollback_line_modes = prefix_modes;
        self.prompt_marks = old_marks
            .into_iter()
            .filter(|&m| m < cut)
            .chain(self.prompt_marks.iter().map(|m| m + cut))
            .collect();
        self.pending_reflow = cut;
        self.trim_scrollback();
        if self.search.is_some() {
            self.finish_history_reflow();
            self.refresh_search();
        }
    }

    fn finish_history_reflow(&mut self) {
        while self.pending_reflow > 0 {
            self.reflow_history_batch();
        }
    }

    fn reflow_history_batch(&mut self) {
        let end = self.pending_reflow.min(self.scrollback.len());
        if end == 0 {
            self.pending_reflow = 0;
            return;
        }
        let mut start = end.saturating_sub(128);
        while start > 0 && self.scrollback_wrapped[start - 1] {
            start -= 1;
        }
        let mut suffix = self.scrollback.split_off(end);
        let batch = self.scrollback.split_off(start);
        let mut suffix_wraps = self.scrollback_wrapped.split_off(end);
        let wraps = self.scrollback_wrapped.split_off(start);
        let mut suffix_modes = self.scrollback_line_modes.split_off(end);
        let modes = self.scrollback_line_modes.split_off(start);
        let mut mapping = Vec::new();
        let mut logical = Vec::new();
        let mut group_rows = Vec::new();
        let mut output = Vec::new();
        for (i, ((line, wrapped), mode)) in batch.into_iter().zip(wraps).zip(modes).enumerate() {
            group_rows.push((i, logical.len()));
            let mut used = if mode == LineMode::SingleWidth {
                line.len()
            } else {
                line.len().min(line.dec_clip)
            };
            if !wrapped && mode == LineMode::SingleWidth {
                while used > 0 && is_default_blank(line[used - 1]) {
                    used -= 1;
                }
            }
            logical.extend_from_slice(&line[..used]);
            if !wrapped || mode != LineMode::SingleWidth {
                let base = output.len();
                if mode != LineMode::SingleWidth || logical.is_empty() {
                    logical.resize(self.columns, Cell::default());
                    output.push((std::mem::take(&mut logical), false, mode));
                } else {
                    let count = logical.len().div_ceil(self.columns);
                    for (n, chunk) in logical.chunks(self.columns).enumerate() {
                        let mut cells = chunk.to_vec();
                        cells.resize(self.columns, Cell::default());
                        output.push((cells, n + 1 < count, mode));
                    }
                }
                for (_, offset) in group_rows.drain(..) {
                    mapping.push(
                        base + if mode == LineMode::SingleWidth {
                            (offset / self.columns).min(output.len() - base - 1)
                        } else {
                            0
                        },
                    );
                }
                logical.clear();
            }
        }
        let new_count = output.len();
        for (cells, wrapped, mode) in output {
            self.scrollback.push_back(cells.into());
            self.scrollback_wrapped.push_back(wrapped);
            self.scrollback_line_modes.push_back(mode);
        }
        self.scrollback.append(&mut suffix);
        self.scrollback_wrapped.append(&mut suffix_wraps);
        self.scrollback_line_modes.append(&mut suffix_modes);
        self.prompt_marks = self
            .prompt_marks
            .iter()
            .map(|&mark| {
                if mark < start {
                    mark
                } else if mark < end {
                    start + mapping[mark - start]
                } else {
                    mark - (end - start) + new_count
                }
            })
            .collect();
        self.pending_reflow = start;
        self.trim_scrollback();
    }

    pub fn note_copy(&mut self) {
        self.copy_notice = Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
    }

    pub fn copy_notice_active(&self) -> bool {
        self.copy_notice.is_some()
    }
    pub fn history_reflow_pending(&self) -> bool {
        self.pending_reflow > 0
    }

    pub fn maintain_history(&mut self) -> bool {
        let expired = self
            .copy_notice
            .is_some_and(|until| std::time::Instant::now() >= until);
        if expired {
            self.copy_notice = None;
        }
        if self.selection.is_some() || self.search.is_some() {
            return expired;
        }
        let reflowed = self.pending_reflow > 0;
        if reflowed {
            self.reflow_history_batch();
        }
        let cold = self.scrollback.len().saturating_sub(self.rows);
        let visible_start = self.scrollback.len().saturating_sub(self.view_offset);
        for _ in 0..cold.min(1000) {
            self.compression_cursor %= cold;
            let index = self.compression_cursor;
            if !(visible_start..visible_start + self.rows).contains(&index) {
                self.scrollback[index].compress();
            }
            self.compression_cursor += 1;
        }
        reflowed || expired
    }

    fn reflow(&mut self, columns: usize, rows: usize) {
        let all_wrapped = self.scrollback_wrapped.iter().chain(&self.line_wrapped);
        let all_modes = self.scrollback_line_modes.iter().chain(&self.line_modes);
        let cursor_absolute_row = self.scrollback.len() + self.cursor_row;
        let mut logical_lines: Vec<(Vec<Cell>, LineMode)> = Vec::new();
        let mut row_positions = Vec::new();
        let mut cursor_logical = (0, 0);
        let mut continues = false;

        for (row_index, ((cells, &wrapped), &mode)) in self
            .scrollback
            .iter()
            .map(|line| &**line)
            .chain(self.lines.iter().map(Vec::as_slice))
            .zip(all_wrapped)
            .zip(all_modes)
            .enumerate()
        {
            // Keep each DEC-sized row intact, including the halves of double-height text.
            if !continues || mode != LineMode::SingleWidth {
                logical_lines.push((Vec::new(), mode));
            }
            continues = wrapped && mode == LineMode::SingleWidth;
            let logical_index = logical_lines.len() - 1;
            let (logical, _) = &mut logical_lines[logical_index];
            row_positions.push((logical_index, logical.len()));
            if row_index == cursor_absolute_row {
                cursor_logical = (logical_index, logical.len() + self.cursor_column);
            }

            let mut used = if mode != LineMode::SingleWidth && row_index < self.scrollback.len() {
                cells.len().min(self.scrollback[row_index].dec_clip)
            } else {
                cells.len()
            };
            if mode == LineMode::SingleWidth {
                if !wrapped {
                    while used > 0 && is_default_blank(cells[used - 1]) {
                        used -= 1;
                    }
                }
                if row_index == cursor_absolute_row {
                    used = used.max(self.cursor_column + 1).min(cells.len());
                }
            }
            logical.extend_from_slice(&cells[..used]);
        }

        let mut reflowed = Vec::new();
        let mut logical_starts = Vec::new();
        let mut cursor_reflowed_row = 0;
        let mut cursor_reflowed_column = 0;
        for (logical_index, (logical, mode)) in logical_lines.iter().enumerate() {
            let start_row = reflowed.len();
            logical_starts.push(start_row);
            if *mode != LineMode::SingleWidth || logical.is_empty() {
                let mut line = logical.clone();
                line.resize(columns, Cell::default());
                reflowed.push((line, false, *mode));
            } else {
                for (segment_index, chunk) in logical.chunks(columns).enumerate() {
                    let mut line = vec![Cell::default(); columns];
                    line[..chunk.len()].copy_from_slice(chunk);
                    reflowed.push((line, (segment_index + 1) * columns < logical.len(), *mode));
                }
            }
            if logical_index == cursor_logical.0 {
                let offset = cursor_logical.1;
                if *mode == LineMode::SingleWidth {
                    let row_offset = (offset / columns).min(reflowed.len() - start_row - 1);
                    cursor_reflowed_row = start_row + row_offset;
                    cursor_reflowed_column = offset % columns;
                } else {
                    cursor_reflowed_row = start_row;
                    cursor_reflowed_column = offset.min(columns.div_ceil(2) - 1);
                }
            }
        }

        let total_rows = reflowed.len();
        let mut screen_start = total_rows.saturating_sub(rows);
        if cursor_reflowed_row < screen_start {
            screen_start = cursor_reflowed_row;
        }
        if total_rows > rows {
            screen_start = screen_start.min(total_rows - rows);
        } else {
            screen_start = 0;
        }

        self.scrollback.clear();
        self.pending_reflow = 0;
        self.scrollback_wrapped.clear();
        self.scrollback_line_modes.clear();
        self.lines.clear();
        self.line_wrapped.clear();
        self.line_modes.clear();
        for (index, (line, wrapped, mode)) in reflowed.into_iter().enumerate() {
            if index < screen_start {
                self.scrollback.push_back(line.into());
                self.scrollback_wrapped.push_back(wrapped);
                self.scrollback_line_modes.push_back(mode);
            } else if index < screen_start + rows {
                self.lines.push(line);
                self.line_wrapped.push(wrapped);
                self.line_modes.push(mode);
            }
        }
        while self.lines.len() < rows {
            self.lines.push(vec![Cell::default(); columns]);
            self.line_wrapped.push(false);
            self.line_modes.push(LineMode::SingleWidth);
        }
        self.prompt_marks = self
            .prompt_marks
            .iter()
            .filter_map(|old_row| {
                let (logical_index, offset) = row_positions.get(*old_row).copied()?;
                let (logical, mode) = logical_lines.get(logical_index)?;
                if *mode != LineMode::SingleWidth {
                    return Some(logical_starts[logical_index]);
                }
                let row_count = logical.len().div_ceil(columns).max(1);
                Some(logical_starts[logical_index] + (offset / columns).min(row_count - 1))
            })
            .collect();
        self.cursor_row = cursor_reflowed_row
            .saturating_sub(screen_start)
            .min(rows - 1);
        self.cursor_column = cursor_reflowed_column;
        self.rows = rows;
        self.columns = columns;
        self.view_offset = 0;
        if self.search.is_some() {
            self.refresh_search();
        }
    }

    fn blank_cell(&self) -> Cell {
        Cell {
            character: ' ',
            foreground: self.attributes.foreground,
            background: self.attributes.background,
            bold: self.attributes.bold,
            faint: self.attributes.faint,
            blink: self.attributes.blink,
            concealed: self.attributes.concealed,
            protected: self.attributes.protected,
            italic: self.attributes.italic,
            underline: self.attributes.underline,
            underline_style: self.attributes.underline_style,
            underline_color: self.attributes.underline_color,
            double_underline: self.attributes.double_underline,
            overline: self.attributes.overline,
            framed: self.attributes.framed,
            encircled: self.attributes.encircled,
            strikethrough: self.attributes.strikethrough,
            inverse: self.attributes.inverse,
            link_id: self.active_link,
        }
    }

    fn clamp_position(&self, row: usize, column: usize) -> TextPosition {
        TextPosition {
            row: row.min(self.rows - 1),
            column: column.min(self.columns - 1),
        }
    }

    fn visible_line(&self, row: usize) -> &[Cell] {
        let absolute_row = self.scrollback.len() + row - self.view_offset;
        if absolute_row < self.scrollback.len() {
            &self.scrollback[absolute_row]
        } else {
            &self.lines[absolute_row - self.scrollback.len()]
        }
    }

    fn refresh_search(&mut self) {
        let Some(search) = &self.search else {
            return;
        };
        let query = search.query.clone();
        let case_sensitive = query.chars().any(char::is_uppercase);
        let needle: Vec<char> = query.chars().collect();
        let mut matches = Vec::new();
        if !needle.is_empty() {
            let mut cells = Vec::new();
            let mut positions = Vec::new();
            for row in 0..self.scrollback.len() + self.rows {
                for (column, cell) in self.absolute_line(row).iter().enumerate() {
                    cells.push(cell.character);
                    positions.push((row, column));
                }
                if self.absolute_wrapped(row) && row + 1 < self.scrollback.len() + self.rows {
                    continue;
                }
                for start in 0..=cells.len().saturating_sub(needle.len()) {
                    if start + needle.len() > cells.len() {
                        break;
                    }
                    if cells[start..start + needle.len()]
                        .iter()
                        .zip(&needle)
                        .all(|(c, wanted)| {
                            if case_sensitive {
                                c == wanted
                            } else {
                                c.to_lowercase().eq(wanted.to_lowercase())
                            }
                        })
                    {
                        let (row, start_column) = positions[start];
                        let (end_row, end_column) = positions[start + needle.len() - 1];
                        matches.push(SearchMatch {
                            row,
                            start_column,
                            end_row,
                            end_column: end_column + 1,
                        });
                    }
                }
                cells.clear();
                positions.clear();
            }
        }
        let active_match = matches.len().checked_sub(1);
        if let Some(search) = &mut self.search {
            search.matches = matches;
            search.active_match = active_match;
            if let Some(index) = active_match {
                let row = search.matches[index].row;
                self.view_offset = self
                    .scrollback
                    .len()
                    .saturating_add(self.rows)
                    .saturating_sub(1)
                    .saturating_sub(row)
                    .min(self.scrollback.len());
            } else {
                self.view_offset = 0;
            }
        }
    }

    fn put_character(&mut self, character: char) {
        let line_mode = self.line_modes[self.cursor_row];
        let double_width = line_mode != LineMode::SingleWidth;
        let left = if double_width {
            0
        } else if self.left_right_margin_mode {
            self.left_margin
        } else {
            0
        };
        let right = if double_width {
            self.columns.div_ceil(2) - 1
        } else if self.left_right_margin_mode {
            self.right_margin
        } else {
            self.columns - 1
        };
        self.cursor_column = self.cursor_column.min(right);
        let width = UnicodeWidthChar::width(character)
            .unwrap_or(1)
            .max(1)
            .min(right - left + 1);
        if self.wrap_pending {
            if self.auto_wrap {
                self.line_wrapped[self.cursor_row] = true;
                self.line_feed();
                self.cursor_column = left;
            } else {
                self.cursor_column = right;
            }
            self.wrap_pending = false;
        }
        if self.cursor_column + width > right + 1 {
            if self.auto_wrap {
                self.line_wrapped[self.cursor_row] = true;
                self.line_feed();
                self.cursor_column = left;
            } else {
                self.cursor_column = right + 1 - width;
            }
        }
        let cell = Cell {
            character,
            foreground: self.attributes.foreground,
            background: self.attributes.background,
            bold: self.attributes.bold,
            faint: self.attributes.faint,
            blink: self.attributes.blink,
            concealed: self.attributes.concealed,
            protected: self.attributes.protected,
            italic: self.attributes.italic,
            underline: self.attributes.underline,
            underline_style: self.attributes.underline_style,
            underline_color: self.attributes.underline_color,
            double_underline: self.attributes.double_underline,
            overline: self.attributes.overline,
            framed: self.attributes.framed,
            encircled: self.attributes.encircled,
            strikethrough: self.attributes.strikethrough,
            inverse: self.attributes.inverse,
            link_id: self.active_link,
        };
        if self.insert_mode {
            self.insert_characters(width);
        }
        self.lines[self.cursor_row][self.cursor_column] = cell;
        if width == 2 && self.cursor_column + 1 <= right && self.cursor_column + 1 < self.columns {
            self.lines[self.cursor_row][self.cursor_column + 1] = self.blank_cell();
        }
        if self.cursor_column + width > right {
            self.cursor_column = right;
            self.wrap_pending = self.auto_wrap;
        } else {
            self.cursor_column += width;
        }
    }

    fn line_feed(&mut self) {
        if self.cursor_row == self.scroll_bottom {
            if self.scroll_top == 0
                && self.scroll_bottom + 1 == self.rows
                && self.saved_main_screen.is_none()
            {
                if self.view_offset > 0 {
                    self.view_offset = self.view_offset.saturating_add(1);
                }
                self.scrollback.push_back(self.lines[0].clone().into());
                self.scrollback_wrapped.push_back(self.line_wrapped[0]);
                self.scrollback_line_modes.push_back(self.line_modes[0]);
                self.trim_scrollback();
                self.view_offset = self.view_offset.min(self.scrollback.len());
            }
            self.scroll_region_up(1, false);
        } else if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        }
    }

    fn set_alternate_screen(&mut self, enabled: bool) {
        if enabled && self.saved_main_screen.is_none() {
            let main_screen = std::mem::replace(
                &mut self.lines,
                vec![vec![Cell::default(); self.columns]; self.rows],
            );
            let main_wrapped = std::mem::replace(&mut self.line_wrapped, vec![false; self.rows]);
            self.saved_main_line_modes = Some(std::mem::replace(
                &mut self.line_modes,
                vec![LineMode::SingleWidth; self.rows],
            ));
            self.saved_main_screen = Some((
                main_screen,
                main_wrapped,
                self.cursor_row,
                self.cursor_column,
                self.attributes,
            ));
            self.cursor_row = 0;
            self.cursor_column = 0;
            self.view_offset = 0;
        } else if !enabled {
            if let Some((main_screen, main_wrapped, row, column, attributes)) =
                self.saved_main_screen.take()
            {
                self.lines = main_screen;
                self.line_wrapped = main_wrapped;
                self.line_modes = self
                    .saved_main_line_modes
                    .take()
                    .unwrap_or_else(|| vec![LineMode::SingleWidth; self.rows]);
                self.cursor_row = row.min(self.rows - 1);
                self.cursor_column = column.min(self.columns - 1);
                self.attributes = attributes;
            }
        }
    }

    fn soft_reset(&mut self) {
        let clear_keyboard_leds = self.keyboard_leds_set && self.keyboard_leds != 0;
        self.cursor_row = 0;
        self.cursor_column = 0;
        self.saved_cursor = (0, 0);
        self.attributes = Attributes::default();
        self.saved_attributes = Attributes::default();
        self.cursor_visible = true;
        self.cursor_blink_phase = true;
        self.text_blink_phase = true;
        self.cursor_shape = self.default_cursor_shape;
        self.cursor_blink_override = None;
        self.allow_132_columns = false;
        self.column_mode_132 = false;
        self.application_cursor_keys = false;
        self.application_keypad = false;
        self.kitty_keyboard_flags = 0;
        self.kitty_keyboard_stack.clear();
        self.charsets = [CharacterSet::Ascii; 4];
        self.active_charset = 0;
        self.right_charset = None;
        self.utf8_mode = true;
        self.single_shift = None;
        self.saved_dec_modes.clear();
        self.modify_other_keys_level = 0;
        self.c1_8bit_output = false;
        self.utf8_continuation_bytes = 0;
        self.backarrow_sends_bs = false;
        self.focus_reporting = false;
        self.mouse_tracking_mode = 0;
        self.sgr_mouse_mode = false;
        self.utf8_mouse_mode = false;
        self.urxvt_mouse_mode = false;
        self.pixel_mouse_mode = false;
        self.alternate_scroll_mode = false;
        self.bracketed_paste = false;
        self.synchronized_output = false;
        self.reverse_video = false;
        self.auto_wrap = true;
        self.reverse_wrap = false;
        self.wrap_pending = false;
        self.insert_mode = false;
        self.keyboard_action_mode = false;
        self.send_receive_mode = true;
        self.keyboard_leds = 0;
        self.keyboard_leds_set = clear_keyboard_leds;
        self.attribute_change_extent = 0;
        self.newline_mode = false;
        self.origin_mode = false;
        self.left_right_margin_mode = false;
        self.left_margin = 0;
        self.right_margin = self.columns - 1;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.reset_tab_stops();
        self.last_printed_character = None;
        self.active_link = None;
        self.selection = None;
        self.view_offset = 0;
        self.line_modes.fill(LineMode::SingleWidth);
    }

    fn hard_reset(&mut self) {
        self.soft_reset();
        self.conformance_level = 65;
        self.saved_main_screen = None;
        self.saved_main_line_modes = None;
        self.lines = vec![vec![Cell::default(); self.columns]; self.rows];
        self.line_wrapped = vec![false; self.rows];
        self.line_modes = vec![LineMode::SingleWidth; self.rows];
        self.scrollback.clear();
        self.pending_reflow = 0;
        self.scrollback_wrapped.clear();
        self.scrollback_line_modes.clear();
        self.prompt_marks.clear();
        self.links.clear();
        self.search = None;
        self.responses.clear();
        self.sgr_stack.clear();
        self.title_stack.clear();
        self.title = Some("underterm.rs".to_owned());
    }

    fn dec_mode_state(&self, mode: u16) -> Option<bool> {
        match mode {
            1 => Some(self.application_cursor_keys),
            5 => Some(self.reverse_video),
            6 => Some(self.origin_mode),
            7 => Some(self.auto_wrap),
            12 => Some(self.cursor_blink_override.unwrap_or(false)),
            45 => Some(self.reverse_wrap),
            3 => Some(self.column_mode_132),
            40 => Some(self.allow_132_columns),
            9 => Some(self.mouse_tracking_mode == 4),
            25 => Some(self.cursor_visible),
            67 => Some(self.backarrow_sends_bs),
            66 => Some(self.application_keypad),
            69 => Some(self.left_right_margin_mode),
            47 | 1047 | 1049 => Some(self.saved_main_screen.is_some()),
            1000 => Some(self.mouse_tracking_mode == 1),
            1002 => Some(self.mouse_tracking_mode == 2),
            1003 => Some(self.mouse_tracking_mode == 3),
            1004 => Some(self.focus_reporting),
            1006 => Some(self.sgr_mouse_mode),
            1005 => Some(self.utf8_mouse_mode),
            1015 => Some(self.urxvt_mouse_mode),
            1016 => Some(self.pixel_mouse_mode),
            1007 => Some(self.alternate_scroll_mode),
            2004 => Some(self.bracketed_paste),
            2026 => Some(self.synchronized_output),
            _ => None,
        }
    }

    fn set_saved_dec_mode(&mut self, mode: u16, enabled: bool) {
        match mode {
            1 => self.application_cursor_keys = enabled,
            5 => self.reverse_video = enabled,
            3 => {
                let enabled = enabled && self.allow_132_columns;
                if self.column_mode_132 != enabled {
                    self.column_mode_132 = enabled;
                    self.clear_screen();
                    self.cursor_row = 0;
                    self.cursor_column = 0;
                    self.window_resize_request = Some((self.rows, if enabled { 132 } else { 80 }));
                }
            }
            40 => self.allow_132_columns = enabled,
            6 => {
                self.origin_mode = enabled;
                self.cursor_row = if enabled { self.scroll_top } else { 0 };
                self.cursor_column = if self.left_right_margin_mode {
                    self.left_margin
                } else {
                    0
                };
            }
            7 => self.auto_wrap = enabled,
            12 => self.cursor_blink_override = Some(enabled),
            25 => self.cursor_visible = enabled,
            45 => self.reverse_wrap = enabled,
            66 => self.application_keypad = enabled,
            67 => self.backarrow_sends_bs = enabled,
            69 => {
                self.left_right_margin_mode = enabled;
                self.left_margin = 0;
                self.right_margin = self.columns - 1;
            }
            47 | 1047 | 1049 => self.set_alternate_screen(enabled),
            9 => self.mouse_tracking_mode = if enabled { 4 } else { 0 },
            1000 => self.mouse_tracking_mode = if enabled { 1 } else { 0 },
            1002 => self.mouse_tracking_mode = if enabled { 2 } else { 0 },
            1003 => self.mouse_tracking_mode = if enabled { 3 } else { 0 },
            1004 => self.focus_reporting = enabled,
            1005 => self.utf8_mouse_mode = enabled,
            1006 => self.sgr_mouse_mode = enabled,
            1007 => self.alternate_scroll_mode = enabled,
            1015 => self.urxvt_mouse_mode = enabled,
            1016 => self.pixel_mouse_mode = enabled,
            2004 => self.bracketed_paste = enabled,
            2026 => self.synchronized_output = enabled,
            _ => {}
        }
    }

    fn clear_line_from_cursor(&mut self) {
        self.line_wrapped[self.cursor_row] = false;
        let blank = self.blank_cell();
        for cell in &mut self.lines[self.cursor_row][self.cursor_column..] {
            *cell = blank;
        }
    }

    fn clear_line_to_cursor(&mut self) {
        let blank = self.blank_cell();
        for cell in &mut self.lines[self.cursor_row][..=self.cursor_column] {
            *cell = blank;
        }
    }

    fn clear_screen(&mut self) {
        let blank = self.blank_cell();
        for line in &mut self.lines {
            line.fill(blank);
        }
        self.line_wrapped.fill(false);
        self.line_modes.fill(LineMode::SingleWidth);
    }

    fn selective_erase_range(&mut self, row: usize, start: usize, end: usize) {
        let mut blank = self.blank_cell();
        blank.protected = false;
        for cell in &mut self.lines[row][start..end] {
            if !cell.protected {
                *cell = blank;
            }
        }
    }

    fn selective_erase_display(&mut self, mode: u16) {
        match mode {
            1 => {
                for row in 0..self.cursor_row {
                    self.selective_erase_range(row, 0, self.columns);
                }
                self.selective_erase_range(self.cursor_row, 0, self.cursor_column + 1);
            }
            2 => {
                for row in 0..self.rows {
                    self.selective_erase_range(row, 0, self.columns);
                }
            }
            _ => {
                self.selective_erase_range(self.cursor_row, self.cursor_column, self.columns);
                for row in self.cursor_row + 1..self.rows {
                    self.selective_erase_range(row, 0, self.columns);
                }
            }
        }
        self.selection = None;
    }

    fn clear_scrollback(&mut self) {
        let removed_rows = self.scrollback.len();
        self.scrollback.clear();
        self.pending_reflow = 0;
        self.scrollback_wrapped.clear();
        self.scrollback_line_modes.clear();
        self.prompt_marks = self
            .prompt_marks
            .iter()
            .filter_map(|mark| mark.checked_sub(removed_rows))
            .collect();
        self.view_offset = 0;
        self.selection = None;
        if self.search.is_some() {
            self.refresh_search();
        }
    }

    fn insert_characters(&mut self, count: usize) {
        let count = count.min(self.columns - self.cursor_column);
        let blank = self.blank_cell();
        let line = &mut self.lines[self.cursor_row];
        line.copy_within(
            self.cursor_column..self.columns - count,
            self.cursor_column + count,
        );
        line[self.cursor_column..self.cursor_column + count].fill(blank);
    }

    fn delete_characters(&mut self, count: usize) {
        let count = count.min(self.columns - self.cursor_column);
        let blank = self.blank_cell();
        let line = &mut self.lines[self.cursor_row];
        line.copy_within(self.cursor_column + count..self.columns, self.cursor_column);
        line[self.columns - count..].fill(blank);
    }

    fn erase_characters(&mut self, count: usize) {
        let end = self.cursor_column.saturating_add(count).min(self.columns);
        let blank = self.blank_cell();
        self.lines[self.cursor_row][self.cursor_column..end].fill(blank);
    }

    fn insert_columns(&mut self, count: usize) {
        if self.cursor_row < self.scroll_top || self.cursor_row > self.scroll_bottom {
            return;
        }
        let left = if self.left_right_margin_mode {
            self.left_margin
        } else {
            0
        };
        let right = if self.left_right_margin_mode {
            self.right_margin
        } else {
            self.columns - 1
        };
        if self.cursor_column < left || self.cursor_column > right {
            return;
        }
        let count = count.min(right - self.cursor_column + 1);
        let blank = Cell::default();
        for row in self.scroll_top..=self.scroll_bottom {
            let line = &mut self.lines[row];
            line.copy_within(
                self.cursor_column..right + 1 - count,
                self.cursor_column + count,
            );
            line[self.cursor_column..self.cursor_column + count].fill(blank);
        }
        self.selection = None;
    }

    fn delete_columns(&mut self, count: usize) {
        if self.cursor_row < self.scroll_top || self.cursor_row > self.scroll_bottom {
            return;
        }
        let left = if self.left_right_margin_mode {
            self.left_margin
        } else {
            0
        };
        let right = if self.left_right_margin_mode {
            self.right_margin
        } else {
            self.columns - 1
        };
        if self.cursor_column < left || self.cursor_column > right {
            return;
        }
        let count = count.min(right - self.cursor_column + 1);
        let blank = Cell::default();
        for row in self.scroll_top..=self.scroll_bottom {
            let line = &mut self.lines[row];
            line.copy_within(self.cursor_column + count..right + 1, self.cursor_column);
            line[right + 1 - count..=right].fill(blank);
        }
        self.selection = None;
    }

    fn shift_columns(&mut self, count: usize, rightward: bool) {
        let left = if self.left_right_margin_mode {
            self.left_margin
        } else {
            0
        };
        let right = if self.left_right_margin_mode {
            self.right_margin
        } else {
            self.columns - 1
        };
        let width = right - left + 1;
        let count = count.min(width);
        let blank = Cell::default();
        for row in self.scroll_top..=self.scroll_bottom {
            let line = &mut self.lines[row];
            if rightward {
                line.copy_within(left..right + 1 - count, left + count);
                line[left..left + count].fill(blank);
            } else {
                line.copy_within(left + count..right + 1, left);
                line[right + 1 - count..=right].fill(blank);
            }
        }
        self.selection = None;
    }

    fn attribute_change_positions(
        &self,
        top: usize,
        left: usize,
        bottom: usize,
        right: usize,
    ) -> Vec<(usize, usize)> {
        let top = top.min(self.rows - 1);
        let bottom = bottom.min(self.rows - 1);
        let left = left.min(self.columns - 1);
        let right = right.min(self.columns - 1);
        if self.attribute_change_extent == 2 {
            return (top..=bottom)
                .flat_map(|row| (left..=right).map(move |column| (row, column)))
                .collect();
        }
        if top == bottom {
            return (left..=right).map(|column| (top, column)).collect();
        }
        (left..self.columns)
            .map(|column| (top, column))
            .chain(((top + 1)..bottom).flat_map(|row| (0..self.columns).map(move |c| (row, c))))
            .chain((0..=right).map(|column| (bottom, column)))
            .collect()
    }

    pub fn local_echo_text(&mut self, text: &str) {
        for character in text.chars() {
            match character {
                '\r' => self.execute(b'\r'),
                '\n' => {
                    self.execute(b'\r');
                    self.line_feed();
                }
                '\t' => self.execute(b'\t'),
                '\x08' => self.local_echo_backspace(),
                character if !character.is_control() => self.print(character),
                _ => {}
            }
        }
    }

    fn local_echo_backspace(&mut self) {
        if self.cursor_column == 0 {
            return;
        }
        self.cursor_column -= 1;
        let blank = self.blank_cell();
        self.lines[self.cursor_row][self.cursor_column] = blank;
        self.selection = None;
        self.wrap_pending = false;
    }

    fn insert_lines(&mut self, count: usize) {
        if self.cursor_row < self.scroll_top || self.cursor_row > self.scroll_bottom {
            return;
        }
        let count = count.min(self.scroll_bottom - self.cursor_row + 1);
        self.adjust_prompt_marks_for_region_lines(self.cursor_row, count, true);
        let blank = vec![Cell::default(); self.columns];
        for _ in 0..count {
            self.lines[self.cursor_row..=self.scroll_bottom].rotate_right(1);
            self.lines[self.cursor_row] = blank.clone();
            self.line_modes[self.cursor_row..=self.scroll_bottom].rotate_right(1);
            self.line_modes[self.cursor_row] = LineMode::SingleWidth;
            self.line_wrapped[self.cursor_row..=self.scroll_bottom].rotate_right(1);
            self.line_wrapped[self.cursor_row] = false;
        }
        self.selection = None;
    }

    fn delete_lines(&mut self, count: usize) {
        if self.cursor_row < self.scroll_top || self.cursor_row > self.scroll_bottom {
            return;
        }
        let count = count.min(self.scroll_bottom - self.cursor_row + 1);
        self.adjust_prompt_marks_for_region_lines(self.cursor_row, count, false);
        let blank = vec![Cell::default(); self.columns];
        for _ in 0..count {
            self.lines[self.cursor_row..=self.scroll_bottom].rotate_left(1);
            self.lines[self.scroll_bottom] = blank.clone();
            self.line_modes[self.cursor_row..=self.scroll_bottom].rotate_left(1);
            self.line_modes[self.scroll_bottom] = LineMode::SingleWidth;
            self.line_wrapped[self.cursor_row..=self.scroll_bottom].rotate_left(1);
            self.line_wrapped[self.scroll_bottom] = false;
        }
        self.selection = None;
    }

    fn scroll_screen_up(&mut self, count: usize) {
        self.scroll_region_up(count, true);
    }

    fn scroll_region_up(&mut self, count: usize, adjust_prompt_marks: bool) {
        let count = count.min(self.scroll_bottom - self.scroll_top + 1);
        for _ in 0..count {
            if adjust_prompt_marks {
                self.adjust_prompt_marks_for_screen_scroll(false);
            }
            self.selection = None;
            self.lines[self.scroll_top..=self.scroll_bottom].rotate_left(1);
            self.lines[self.scroll_bottom] = vec![Cell::default(); self.columns];
            self.line_modes[self.scroll_top..=self.scroll_bottom].rotate_left(1);
            self.line_modes[self.scroll_bottom] = LineMode::SingleWidth;
            self.line_wrapped[self.scroll_top..=self.scroll_bottom].rotate_left(1);
            self.line_wrapped[self.scroll_bottom] = false;
        }
    }

    fn scroll_screen_down(&mut self, count: usize) {
        let count = count.min(self.scroll_bottom - self.scroll_top + 1);
        for _ in 0..count {
            self.adjust_prompt_marks_for_screen_scroll(true);
            self.selection = None;
            self.lines[self.scroll_top..=self.scroll_bottom].rotate_right(1);
            self.lines[self.scroll_top] = vec![Cell::default(); self.columns];
            self.line_modes[self.scroll_top..=self.scroll_bottom].rotate_right(1);
            self.line_modes[self.scroll_top] = LineMode::SingleWidth;
            self.line_wrapped[self.scroll_top..=self.scroll_bottom].rotate_right(1);
            self.line_wrapped[self.scroll_top] = false;
        }
    }

    fn sgr_status_string(&self) -> String {
        let attributes = self.attributes;
        let mut codes = vec!["0".to_owned()];
        if attributes.bold {
            codes.push("1".to_owned());
        }
        if attributes.faint {
            codes.push("2".to_owned());
        }
        if attributes.italic {
            codes.push("3".to_owned());
        }
        if (1..=5).contains(&attributes.underline_style) {
            codes.push(format!("4:{}", attributes.underline_style));
        } else if attributes.underline {
            codes.push("4".to_owned());
        }
        if attributes.double_underline && attributes.underline_style == 0 {
            codes.push("21".to_owned());
        }
        if attributes.blink {
            codes.push("5".to_owned());
        }
        if attributes.inverse {
            codes.push("7".to_owned());
        }
        if attributes.concealed {
            codes.push("8".to_owned());
        }
        if attributes.strikethrough {
            codes.push("9".to_owned());
        }
        if attributes.overline {
            codes.push("53".to_owned());
        }
        if attributes.framed {
            codes.push("51".to_owned());
        }
        if attributes.encircled {
            codes.push("52".to_owned());
        }
        for (code, color, default) in [
            (38, attributes.foreground, DEFAULT_FG),
            (48, attributes.background, DEFAULT_BG),
        ] {
            if color == default {
                codes.push(if code == 38 { "39" } else { "49" }.to_owned());
            } else {
                codes.push(format!(
                    "{code};2;{};{};{}",
                    (color >> 16) & 255,
                    (color >> 8) & 255,
                    color & 255
                ));
            }
        }
        if let Some(color) = attributes.underline_color {
            codes.push(format!(
                "58;2;{};{};{}",
                (color >> 16) & 255,
                (color >> 8) & 255,
                color & 255
            ));
        }
        codes.join(";")
    }

    fn handle_sgr_params(&mut self, params: &Params) {
        if !params.iter().any(|group| group.len() > 1) {
            let values: Vec<u16> = params
                .iter()
                .map(|group| group.first().copied().unwrap_or(0))
                .collect();
            self.handle_sgr(&values);
            return;
        }

        let mut normalized = Vec::new();
        for group in params {
            let Some(&code) = group.first() else {
                continue;
            };
            if matches!(code, 38 | 48 | 58) && group.len() > 1 {
                normalized.push(code);
                let mode = group[1];
                normalized.push(mode);
                match mode {
                    5 if group.len() >= 3 => normalized.push(group[2]),
                    2 if group.len() >= 5 => {
                        let rgb_start = if group.len() >= 6 { 3 } else { 2 };
                        normalized.extend_from_slice(&group[rgb_start..rgb_start + 3]);
                    }
                    _ => {}
                }
            } else if code == 4 && group.len() > 1 {
                normalized.push(0xff00 + group[1].min(5));
            } else {
                normalized.push(code);
            }
        }
        self.handle_sgr(&normalized);
    }

    fn handle_sgr(&mut self, params: &[u16]) {
        if params.is_empty() {
            self.attributes = Attributes::default();
            return;
        }
        let mut index = 0;
        while index < params.len() {
            match params[index] {
                0 => self.attributes = Attributes::default(),
                1 => self.attributes.bold = true,
                2 => self.attributes.faint = true,
                5 | 6 => self.attributes.blink = true,
                8 => self.attributes.concealed = true,
                3 => self.attributes.italic = true,
                9 => self.attributes.strikethrough = true,
                4 => {
                    self.attributes.underline = true;
                    self.attributes.underline_style = 1;
                    self.attributes.double_underline = false;
                }
                21 => {
                    self.attributes.underline = false;
                    self.attributes.underline_style = 2;
                    self.attributes.double_underline = true;
                }
                0xff00..=0xff05 => {
                    self.attributes.underline_style = (params[index] - 0xff00) as u8;
                    self.attributes.underline = self.attributes.underline_style != 0;
                    self.attributes.double_underline = self.attributes.underline_style == 2;
                }
                53 => self.attributes.overline = true,
                51 => self.attributes.framed = true,
                52 => self.attributes.encircled = true,
                7 => self.attributes.inverse = true,
                22 => {
                    self.attributes.bold = false;
                    self.attributes.faint = false;
                }
                29 => self.attributes.strikethrough = false,
                23 => self.attributes.italic = false,
                24 => {
                    self.attributes.underline = false;
                    self.attributes.underline_style = 0;
                    self.attributes.double_underline = false;
                }
                59 => self.attributes.underline_color = None,
                25 => self.attributes.blink = false,
                55 => self.attributes.overline = false,
                54 => {
                    self.attributes.framed = false;
                    self.attributes.encircled = false;
                }
                28 => self.attributes.concealed = false,
                27 => self.attributes.inverse = false,
                30..=37 => self.attributes.foreground = ansi_color(params[index] - 30, false),
                39 => self.attributes.foreground = DEFAULT_FG,
                40..=47 => self.attributes.background = ansi_color(params[index] - 40, false),
                49 => self.attributes.background = DEFAULT_BG,
                90..=97 => self.attributes.foreground = ansi_color(params[index] - 90, true),
                100..=107 => self.attributes.background = ansi_color(params[index] - 100, true),
                38 | 48 | 58 if index + 1 < params.len() => {
                    let color_kind = params[index];
                    let color = match params[index + 1] {
                        5 if index + 2 < params.len() => {
                            index += 2;
                            Some(indexed_color(params[index] as usize))
                        }
                        2 if index + 4 < params.len() => {
                            let r = params[index + 2].min(255) as u32;
                            let g = params[index + 3].min(255) as u32;
                            let b = params[index + 4].min(255) as u32;
                            index += 4;
                            Some((r << 16) | (g << 8) | b)
                        }
                        _ => None,
                    };
                    if let Some(color) = color {
                        match color_kind {
                            38 => self.attributes.foreground = color,
                            48 => self.attributes.background = color,
                            58 => self.attributes.underline_color = Some(color),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            index += 1;
        }
    }
}

impl Perform for Terminal {
    fn print(&mut self, character: char) {
        let character = self.translate_character(character);
        self.last_printed_character = Some(character);
        self.put_character(character);
    }

    fn execute(&mut self, byte: u8) {
        if byte != b'\x07' {
            self.wrap_pending = false;
        }
        match byte {
            0x0e => self.active_charset = 1,
            0x0f => self.active_charset = 0,
            b'\x07' => self.bell_pending = true,
            b'\x08' => {
                if self.cursor_column > 0 {
                    self.cursor_column -= 1;
                } else if self.reverse_wrap
                    && self.cursor_row > self.scroll_top
                    && self.line_wrapped[self.cursor_row - 1]
                {
                    self.cursor_row -= 1;
                    self.cursor_column = if self.left_right_margin_mode {
                        self.right_margin
                    } else {
                        self.columns - 1
                    };
                }
            }
            b'\t' => {
                self.tab_forward();
            }
            b'\n' | b'\x0b' | b'\x0c' => {
                self.line_feed();
                if self.newline_mode {
                    self.cursor_column = if self.left_right_margin_mode {
                        self.left_margin
                    } else {
                        0
                    };
                }
            }
            b'\r' => {
                self.cursor_column = if self.left_right_margin_mode {
                    self.left_margin
                } else {
                    0
                };
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        self.wrap_pending = false;
        let values: Vec<u16> = params
            .iter()
            .map(|part| part.first().copied().unwrap_or(0))
            .collect();
        let first = values
            .first()
            .copied()
            .filter(|value| *value != 0)
            .unwrap_or(1) as usize;
        match action {
            'u' if intermediates.contains(&b'?') => self
                .responses
                .push(format!("\x1b[?{}u", self.kitty_keyboard_flags).into_bytes()),
            'u' if intermediates.contains(&b'>') => {
                if self.kitty_keyboard_stack.len() == 16 {
                    self.kitty_keyboard_stack.remove(0);
                }
                self.kitty_keyboard_stack.push(self.kitty_keyboard_flags);
                self.kitty_keyboard_flags =
                    (values.first().copied().unwrap_or(0) & KITTY_KEYBOARD_SUPPORTED_FLAGS) as u8;
            }
            'u' if intermediates.contains(&b'<') => {
                for _ in 0..first.min(16) {
                    if let Some(flags) = self.kitty_keyboard_stack.pop() {
                        self.kitty_keyboard_flags = flags;
                    } else {
                        self.kitty_keyboard_flags = 0;
                    }
                }
            }
            'u' if intermediates.contains(&b'=') => {
                let flags =
                    (values.first().copied().unwrap_or(0) & KITTY_KEYBOARD_SUPPORTED_FLAGS) as u8;
                let mode = values.get(1).copied().unwrap_or(1);
                match mode {
                    1 => self.kitty_keyboard_flags = flags,
                    2 => self.kitty_keyboard_flags |= flags,
                    3 => self.kitty_keyboard_flags &= !flags,
                    _ => {}
                }
            }
            '@' if intermediates.contains(&b' ') => self.shift_columns(first, false),
            'A' if intermediates.contains(&b' ') => self.shift_columns(first, true),
            'A' => {
                let top = if self.origin_mode { self.scroll_top } else { 0 };
                self.cursor_row = self.cursor_row.saturating_sub(first).max(top);
            }
            'B' | 'e' => {
                let bottom = if self.origin_mode {
                    self.scroll_bottom
                } else {
                    self.rows - 1
                };
                self.cursor_row = (self.cursor_row + first).min(bottom);
            }
            'C' | 'a' => {
                let right = if self.left_right_margin_mode {
                    self.right_margin
                } else {
                    self.columns - 1
                };
                self.cursor_column = (self.cursor_column + first).min(right);
            }
            'D' => {
                let left = if self.left_right_margin_mode {
                    self.left_margin
                } else {
                    0
                };
                self.cursor_column = self.cursor_column.saturating_sub(first).max(left);
            }
            'E' => {
                let bottom = if self.origin_mode {
                    self.scroll_bottom
                } else {
                    self.rows - 1
                };
                self.cursor_row = (self.cursor_row + first).min(bottom);
                self.cursor_column = if self.left_right_margin_mode {
                    self.left_margin
                } else {
                    0
                };
            }
            'F' => {
                let top = if self.origin_mode { self.scroll_top } else { 0 };
                self.cursor_row = self.cursor_row.saturating_sub(first).max(top);
                self.cursor_column = if self.left_right_margin_mode {
                    self.left_margin
                } else {
                    0
                };
            }
            'G' | '`' => {
                let column = first.saturating_sub(1);
                self.cursor_column = if self.left_right_margin_mode {
                    column.max(self.left_margin).min(self.right_margin)
                } else {
                    column.min(self.columns - 1)
                };
            }
            'H' | 'f' => {
                let row = values
                    .first()
                    .copied()
                    .filter(|value| *value != 0)
                    .unwrap_or(1) as usize;
                let column = values
                    .get(1)
                    .copied()
                    .filter(|value| *value != 0)
                    .unwrap_or(1) as usize;
                self.cursor_row = if self.origin_mode {
                    self.scroll_top
                        + row
                            .saturating_sub(1)
                            .min(self.scroll_bottom - self.scroll_top)
                } else {
                    row.saturating_sub(1).min(self.rows - 1)
                };
                self.cursor_column = if self.left_right_margin_mode {
                    self.left_margin
                        + column
                            .saturating_sub(1)
                            .min(self.right_margin - self.left_margin)
                } else {
                    column.saturating_sub(1).min(self.columns - 1)
                };
            }
            'd' => {
                let row = first.saturating_sub(1);
                self.cursor_row = if self.origin_mode {
                    self.scroll_top + row.min(self.scroll_bottom - self.scroll_top)
                } else {
                    row.min(self.rows - 1)
                };
            }
            'r' if intermediates.contains(&b'?') => {
                for mode in values.iter().copied().filter(|mode| *mode != 0) {
                    if let Some((_, enabled)) = self
                        .saved_dec_modes
                        .iter()
                        .find(|(saved_mode, _)| *saved_mode == mode)
                    {
                        self.set_saved_dec_mode(mode, *enabled);
                    }
                }
            }
            'r' if !intermediates.contains(&b'$') => {
                let top = values
                    .first()
                    .copied()
                    .filter(|value| *value != 0)
                    .unwrap_or(1) as usize;
                let bottom = values
                    .get(1)
                    .copied()
                    .filter(|value| *value != 0)
                    .unwrap_or(self.rows as u16) as usize;
                if top < bottom && bottom <= self.rows {
                    self.scroll_top = top - 1;
                    self.scroll_bottom = bottom - 1;
                    self.cursor_row = if self.origin_mode { self.scroll_top } else { 0 };
                    self.cursor_column = if self.left_right_margin_mode {
                        self.left_margin
                    } else {
                        0
                    };
                }
            }
            'J' if intermediates.contains(&b'?') => {
                self.selective_erase_display(values.first().copied().unwrap_or(0));
            }
            'J' => match values.first().copied().unwrap_or(0) {
                2 => self.clear_screen(),
                3 => self.clear_scrollback(),
                1 => {
                    let blank = self.blank_cell();
                    for row in 0..self.cursor_row {
                        self.lines[row].fill(blank);
                        self.line_wrapped[row] = false;
                    }
                    self.clear_line_to_cursor();
                }
                _ => {
                    self.clear_line_from_cursor();
                    let blank = self.blank_cell();
                    for row in self.cursor_row + 1..self.rows {
                        self.lines[row].fill(blank);
                        self.line_wrapped[row] = false;
                    }
                }
            },
            'K' if intermediates.contains(&b'?') => {
                match values.first().copied().unwrap_or(0) {
                    1 => self.selective_erase_range(self.cursor_row, 0, self.cursor_column + 1),
                    2 => self.selective_erase_range(self.cursor_row, 0, self.columns),
                    _ => self.selective_erase_range(
                        self.cursor_row,
                        self.cursor_column,
                        self.columns,
                    ),
                }
                self.selection = None;
            }
            'K' => match values.first().copied().unwrap_or(0) {
                1 => self.clear_line_to_cursor(),
                2 => {
                    let blank = self.blank_cell();
                    self.lines[self.cursor_row].fill(blank);
                    self.line_wrapped[self.cursor_row] = false;
                }
                _ => self.clear_line_from_cursor(),
            },
            '@' => self.insert_characters(first),
            'P' => self.delete_characters(first),
            'X' => self.erase_characters(first),
            'L' => self.insert_lines(first),
            'M' => self.delete_lines(first),
            'S' => self.scroll_screen_up(first),
            'T' => self.scroll_screen_down(first),
            'x' if intermediates.contains(&b'$') && values.len() >= 5 => {
                let top = usize::from(values[1].max(1)).saturating_sub(1);
                let left = usize::from(values[2].max(1)).saturating_sub(1);
                let bottom = usize::from(values[3].max(1)).saturating_sub(1);
                let right = usize::from(values[4].max(1)).saturating_sub(1);
                if top <= bottom && left <= right && top < self.rows && left < self.columns {
                    let bottom = bottom.min(self.rows - 1);
                    let right = right.min(self.columns - 1);
                    let mut cell = self.blank_cell();
                    cell.character = char::from_u32(u32::from(values[0])).unwrap_or(' ');
                    for row in top..=bottom {
                        for column in left..=right {
                            self.lines[row][column] = cell;
                        }
                    }
                    self.selection = None;
                }
            }
            'z' if intermediates.contains(&b'$') && values.len() >= 4 => {
                let top = usize::from(values[0].max(1)).saturating_sub(1);
                let left = usize::from(values[1].max(1)).saturating_sub(1);
                let bottom = usize::from(values[2].max(1)).saturating_sub(1);
                let right = usize::from(values[3].max(1)).saturating_sub(1);
                if top <= bottom && left <= right && top < self.rows && left < self.columns {
                    let blank = self.blank_cell();
                    for row in top..=bottom.min(self.rows - 1) {
                        for column in left..=right.min(self.columns - 1) {
                            self.lines[row][column] = blank;
                        }
                    }
                    self.selection = None;
                }
            }
            '{' if intermediates.contains(&b'$') && values.len() >= 4 => {
                let top = usize::from(values[0].max(1)).saturating_sub(1);
                let left = usize::from(values[1].max(1)).saturating_sub(1);
                let bottom = usize::from(values[2].max(1)).saturating_sub(1);
                let right = usize::from(values[3].max(1)).saturating_sub(1);
                if top <= bottom && left <= right && top < self.rows && left < self.columns {
                    let mut blank = self.blank_cell();
                    blank.protected = false;
                    for row in top..=bottom.min(self.rows - 1) {
                        for column in left..=right.min(self.columns - 1) {
                            if !self.lines[row][column].protected {
                                self.lines[row][column] = blank;
                            }
                        }
                    }
                    self.selection = None;
                }
            }
            'v' if intermediates.contains(&b'$') && values.len() >= 8 => {
                if values[4] == 0 && values[7] == 0 {
                    let source_top = usize::from(values[0].max(1)).saturating_sub(1);
                    let source_left = usize::from(values[1].max(1)).saturating_sub(1);
                    let source_bottom = usize::from(values[2].max(1)).saturating_sub(1);
                    let source_right = usize::from(values[3].max(1)).saturating_sub(1);
                    let target_top = usize::from(values[5].max(1)).saturating_sub(1);
                    let target_left = usize::from(values[6].max(1)).saturating_sub(1);
                    if source_top <= source_bottom
                        && source_left <= source_right
                        && source_top < self.rows
                        && source_left < self.columns
                        && target_top < self.rows
                        && target_left < self.columns
                    {
                        let source_bottom = source_bottom.min(self.rows - 1);
                        let source_right = source_right.min(self.columns - 1);
                        let height = (source_bottom - source_top + 1).min(self.rows - target_top);
                        let width =
                            (source_right - source_left + 1).min(self.columns - target_left);
                        let copied: Vec<Vec<Cell>> = (0..height)
                            .map(|row| {
                                self.lines[source_top + row][source_left..source_left + width]
                                    .to_vec()
                            })
                            .collect();
                        for (row, cells) in copied.into_iter().enumerate() {
                            self.lines[target_top + row][target_left..target_left + width]
                                .copy_from_slice(&cells);
                        }
                        self.selection = None;
                    }
                }
            }
            'r' if intermediates.contains(&b'$') && values.len() >= 5 => {
                let top = usize::from(values[0].max(1)).saturating_sub(1);
                let left = usize::from(values[1].max(1)).saturating_sub(1);
                let bottom = usize::from(values[2].max(1)).saturating_sub(1);
                let right = usize::from(values[3].max(1)).saturating_sub(1);
                if top <= bottom && left <= right && top < self.rows && left < self.columns {
                    let saved_attributes = self.attributes;
                    let positions = self.attribute_change_positions(top, left, bottom, right);
                    for (row, column) in positions {
                        let mut cell = self.lines[row][column];
                        self.attributes = attributes_from_cell(cell);
                        self.handle_sgr(&values[4..]);
                        apply_attributes_to_cell(&mut cell, self.attributes);
                        self.lines[row][column] = cell;
                    }
                    self.attributes = saved_attributes;
                    self.selection = None;
                }
            }
            't' if intermediates.contains(&b'$') && values.len() >= 5 => {
                let top = usize::from(values[0].max(1)).saturating_sub(1);
                let left = usize::from(values[1].max(1)).saturating_sub(1);
                let bottom = usize::from(values[2].max(1)).saturating_sub(1);
                let right = usize::from(values[3].max(1)).saturating_sub(1);
                if top <= bottom && left <= right && top < self.rows && left < self.columns {
                    let positions = self.attribute_change_positions(top, left, bottom, right);
                    for (row, column) in positions {
                        let cell = &mut self.lines[row][column];
                        for attribute in &values[4..] {
                            let reverse_all = *attribute == 0;
                            if reverse_all || *attribute == 1 {
                                cell.bold = !cell.bold;
                            }
                            if reverse_all || *attribute == 4 {
                                cell.underline = !cell.underline;
                                cell.double_underline = false;
                                cell.underline_style = u8::from(cell.underline);
                            }
                            if reverse_all || *attribute == 5 {
                                cell.blink = !cell.blink;
                            }
                            if reverse_all || *attribute == 7 {
                                cell.inverse = !cell.inverse;
                            }
                            if *attribute == 8 {
                                cell.concealed = !cell.concealed;
                            }
                        }
                    }
                    self.selection = None;
                }
            }
            'm' if intermediates.contains(&b'>') && values.first() == Some(&4) => {
                self.modify_other_keys_level = values.get(1).copied().unwrap_or(0).min(2) as u8;
            }
            'm' if intermediates.contains(&b'?') && values.first() == Some(&4) => self
                .responses
                .push(format!("\x1b[>4;{}m", self.modify_other_keys_level).into_bytes()),
            'm' => self.handle_sgr_params(params),
            '{' if intermediates.contains(&b'#') => {
                if self.sgr_stack.len() < 10 {
                    self.sgr_stack.push(self.attributes);
                }
            }
            '}' if intermediates.contains(&b'#') => {
                if let Some(attributes) = self.sgr_stack.pop() {
                    self.attributes = attributes;
                }
            }
            'p' if intermediates.contains(&b'!') => self.soft_reset(),
            'p' if intermediates.contains(&b'"') => {
                let Some(level @ 61..=65) = values.first().copied() else {
                    return;
                };
                let control_mode = values.get(1).copied().unwrap_or(0);
                if level != 61 && control_mode > 2 {
                    return;
                }
                self.soft_reset();
                self.conformance_level = level as u8;
                self.c1_8bit_output = level != 61 && control_mode != 1;
            }
            'p' if intermediates.contains(&b'$') => {
                let private = intermediates.contains(&b'?');
                for mode in values {
                    let enabled = if private {
                        self.dec_mode_state(mode)
                    } else {
                        match mode {
                            2 => Some(self.keyboard_action_mode),
                            4 => Some(self.insert_mode),
                            12 => Some(self.send_receive_mode),
                            20 => Some(self.newline_mode),
                            _ => None,
                        }
                    };
                    let status = match enabled {
                        Some(true) => 1,
                        Some(false) => 2,
                        None => 0,
                    };
                    let prefix = if private { "?" } else { "" };
                    self.responses
                        .push(format!("\x1b[{prefix}{mode};{status}$y").into_bytes());
                }
            }
            'b' => {
                if let Some(character) = self.last_printed_character {
                    for _ in 0..first {
                        self.put_character(character);
                    }
                }
            }
            'x' if intermediates.is_empty() => {
                let request = values.first().copied().unwrap_or(0);
                if request <= 1 {
                    self.responses
                        .push(format!("\x1b[{};1;1;128;128;1;0x", request + 2).into_bytes());
                }
            }
            'x' if intermediates.contains(&b'*') => {
                let extent = values.first().copied().unwrap_or(0);
                if extent <= 2 {
                    self.attribute_change_extent = extent as u8;
                }
            }
            '}' if intermediates.contains(&b'\'') => self.insert_columns(first),
            '~' if intermediates.contains(&b'\'') => self.delete_columns(first),
            'I' => {
                for _ in 0..first {
                    self.tab_forward();
                }
            }
            'Z' => {
                for _ in 0..first {
                    self.tab_backward();
                }
            }
            'g' => match values.first().copied().unwrap_or(0) {
                0 => self.tab_stops[self.cursor_column] = false,
                3 => self.tab_stops.fill(false),
                _ => {}
            },
            'W' if intermediates.contains(&b'?') && values.first().copied().unwrap_or(0) == 5 => {
                self.reset_tab_stops();
            }
            'q' if intermediates.contains(&b' ') => match values.first().copied().unwrap_or(0) {
                0 | 1 => {
                    self.cursor_shape = CursorShape::Block;
                    self.cursor_blink_override = Some(true);
                }
                2 => {
                    self.cursor_shape = CursorShape::Block;
                    self.cursor_blink_override = Some(false);
                }
                3 => {
                    self.cursor_shape = CursorShape::Underline;
                    self.cursor_blink_override = Some(true);
                }
                4 => {
                    self.cursor_shape = CursorShape::Underline;
                    self.cursor_blink_override = Some(false);
                }
                5 => {
                    self.cursor_shape = CursorShape::Bar;
                    self.cursor_blink_override = Some(true);
                }
                6 => {
                    self.cursor_shape = CursorShape::Bar;
                    self.cursor_blink_override = Some(false);
                }
                7 => {
                    self.cursor_shape = self.default_cursor_shape;
                    self.cursor_blink_override = None;
                }
                _ => {}
            },
            'q' if intermediates.contains(&b'"') => {
                self.attributes.protected = values.first().copied() == Some(1);
            }
            'q' if intermediates.is_empty() => {
                for led in &values {
                    match *led {
                        0 => {
                            self.keyboard_leds = 0;
                            self.keyboard_leds_set = true;
                        }
                        1..=3 => {
                            self.keyboard_leds |= 1 << (*led - 1);
                            self.keyboard_leds_set = true;
                        }
                        21..=23 => {
                            self.keyboard_leds &= !(1 << (*led - 21));
                            self.keyboard_leds_set = true;
                        }
                        _ => {}
                    }
                }
            }
            's' if intermediates.contains(&b'?') => {
                for mode in values.iter().copied().filter(|mode| *mode != 0) {
                    if let Some(enabled) = self.dec_mode_state(mode) {
                        if let Some((_, saved_enabled)) = self
                            .saved_dec_modes
                            .iter_mut()
                            .find(|(saved_mode, _)| *saved_mode == mode)
                        {
                            *saved_enabled = enabled;
                        } else {
                            self.saved_dec_modes.push((mode, enabled));
                        }
                    }
                }
            }
            's' => {
                if self.left_right_margin_mode && values.len() >= 2 {
                    let left = usize::from(values[0].max(1));
                    let right = if values[1] == 0 {
                        self.columns
                    } else {
                        usize::from(values[1])
                    };
                    if left < right && right <= self.columns {
                        self.left_margin = left - 1;
                        self.right_margin = right - 1;
                        self.cursor_row = if self.origin_mode { self.scroll_top } else { 0 };
                        self.cursor_column = self.left_margin;
                    }
                } else {
                    self.saved_cursor = (self.cursor_row, self.cursor_column);
                    self.saved_attributes = self.attributes;
                }
            }
            'u' => {
                self.cursor_row = self.saved_cursor.0.min(self.rows - 1);
                self.cursor_column = self
                    .saved_cursor
                    .1
                    .min(if self.left_right_margin_mode {
                        self.right_margin
                    } else {
                        self.columns - 1
                    })
                    .max(if self.left_right_margin_mode {
                        self.left_margin
                    } else {
                        0
                    });
                self.attributes = self.saved_attributes;
            }
            'n' => match (intermediates.contains(&b'?'), values.first().copied()) {
                (false, Some(5)) => self.responses.push(b"\x1b[0n".to_vec()),
                (false, Some(6)) => self.responses.push(
                    format!("\x1b[{};{}R", self.cursor_row + 1, self.cursor_column + 1)
                        .into_bytes(),
                ),
                (true, Some(6)) => self.responses.push(
                    format!("\x1b[?{};{}R", self.cursor_row + 1, self.cursor_column + 1)
                        .into_bytes(),
                ),
                _ => {}
            },
            't' if values.first().copied() == Some(8) && values.len() >= 3 => {
                let rows = values[1].clamp(5, 200);
                let columns = values[2].clamp(20, 512);
                self.window_resize_request = Some((usize::from(rows), usize::from(columns)));
            }
            't' if values.first().copied() == Some(4) && values.len() >= 3 => {
                let height = values[1].clamp(100, 8192);
                let width = values[2].clamp(100, 8192);
                self.pixel_window_resize_request = Some((u32::from(width), u32::from(height)));
            }
            't' if values.first().copied() == Some(11) => {
                self.responses.push(b"\x1b[2t".to_vec());
            }
            't' if values.first().copied() == Some(13) => {
                self.window_position_report_pending = true;
            }
            't' if values.first().copied() == Some(20) => {
                let title = self.title.as_deref().unwrap_or("underterm.rs");
                let title = title
                    .chars()
                    .filter(|character| !character.is_control())
                    .collect::<String>();
                self.responses
                    .push(format!("\x1b]L{title}\x1b\\").into_bytes());
            }
            't' if values.first().copied() == Some(21) => {
                let title = self.title.as_deref().unwrap_or("underterm.rs");
                let title = title
                    .chars()
                    .filter(|character| !character.is_control())
                    .collect::<String>();
                self.responses
                    .push(format!("\x1b]l{title}\x1b\\").into_bytes());
            }
            't' if values.first().copied() == Some(19) => self
                .responses
                .push(format!("\x1b[9;{};{}t", self.rows, self.columns).into_bytes()),
            't' if values.first().copied() == Some(18) => self
                .responses
                .push(format!("\x1b[8;{};{}t", self.rows, self.columns).into_bytes()),
            't' if values.first().copied() == Some(14) => self
                .responses
                .push(format!("\x1b[4;{};{}t", self.pixel_height, self.pixel_width).into_bytes()),
            't' if values.first().copied() == Some(16) => self
                .responses
                .push(format!("\x1b[6;{};{}t", self.cell_height, self.cell_width).into_bytes()),
            'c' if intermediates.contains(&b'>') => {
                if values.first().copied().unwrap_or(0) == 0 {
                    self.responses.push(b"\x1b[>0;0;0c".to_vec());
                }
            }
            'c' if intermediates.contains(&b'=') => {
                if values.first().copied().unwrap_or(0) == 0 {
                    self.responses.push(b"\x1bP!|00000000\x1b\\".to_vec());
                }
            }
            'c' => self.responses.push(b"\x1b[?1;2c".to_vec()),
            'h' | 'l' if intermediates.contains(&b'?') => {
                if values.contains(&1048) {
                    if action == 'h' {
                        self.saved_cursor = (self.cursor_row, self.cursor_column);
                        self.saved_attributes = self.attributes;
                    } else {
                        self.cursor_row = self.saved_cursor.0.min(self.rows - 1);
                        self.cursor_column = self
                            .saved_cursor
                            .1
                            .min(if self.left_right_margin_mode {
                                self.right_margin
                            } else {
                                self.columns - 1
                            })
                            .max(if self.left_right_margin_mode {
                                self.left_margin
                            } else {
                                0
                            });
                        self.attributes = self.saved_attributes;
                    }
                }
                if values.contains(&1) {
                    self.application_cursor_keys = action == 'h';
                }
                if values.contains(&67) {
                    self.backarrow_sends_bs = action == 'h';
                }
                if values.contains(&66) {
                    self.application_keypad = action == 'h';
                }
                if values.contains(&69) {
                    self.left_right_margin_mode = action == 'h';
                    self.left_margin = 0;
                    self.right_margin = self.columns - 1;
                    self.cursor_column = 0;
                }
                if values.contains(&1004) {
                    self.focus_reporting = action == 'h';
                }
                for (value, mode) in [(9, 4), (1000, 1), (1002, 2), (1003, 3)] {
                    if values.contains(&value) {
                        if action == 'h' {
                            self.mouse_tracking_mode = mode;
                        } else if self.mouse_tracking_mode == mode {
                            self.mouse_tracking_mode = 0;
                        }
                    }
                }
                if values.contains(&1006) {
                    self.sgr_mouse_mode = action == 'h';
                }
                if values.contains(&1005) {
                    self.utf8_mouse_mode = action == 'h';
                }
                if values.contains(&1015) {
                    self.urxvt_mouse_mode = action == 'h';
                }
                if values.contains(&1016) {
                    self.pixel_mouse_mode = action == 'h';
                }
                if values.contains(&1007) {
                    self.alternate_scroll_mode = action == 'h';
                }
                if values.contains(&25) {
                    self.cursor_visible = action == 'h';
                }
                if values.contains(&5) {
                    self.reverse_video = action == 'h';
                }
                if values.contains(&7) {
                    self.auto_wrap = action == 'h';
                }
                if values.contains(&45) {
                    self.reverse_wrap = action == 'h';
                }
                if values.contains(&12) {
                    self.cursor_blink_override = Some(action == 'h');
                }
                if values.contains(&40) {
                    self.allow_132_columns = action == 'h';
                }
                if values.contains(&3) && (self.allow_132_columns || action == 'l') {
                    let enabled = action == 'h';
                    if self.column_mode_132 != enabled {
                        self.column_mode_132 = enabled;
                        self.clear_screen();
                        self.cursor_row = 0;
                        self.cursor_column = 0;
                        self.window_resize_request =
                            Some((self.rows, if enabled { 132 } else { 80 }));
                    }
                }
                if values.contains(&6) {
                    self.origin_mode = action == 'h';
                    self.cursor_row = if self.origin_mode { self.scroll_top } else { 0 };
                    self.cursor_column = 0;
                }
                if values.contains(&2004) {
                    self.bracketed_paste = action == 'h';
                }
                if values.contains(&2026) {
                    self.synchronized_output = action == 'h';
                }
                if values.iter().any(|value| matches!(value, 47 | 1047 | 1049)) {
                    self.set_alternate_screen(action == 'h');
                }
            }
            'h' | 'l' => {
                if values.contains(&2) {
                    self.keyboard_action_mode = action == 'h';
                }
                if values.contains(&4) {
                    self.insert_mode = action == 'h';
                }
                if values.contains(&12) {
                    self.send_receive_mode = action == 'h';
                }
                if values.contains(&20) {
                    self.newline_mode = action == 'h';
                }
            }
            _ => {}
        }
    }

    fn hook(&mut self, _params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        self.decrqss_active = action == 'q' && intermediates.contains(&b'$');
        self.dcs_payload.clear();
    }

    fn put(&mut self, byte: u8) {
        if self.decrqss_active && self.dcs_payload.len() < 64 {
            self.dcs_payload.push(byte);
        }
    }

    fn unhook(&mut self) {
        if self.decrqss_active {
            let response = match self.dcs_payload.as_slice() {
                b"m" => format!("\x1bP1$r{}m\x1b\\", self.sgr_status_string()),
                b"*x" => format!("\x1bP1$r{}*x\x1b\\", self.attribute_change_extent),
                b"\"p" => format!(
                    "\x1bP1$r{};{}\"p\x1b\\",
                    self.conformance_level,
                    if self.c1_8bit_output { 0 } else { 1 }
                ),
                b"r" => format!(
                    "\x1bP1$r{};{}r\x1b\\",
                    self.scroll_top + 1,
                    self.scroll_bottom + 1
                ),
                b"s" => format!(
                    "\x1bP1$r{};{}s\x1b\\",
                    self.left_margin + 1,
                    self.right_margin + 1
                ),
                b" q" => {
                    let style = match (self.cursor_shape, self.cursor_blink_override) {
                        (_, None) => 0,
                        (CursorShape::Block, Some(true)) => 1,
                        (CursorShape::Block, Some(false)) => 2,
                        (CursorShape::Underline, Some(true)) => 3,
                        (CursorShape::Underline, Some(false)) => 4,
                        (CursorShape::Bar, Some(true)) => 5,
                        (CursorShape::Bar, Some(false)) => 6,
                    };
                    format!("\x1bP1$r{style} q\x1b\\")
                }
                b"\"q" => {
                    format!("\x1bP1$r{}\"q\x1b\\", u8::from(self.attributes.protected))
                }
                _ => "\x1bP0$r\x1b\\".to_owned(),
            };
            self.responses.push(response.into_bytes());
        }
        self.decrqss_active = false;
        self.dcs_payload.clear();
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        self.wrap_pending = false;
        if intermediates.contains(&b'#') {
            match byte {
                b'3' => self.line_modes[self.cursor_row] = LineMode::DoubleHeightTop,
                b'4' => self.line_modes[self.cursor_row] = LineMode::DoubleHeightBottom,
                b'5' => self.line_modes[self.cursor_row] = LineMode::SingleWidth,
                b'6' => self.line_modes[self.cursor_row] = LineMode::DoubleWidth,
                b'8' => {
                    let mut cell = Cell::default();
                    cell.character = 'E';
                    for row in &mut self.lines {
                        row.fill(cell);
                    }
                    self.line_wrapped.fill(false);
                    self.line_modes.fill(LineMode::SingleWidth);
                    self.selection = None;
                    self.view_offset = 0;
                }
                _ => {}
            }
            if self.line_modes[self.cursor_row] != LineMode::SingleWidth {
                self.cursor_column = self.cursor_column.min(self.columns.div_ceil(2) - 1);
            }
            return;
        }
        if intermediates == b"%" {
            match byte {
                b'@' => self.utf8_mode = false,
                b'G' => self.utf8_mode = true,
                _ => {}
            }
            return;
        }
        if intermediates.contains(&b' ') {
            match byte {
                b'F' => self.c1_8bit_output = false,
                b'G' => self.c1_8bit_output = true,
                _ => {}
            }
            return;
        }
        if intermediates
            .iter()
            .any(|intermediate| matches!(intermediate, b'(' | b')' | b'*' | b'+'))
        {
            let charset = match byte {
                b'B' => Some(CharacterSet::Ascii),
                b'A' => Some(CharacterSet::UnitedKingdom),
                b'0' => Some(CharacterSet::DecSpecialGraphics),
                b'4' => Some(CharacterSet::Dutch),
                b'C' | b'5' => Some(CharacterSet::Finnish),
                b'R' | b'f' => Some(CharacterSet::French),
                b'Q' | b'9' => Some(CharacterSet::FrenchCanadian),
                b'K' => Some(CharacterSet::German),
                b'Y' => Some(CharacterSet::Italian),
                b'6' if intermediates.contains(&b'%') => Some(CharacterSet::Portuguese),
                b'`' | b'E' | b'6' => Some(CharacterSet::NorwegianDanish),
                b'H' | b'7' => Some(CharacterSet::Swedish),
                b'Z' => Some(CharacterSet::Spanish),
                b'=' => Some(CharacterSet::Swiss),
                _ => None,
            };
            if let Some(charset) = charset {
                let index = match intermediates.first() {
                    Some(b'(') => 0,
                    Some(b')') => 1,
                    Some(b'*') => 2,
                    Some(b'+') => 3,
                    _ => return,
                };
                self.charsets[index] = charset;
            }
            return;
        }
        match byte {
            b'N' => self.single_shift = Some(2),
            b'O' => self.single_shift = Some(3),
            b'n' => self.active_charset = 2,
            b'o' => self.active_charset = 3,
            b'~' if intermediates.is_empty() => self.right_charset = Some(1),
            b'}' if intermediates.is_empty() => self.right_charset = Some(2),
            b'|' if intermediates.is_empty() => self.right_charset = Some(3),
            b'7' => {
                self.saved_cursor = (self.cursor_row, self.cursor_column);
                self.saved_attributes = self.attributes;
            }
            b'8' if !intermediates.contains(&b'#') => {
                self.cursor_row = self.saved_cursor.0.min(self.rows - 1);
                self.cursor_column = self
                    .saved_cursor
                    .1
                    .min(if self.left_right_margin_mode {
                        self.right_margin
                    } else {
                        self.columns - 1
                    })
                    .max(if self.left_right_margin_mode {
                        self.left_margin
                    } else {
                        0
                    });
                self.attributes = self.saved_attributes;
            }
            b'D' => self.line_feed(),
            b'E' => {
                self.line_feed();
                self.cursor_column = if self.left_right_margin_mode {
                    self.left_margin
                } else {
                    0
                };
            }
            b'M' => {
                if self.cursor_row == self.scroll_top {
                    self.scroll_screen_down(1);
                } else {
                    self.cursor_row = self.cursor_row.saturating_sub(1);
                }
            }
            b'H' => self.tab_stops[self.cursor_column] = true,
            b'Z' => self.responses.push(b"\x1b[?1;2c".to_vec()),
            b'=' => self.application_keypad = true,
            b'>' => self.application_keypad = false,
            b'c' => self.hard_reset(),
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if params.first().is_some_and(|command| *command == b"52") {
            if let (Some(selection), Some(payload)) = (params.get(1), params.get(2)) {
                if *payload == b"?" {
                    self.clipboard_query_requests.push(selection.to_vec());
                } else if !payload.is_empty() {
                    self.clipboard_set_requests.push(payload.to_vec());
                }
            }
            return;
        }
        if params.first().is_some_and(|command| *command == b"9") {
            self.bell_pending = true;
            return;
        }
        if params.first().is_some_and(|command| *command == b"22") {
            self.title_stack.push(self.title.clone());
            return;
        }
        if params.first().is_some_and(|command| *command == b"23") {
            if let Some(title) = self.title_stack.pop() {
                self.title = Some(title.unwrap_or_else(|| "underterm.rs".to_owned()));
            }
            return;
        }
        if params.first().is_some_and(|command| *command == b"133") {
            if params
                .get(1)
                .is_some_and(|subcommand| subcommand.starts_with(b"A"))
            {
                self.mark_prompt();
            }
            return;
        }
        if params.first().is_some_and(|command| *command == b"8") {
            let Some(uri) = params.get(2) else {
                self.active_link = None;
                return;
            };
            if uri.is_empty() {
                self.active_link = None;
                return;
            }
            let uri = String::from_utf8_lossy(uri).into_owned();
            if !uri.starts_with("https://")
                && !uri.starts_with("http://")
                && !uri.starts_with("mailto:")
            {
                self.active_link = None;
                return;
            }
            let link_id = self.links.iter().position(|existing| existing == &uri);
            self.active_link = Some(link_id.unwrap_or_else(|| {
                self.links.push(uri);
                self.links.len() - 1
            }));
            return;
        }
        if params
            .first()
            .is_some_and(|command| *command == b"0" || *command == b"2")
        {
            if let Some(title) = params.get(1) {
                self.title = Some(String::from_utf8_lossy(title).into_owned());
            }
        }
    }
}

impl Terminal {
    fn translate_character(&mut self, character: char) -> char {
        match character {
            ' '..='~' => {
                let index = self.single_shift.take().unwrap_or(self.active_charset);
                self.charsets[index].translate(character)
            }
            '\u{a1}'..='\u{fe}' if !self.utf8_mode => {
                self.right_charset.map_or(character, |index| {
                    let graphic = char::from(character as u8 & 0x7f);
                    self.charsets[index].translate(graphic)
                })
            }
            _ => character,
        }
    }
}

impl CharacterSet {
    fn translate(self, character: char) -> char {
        match self {
            CharacterSet::Ascii => character,
            CharacterSet::UnitedKingdom if character == '#' => '£',
            CharacterSet::UnitedKingdom => character,
            CharacterSet::Dutch => replace_national_character(
                character,
                &['£', '¾', 'ÿ', '½', '|', '~', '_', '`', '¨', 'ƒ', '¼', '´'],
            ),
            CharacterSet::Finnish => replace_national_character(
                character,
                &['#', '@', 'Ä', 'Ö', 'Å', 'Ü', 'é', 'ä', 'ö', 'å', 'ä', 'ü'],
            ),
            CharacterSet::French => replace_national_character(
                character,
                &['£', 'à', '°', 'ç', '§', '~', '_', '`', 'é', 'ù', 'è', '¨'],
            ),
            CharacterSet::FrenchCanadian => replace_national_character(
                character,
                &['#', 'à', 'â', 'ç', 'ê', 'î', '_', 'ô', 'é', 'ù', 'è', 'û'],
            ),
            CharacterSet::German => replace_national_character(
                character,
                &['#', '§', 'Ä', 'Ö', 'Ü', '~', '_', '`', 'ä', 'ö', 'ü', 'ß'],
            ),
            CharacterSet::Italian => replace_national_character(
                character,
                &['£', '§', '°', 'ç', 'é', '~', '_', 'ù', 'à', 'ò', 'è', 'ì'],
            ),
            CharacterSet::NorwegianDanish => replace_national_character(
                character,
                &['#', '@', 'Æ', 'Ø', 'Å', '~', '_', '`', 'æ', 'ø', 'å', '~'],
            ),
            CharacterSet::Portuguese => replace_national_character(
                character,
                &['#', '@', 'Ã', 'Ç', 'Õ', '~', '_', '`', 'ã', 'ç', 'õ', '~'],
            ),
            CharacterSet::Spanish => replace_national_character(
                character,
                &['£', '§', '¡', 'Ñ', '¿', '~', '_', '`', '`', '°', 'ñ', 'ç'],
            ),
            CharacterSet::Swedish => replace_national_character(
                character,
                &['#', 'É', 'Ä', 'Ö', 'Å', 'Ü', 'é', 'é', 'ä', 'ö', 'å', 'ü'],
            ),
            CharacterSet::Swiss => replace_national_character(
                character,
                &['ü', 'à', 'é', 'ç', 'ê', 'î', 'è', 'ö', 'ä', 'ö', 'ü', 'ü'],
            ),
            CharacterSet::DecSpecialGraphics => match character {
                '`' => '◆',
                'a' => '▒',
                'b' => '␉',
                'c' => '␌',
                'd' => '␍',
                'e' => '␊',
                'f' => '°',
                'g' => '±',
                'h' => '␤',
                'i' => '␋',
                'j' => '┘',
                'k' => '┐',
                'l' => '┌',
                'm' => '└',
                'n' => '┼',
                'o' => '⎺',
                'p' => '⎻',
                'q' => '─',
                'r' => '⎼',
                's' => '⎽',
                't' => '├',
                'u' => '┤',
                'v' => '┴',
                'w' => '┬',
                'x' => '│',
                'y' => '≤',
                'z' => '≥',
                '{' => 'π',
                '|' => '≠',
                '}' => '£',
                '~' => '·',
                _ => character,
            },
        }
    }
}

fn replace_national_character(character: char, replacements: &[char; 12]) -> char {
    const POSITIONS: [char; 12] = ['#', '@', '[', '\\', ']', '^', '_', '`', '{', '|', '}', '~'];
    POSITIONS
        .iter()
        .position(|position| *position == character)
        .map_or(character, |index| replacements[index])
}

fn is_word_delimiter(character: char) -> bool {
    character.is_whitespace() || matches!(character, '(' | ')' | ',')
}

fn attributes_from_cell(cell: Cell) -> Attributes {
    Attributes {
        foreground: cell.foreground,
        background: cell.background,
        bold: cell.bold,
        faint: cell.faint,
        blink: cell.blink,
        concealed: cell.concealed,
        protected: cell.protected,
        italic: cell.italic,
        underline: cell.underline,
        underline_style: cell.underline_style,
        underline_color: cell.underline_color,
        double_underline: cell.double_underline,
        overline: cell.overline,
        framed: cell.framed,
        encircled: cell.encircled,
        strikethrough: cell.strikethrough,
        inverse: cell.inverse,
    }
}

fn apply_attributes_to_cell(cell: &mut Cell, attributes: Attributes) {
    cell.foreground = attributes.foreground;
    cell.background = attributes.background;
    cell.bold = attributes.bold;
    cell.faint = attributes.faint;
    cell.blink = attributes.blink;
    cell.concealed = attributes.concealed;
    cell.protected = attributes.protected;
    cell.italic = attributes.italic;
    cell.underline = attributes.underline;
    cell.underline_style = attributes.underline_style;
    cell.underline_color = attributes.underline_color;
    cell.double_underline = attributes.double_underline;
    cell.overline = attributes.overline;
    cell.framed = attributes.framed;
    cell.encircled = attributes.encircled;
    cell.strikethrough = attributes.strikethrough;
    cell.inverse = attributes.inverse;
}

fn is_default_blank(cell: Cell) -> bool {
    cell.character == ' '
        && cell.foreground == DEFAULT_FG
        && cell.background == DEFAULT_BG
        && !cell.bold
        && !cell.faint
        && !cell.blink
        && !cell.protected
        && !cell.italic
        && !cell.underline
        && cell.underline_color.is_none()
        && !cell.double_underline
        && !cell.overline
        && !cell.framed
        && !cell.encircled
        && !cell.strikethrough
        && !cell.inverse
        && cell.link_id.is_none()
}

fn ansi_color(index: u16, bright: bool) -> u32 {
    const NORMAL: [u32; 8] = [
        0x20242b, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xdcdfe4,
    ];
    const BRIGHT: [u32; 8] = [
        0x5c6370, 0xff7a85, 0xb5e890, 0xffd580, 0x78b8ff, 0xe29cff, 0x72d9e5, 0xffffff,
    ];
    if bright {
        BRIGHT[index as usize % 8]
    } else {
        NORMAL[index as usize % 8]
    }
}

fn indexed_color(index: usize) -> u32 {
    if index < 8 {
        return ansi_color(index as u16, false);
    }
    if index < 16 {
        return ansi_color((index - 8) as u16, true);
    }
    if index < 232 {
        let value = index - 16;
        let levels = [0, 95, 135, 175, 215, 255];
        let r = levels[value / 36] as u32;
        let g = levels[(value / 6) % 6] as u32;
        let b = levels[value % 6] as u32;
        return (r << 16) | (g << 8) | b;
    }
    let gray = (8 + ((index.min(255) - 232) * 10)) as u32;
    (gray << 16) | (gray << 8) | gray
}

#[cfg(test)]
mod desktop_compatibility_tests {
    use super::Terminal;

    #[test]
    fn plain_links_are_detected_without_surrounding_punctuation() {
        let mut terminal = Terminal::new(3, 80, 10);
        terminal.feed(b"See (https://example.org/path). and mailto:a@example.org");
        assert_eq!(
            terminal.link_at(0, 10).as_deref(),
            Some("https://example.org/path")
        );
        assert_eq!(terminal.link_at(0, 4), None);
        assert_eq!(terminal.link_at(0, 29), None);
        assert_eq!(
            terminal.link_at(0, 40).as_deref(),
            Some("mailto:a@example.org")
        );
        assert_eq!(terminal.link_at(0, 0), None);
    }

    #[test]
    fn explicit_osc_links_take_priority_and_history_links_work() {
        let mut terminal = Terminal::new(2, 80, 10);
        terminal.feed(b"\x1b]8;;https://target.org\x1b\\http://label.org\x1b]8;;\x1b\\");
        assert_eq!(
            terminal.link_at(0, 3).as_deref(),
            Some("https://target.org")
        );
        terminal.feed(b"\r\nhttps://history.org\r\nnext\r\nlast");
        terminal.scroll_by(2);
        assert_eq!(
            terminal.link_at(1, 5).as_deref(),
            Some("https://history.org")
        );
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn compression_roundtrips_every_cell_attribute_and_releases_cache() {
        let style = Cell {
            character: '界',
            foreground: 0xabcdef,
            background: 0x123456,
            bold: true,
            faint: true,
            blink: true,
            concealed: true,
            protected: true,
            italic: true,
            underline: true,
            underline_style: 3,
            underline_color: Some(0x456789),
            double_underline: true,
            overline: true,
            framed: true,
            encircled: true,
            strikethrough: true,
            inverse: true,
            link_id: Some(42),
        };
        let mut cells = vec![style; 120];
        for (i, cell) in cells.iter_mut().enumerate() {
            cell.character = if i % 2 == 0 { '界' } else { 'é' };
        }
        cells[80..].fill(Cell::default());
        let mut row = HistoryRow::from(cells.clone());
        row.compress();
        let (chars, runs) = row.packed.as_ref().expect("row should compress");
        assert!(
            chars.len() * 4 + runs.len() * std::mem::size_of::<(usize, Cell)>()
                < cells.len() * std::mem::size_of::<Cell>() / 4
        );
        assert_eq!(&*row, cells.as_slice());
        assert!(row.decoded.get().is_some());
        row.compress();
        assert!(row.decoded.get().is_none());
        assert_eq!(&*row, cells.as_slice());
        let noisy: Vec<_> = (0..100)
            .map(|i| Cell {
                foreground: i,
                ..style
            })
            .collect();
        let mut row = HistoryRow::from(noisy.clone());
        row.compress();
        assert!(row.raw.is_some());
        assert_eq!(&*row, noisy.as_slice());
    }

    fn populate(t: &mut Terminal) {
        for i in 0..1850 {
            if i % 37 == 0 {
                t.feed(b"\x1b]133;A\x1b\\");
            }
            if i % 59 == 0 {
                t.feed(b"\x1b#6");
            }
            t.feed(format!("\x1b[3{}m{i:04} abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ\x1b[0m\r\n", i % 7).as_bytes());
        }
    }

    fn compare(a: &Terminal, b: &Terminal) {
        assert_eq!(a.scrollback.len(), b.scrollback.len());
        for (i, (x, y)) in a.scrollback.iter().zip(&b.scrollback).enumerate() {
            assert!(
                **x == **y,
                "history row {i} differs: {:?} vs {:?}",
                x.iter().map(|c| c.character).collect::<String>(),
                y.iter().map(|c| c.character).collect::<String>()
            );
        }
        assert_eq!(a.lines, b.lines);
        assert!(a.scrollback_line_modes == b.scrollback_line_modes);
        assert!(a.line_modes == b.line_modes);
        assert_eq!(a.line_wrapped, b.line_wrapped);
        assert_eq!(a.scrollback_wrapped, b.scrollback_wrapped);
        assert_eq!(a.cursor(), b.cursor());
        assert_eq!(a.prompt_marks, b.prompt_marks);
    }

    #[test]
    fn incremental_reflow_matches_eager_reflow_with_compressed_history_and_new_output() {
        let mut incremental = Terminal::new(8, 80, 10000);
        let mut eager = Terminal::new(8, 80, 10000);
        populate(&mut incremental);
        populate(&mut eager);
        for row in &mut incremental.scrollback {
            row.compress();
        }
        incremental.resize(8, 31);
        eager.reflow(31, 8);
        assert!(incremental.history_reflow_pending());
        incremental.reflow_history_batch();
        incremental.feed(b"new output during reflow\r\n");
        eager.feed(b"new output during reflow\r\n");
        incremental.finish_history_reflow();
        compare(&incremental, &eager);
    }

    #[test]
    fn consecutive_resizes_do_not_drop_unprocessed_history() {
        let mut incremental = Terminal::new(8, 80, 10000);
        let mut eager = Terminal::new(8, 80, 10000);
        populate(&mut incremental);
        populate(&mut eager);
        for width in [31, 53, 19, 80] {
            incremental.resize(8, width);
            eager.reflow(width, 8);
            incremental.reflow_history_batch();
        }
        incremental.finish_history_reflow();
        compare(&incremental, &eager);
        incremental.set_scrollback_limit(0);
        assert!(!incremental.history_reflow_pending());
        assert_eq!(incremental.scrollback_len(), 0);
    }

    #[test]
    fn search_and_links_cross_soft_wraps_but_not_hard_newlines() {
        let mut t = Terminal::new(5, 8, 100);
        t.feed(b"abcHELLOworld");
        t.begin_search();
        t.search_append("HELLOw");
        assert!(t.is_search_match(0, 3));
        assert!(t.is_active_search_match(1, 0));
        assert!(!t.is_search_match(1, 1));
        t.end_search();
        let mut t = Terminal::new(5, 8, 100);
        t.feed(b"https://example.org");
        assert_eq!(t.link_at(1, 3).as_deref(), Some("https://example.org"));
        let mut t = Terminal::new(5, 8, 100);
        t.feed(b"abc\r\ndef");
        t.begin_search();
        t.search_append("abcdef");
        assert!(t.search.as_ref().unwrap().matches.is_empty());
    }

    #[test]
    fn copy_notice_expires_even_while_selection_is_active() {
        let mut t = Terminal::new(5, 8, 100);
        t.begin_selection(0, 0);
        t.note_copy();
        assert!(t.copy_notice_active());
        t.copy_notice = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        assert!(t.maintain_history());
        assert!(!t.copy_notice_active());
    }
    #[test]
    fn history_maintenance_advances_batches_and_clear_discards_pending_work() {
        let mut t = Terminal::new(8, 80, 10000);
        populate(&mut t);
        t.resize(8, 31);
        let before = t.pending_reflow;
        assert!(before > 128);
        assert!(t.maintain_history());
        assert!(t.pending_reflow > 0 && t.pending_reflow < before);
        t.feed(b"\x1b[3J");
        assert_eq!(t.scrollback_len(), 0);
        assert!(!t.history_reflow_pending());
        assert!(!t.maintain_history());
    }

    #[test]
    fn shrinking_history_limit_while_reflowing_remains_consistent() {
        let mut t = Terminal::new(8, 80, 10000);
        populate(&mut t);
        t.resize(8, 31);
        t.set_scrollback_limit(250);
        t.finish_history_reflow();
        assert!(t.scrollback_len() <= 250);
        assert_eq!(t.scrollback.len(), t.scrollback_wrapped.len());
        assert_eq!(t.scrollback.len(), t.scrollback_line_modes.len());
        t.scroll_by(200);
        for row in 0..t.rows {
            for col in 0..t.columns {
                let _ = t.cell(row, col);
            }
        }
    }
}

#[cfg(test)]
mod selection_input_tests {
    use super::Terminal;

    #[test]
    fn rectangular_selection_preserves_columns_in_both_drag_directions() {
        let mut t = Terminal::new(4, 8, 100);
        t.feed(b"abcdefgh\r\n12345678\r\nABCDEFGH");
        for (start, end) in [((0, 2), (2, 4)), ((2, 4), (0, 2)), ((0, 4), (2, 2))] {
            t.begin_rectangular_selection(start.0, start.1);
            t.extend_selection(end.0, end.1);
            assert_eq!(t.selected_text().as_deref(), Some("cde\n345\nCDE"));
            assert!(t.is_selected(1, 3));
            assert!(!t.is_selected(1, 1));
            assert!(!t.is_selected(3, 3));
        }
        t.begin_selection(0, 2);
        t.extend_selection(1, 4);
        assert_eq!(t.selected_text().as_deref(), Some("cdefgh\n12345"));
    }

    #[test]
    fn copying_joins_soft_wraps_and_keeps_real_newlines() {
        let mut t = Terminal::new(5, 8, 100);
        t.feed(b"abcdef  ghij\r\nNEXT");
        t.begin_selection(0, 0);
        t.extend_selection(2, 3);
        assert_eq!(t.selected_text().as_deref(), Some("abcdef  ghij\nNEXT"));
        t.begin_rectangular_selection(0, 0);
        t.extend_selection(1, 3);
        assert_eq!(t.selected_text().as_deref(), Some("abcd\nghij"));
    }

    #[test]
    fn pasted_text_normalizes_newlines_inside_bracketed_paste_but_raw_paths_stay_raw() {
        let mut t = Terminal::new(5, 8, 100);
        assert_eq!(t.paste_bytes("a\r\nb\nc\rd"), b"a\rb\rc\rd");
        t.feed(b"\x1b[?2004h");
        assert_eq!(t.paste_bytes("a\r\nb\n"), b"\x1b[200~a\rb\r\x1b[201~");
        assert_eq!(
            t.paste_raw_bytes(b"path\nname"),
            b"\x1b[200~path\nname\x1b[201~"
        );
    }

    #[test]
    fn history_endpoints_clear_selection_and_leave_alternate_screen_alone() {
        let mut t = Terminal::new(3, 8, 100);
        t.feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive");
        t.begin_selection(0, 0);
        t.extend_selection(0, 2);
        t.set_scrollback_offset(usize::MAX);
        assert_eq!(t.scrollback_offset(), t.scrollback_len());
        assert_eq!(t.selected_text(), None);
        t.set_scrollback_offset(0);
        assert_eq!(t.scrollback_offset(), 0);
        t.feed(b"\x1b[?1049h");
        t.set_scrollback_offset(usize::MAX);
        assert_eq!(t.scrollback_offset(), 0);
    }
}
