use crate::terminal::CursorShape;
use std::fs;
use std::path::PathBuf;

#[derive(Debug)]
pub struct Settings {
    pub font_size: f32,
    pub font_family: Option<String>,
    pub foreground: u32,
    pub background: u32,
    pub cursor_color: u32,
    pub columns: usize,
    pub rows: usize,
    pub scrollback: usize,
    pub wheel_lines: usize,
    pub shell: Option<String>,
    pub cursor_blink: bool,
    pub cursor_blink_interval_ms: u64,
    pub double_click_time_ms: u64,
    pub cursor_shape: CursorShape,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: 16.0,
            font_family: None,
            foreground: 0xeeeeee,
            background: 0x111318,
            cursor_color: 0xe5c07b,
            columns: 96,
            rows: 36,
            scrollback: 100_000,
            wheel_lines: 3,
            shell: None,
            cursor_blink: false,
            cursor_blink_interval_ms: 500,
            double_click_time_ms: 400,
            cursor_shape: CursorShape::Underline,
        }
    }
}

impl Settings {
    pub fn file_snapshot() -> Option<Vec<u8>> {
        fs::read(config_path()?).ok()
    }

    pub fn load() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                eprintln!("underterm.rs: could not read {}: {error}", path.display());
                return Self::default();
            }
        };

        let mut settings = Self::default();
        for (line_number, source) in content.lines().enumerate() {
            let line = source.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                eprintln!(
                    "underterm.rs: {}:{}: expected `name = value`",
                    path.display(),
                    line_number + 1
                );
                continue;
            };
            let name = name.trim();
            let value = value.trim();
            let valid = match name {
                "font-size" => {
                    parse_number(value, 6.0, 48.0).map(|number| settings.font_size = number)
                }
                "font-family" | "font_family" if !value.is_empty() => {
                    settings.font_family = Some(value.trim_matches(['"', '\'']).to_owned());
                    Some(())
                }
                "font-family" | "font_family" => None,
                "foreground" => parse_color(value).map(|color| settings.foreground = color),
                "background" => parse_color(value).map(|color| settings.background = color),
                "cursor-color" => parse_color(value).map(|color| settings.cursor_color = color),
                "columns" => parse_integer(value, 20, 512).map(|number| settings.columns = number),
                "rows" => parse_integer(value, 5, 200).map(|number| settings.rows = number),
                "scrollback" => {
                    parse_integer(value, 0, 1_000_000).map(|number| settings.scrollback = number)
                }
                "wheel-lines" => {
                    parse_integer(value, 1, 50).map(|number| settings.wheel_lines = number)
                }
                "cursor-blink" => parse_bool(value).map(|enabled| settings.cursor_blink = enabled),
                "cursor-blink-interval" => parse_integer(value, 100, 2000)
                    .map(|milliseconds| settings.cursor_blink_interval_ms = milliseconds as u64),
                "double-click-time" => parse_integer(value, 100, 1000)
                    .map(|milliseconds| settings.double_click_time_ms = milliseconds as u64),
                "cursor-shape" => match value {
                    "block" => {
                        settings.cursor_shape = CursorShape::Block;
                        Some(())
                    }
                    "underline" => {
                        settings.cursor_shape = CursorShape::Underline;
                        Some(())
                    }
                    "bar" => {
                        settings.cursor_shape = CursorShape::Bar;
                        Some(())
                    }
                    _ => None,
                },
                "shell" if !value.is_empty() => {
                    settings.shell = Some(value.to_owned());
                    Some(())
                }
                "shell" => None,
                _ => {
                    eprintln!(
                        "underterm.rs: {}:{}: unknown setting `{name}`",
                        path.display(),
                        line_number + 1
                    );
                    continue;
                }
            }
            .is_some();
            if !valid {
                eprintln!(
                    "underterm.rs: {}:{}: invalid value for `{name}`",
                    path.display(),
                    line_number + 1
                );
            }
        }
        settings
    }
}

fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("UNDERTERM_CONFIG") {
        return Some(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(path).join("underterm/config"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/underterm/config"))
}

fn parse_number(value: &str, minimum: f32, maximum: f32) -> Option<f32> {
    let number = value.parse::<f32>().ok()?;
    (number.is_finite() && (minimum..=maximum).contains(&number)).then_some(number)
}

fn parse_integer(value: &str, minimum: usize, maximum: usize) -> Option<usize> {
    let number = value.parse::<usize>().ok()?;
    (minimum..=maximum).contains(&number).then_some(number)
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_color(value: &str) -> Option<u32> {
    let hex = value.strip_prefix('#').unwrap_or(value);
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}
