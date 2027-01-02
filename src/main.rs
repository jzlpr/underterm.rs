mod config;
mod pty;
mod renderer;
mod terminal;

use anyhow::{Context, Result, anyhow};
use config::Settings;
use pty::ShellPty;
use renderer::Renderer;
use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{os::unix::ffi::OsStrExt, path::Path};
use terminal::Terminal;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Event, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{UserAttentionType, Window, WindowId};
use x11rb::protocol::xkb::{
    BoolCtrl, ConnectionExt as _, ID, IMFlag, IMGroupsWhich, IMModsWhich, LedClass, SetOfGroups,
    VMod,
};
use x11rb::protocol::xproto::{ConnectionExt as _, ModMask};
use x11rb::rust_connection::RustConnection;

fn zoom_font_size(current: f32, configured: f32, key: &str) -> Option<f32> {
    match key {
        "+" | "=" => Some((current + 1.0).clamp(6.0, 48.0)),
        "-" => Some((current - 1.0).clamp(6.0, 48.0)),
        "0" => Some(configured),
        _ => None,
    }
}

const SYNCHRONIZED_OUTPUT_TIMEOUT: Duration = Duration::from_millis(120);

struct KeyboardLedController {
    connection: Option<RustConnection>,
    atoms: [u32; 3],
    last_state: Option<u8>,
}

impl KeyboardLedController {
    fn new() -> Self {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_none() {
            return Self {
                connection: None,
                atoms: [0; 3],
                last_state: None,
            };
        }
        let Ok((connection, _)) = x11rb::connect(None) else {
            return Self {
                connection: None,
                atoms: [0; 3],
                last_state: None,
            };
        };
        let Ok(cookie) = connection.xkb_use_extension(1, 0) else {
            return Self {
                connection: None,
                atoms: [0; 3],
                last_state: None,
            };
        };
        let Ok(reply) = cookie.reply() else {
            return Self {
                connection: None,
                atoms: [0; 3],
                last_state: None,
            };
        };
        if !reply.supported {
            return Self {
                connection: None,
                atoms: [0; 3],
                last_state: None,
            };
        }
        let names = [b"Num Lock".as_slice(), b"Caps Lock", b"Scroll Lock"];
        let mut atoms = [0; 3];
        for (index, name) in names.into_iter().enumerate() {
            let Ok(cookie) = connection.intern_atom(false, name) else {
                return Self {
                    connection: None,
                    atoms: [0; 3],
                    last_state: None,
                };
            };
            let Ok(reply) = cookie.reply() else {
                return Self {
                    connection: None,
                    atoms: [0; 3],
                    last_state: None,
                };
            };
            atoms[index] = reply.atom;
        }
        Self {
            connection: Some(connection),
            atoms,
            last_state: None,
        }
    }

    fn set_state(&mut self, state: u8) {
        if self.last_state == Some(state) {
            return;
        }
        let Some(connection) = &self.connection else {
            return;
        };
        for (index, atom) in self.atoms.iter().copied().enumerate() {
            if atom == 0 {
                continue;
            }
            let Ok(cookie) = connection.xkb_set_named_indicator(
                ID::USE_CORE_KBD.into(),
                LedClass::KBD_FEEDBACK_CLASS,
                ID::USE_CORE_KBD,
                atom,
                true,
                state & (1 << index) != 0,
                false,
                false,
                IMFlag::default(),
                IMGroupsWhich::default(),
                SetOfGroups::default(),
                IMModsWhich::default(),
                ModMask::default(),
                VMod::default(),
                BoolCtrl::default(),
            ) else {
                continue;
            };
            if let Err(error) = cookie.check() {
                eprintln!("underterm.rs: could not set keyboard LED: {error}");
            }
        }
        self.last_state = Some(state);
    }
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(input.len() * 3 / 4);
    let mut accumulator = 0u32;
    let mut bits = 0u8;
    let mut padding = false;
    let mut padding_count = 0usize;
    for &byte in input {
        if byte == b'=' {
            padding = true;
            padding_count += 1;
            continue;
        }
        if padding {
            return None;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((accumulator >> bits) as u8);
        }
    }
    if padding_count > 2 || (padding_count > 0 && input.len() % 4 != 0) {
        return None;
    }
    Some(output)
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied();
        let third = chunk.get(2).copied();
        output.push(TABLE[usize::from(first >> 2)] as char);
        output.push(TABLE[usize::from(((first & 0x03) << 4) | second.unwrap_or(0) >> 4)] as char);
        output.push(match second {
            Some(value) => {
                TABLE[usize::from(((value & 0x0f) << 2) | third.unwrap_or(0) >> 6)] as char
            }
            None => '=',
        });
        output.push(match third {
            Some(value) => TABLE[usize::from(value & 0x3f)] as char,
            None => '=',
        });
    }
    output
}

struct WindowResources {
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    _context: softbuffer::Context<Arc<Window>>,
    window: Arc<Window>,
}

impl WindowResources {
    fn create(event_loop: &ActiveEventLoop, width: u32, height: u32) -> Result<Self> {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("underterm.rs")
                        .with_inner_size(PhysicalSize::new(width, height)),
                )
                .context("create terminal window")?,
        );
        window.set_ime_allowed(true);
        let context = softbuffer::Context::new(window.clone())
            .map_err(|error| anyhow!("create display context: {error:?}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|error| anyhow!("create window surface: {error:?}"))?;
        Ok(Self {
            surface,
            _context: context,
            window,
        })
    }
}

struct CallbackApp<R, E> {
    on_resumed: R,
    on_event: E,
}

impl<R, E> ApplicationHandler for CallbackApp<R, E>
where
    R: FnMut(&ActiveEventLoop),
    E: FnMut(&ActiveEventLoop, Event<()>),
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        (self.on_resumed)(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        (self.on_event)(event_loop, Event::WindowEvent { window_id, event });
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        (self.on_event)(event_loop, Event::AboutToWait);
    }
}

fn main() -> Result<()> {
    let mut settings = Settings::load();
    let event_loop = EventLoop::new().context("create event loop")?;
    let mut renderer = Renderer::new(settings.font_size, settings.font_family.as_deref())
        .context("load a monospace font")?;
    renderer.set_colors(
        settings.foreground,
        settings.background,
        settings.cursor_color,
    );
    let (window_width, window_height) = renderer.window_size(settings.columns, settings.rows);
    let mut terminal = Terminal::new(settings.rows, settings.columns, settings.scrollback);
    let mut keyboard_led_controller = KeyboardLedController::new();
    terminal.set_cursor_shape(settings.cursor_shape);
    terminal.set_pixel_size(window_width, window_height);
    terminal.set_cell_size(renderer.cell_size().0, renderer.cell_size().1);
    let mut shell = ShellPty::spawn(settings.rows, settings.columns, settings.shell.as_deref())
        .context("start shell in a PTY")?;
    let mut wheel_lines = settings.wheel_lines;
    let mut runtime_font_size = settings.font_size;
    let mut modifiers = ModifiersState::default();
    let mut clipboard = arboard::Clipboard::new().ok();
    let mut pointer_position = (0.0, 0.0);
    let mut selecting = false;
    let mut ime_composing = false;
    let mut dragging_scrollbar = false;
    let mut last_click: Option<(Instant, usize, usize, u8)> = None;
    let mut ignore_mouse_release = false;
    let mut pressed_mouse_button = None;
    let mut config_snapshot = Settings::file_snapshot();
    let mut next_history_maintenance = Instant::now();
    let mut next_config_check = Instant::now() + Duration::from_secs(1);
    let mut sync_output_deadline = None;
    let mut next_cursor_blink = settings
        .cursor_blink
        .then(|| Instant::now() + Duration::from_millis(settings.cursor_blink_interval_ms));
    let mut next_text_blink = None;
    let mut pending_terminal_redraw = false;
    let window_resources = Rc::new(RefCell::new(None));
    let resumed_resources = window_resources.clone();
    let startup_error = Rc::new(RefCell::new(None));
    let resumed_error = startup_error.clone();
    let mut app = CallbackApp {
        on_resumed: move |event_loop: &ActiveEventLoop| {
            if resumed_resources.borrow().is_some() {
                return;
            }
            match WindowResources::create(event_loop, window_width, window_height) {
                Ok(resources) => *resumed_resources.borrow_mut() = Some(resources),
                Err(error) => {
                    *resumed_error.borrow_mut() = Some(error);
                    event_loop.exit();
                }
            }
        },
        on_event: move |target: &ActiveEventLoop, event: Event<()>| {
            let mut resources = window_resources.borrow_mut();
            let Some(resources) = resources.as_mut() else {
                return;
            };
            let surface = &mut resources.surface;

            let window = &resources.window;
            let wake_at = [
                Some(next_config_check),
                Some(next_history_maintenance),
                sync_output_deadline,
                next_cursor_blink,
                next_text_blink,
            ]
            .into_iter()
            .flatten()
            .min()
            .expect("the config timer is always scheduled");
            target.set_control_flow(ControlFlow::WaitUntil(wake_at));
            match event {
                Event::WindowEvent { window_id, event } if window_id == window.id() => {
                    match event {
                        WindowEvent::CloseRequested => target.exit(),
                        WindowEvent::Ime(Ime::Preedit(text, _)) => {
                            ime_composing = !text.is_empty();
                        }
                        WindowEvent::Ime(Ime::Disabled) => ime_composing = false,
                        WindowEvent::Ime(Ime::Commit(text)) => {
                            ime_composing = false;
                            if terminal.search_active() {
                                terminal.search_append(&text);
                            } else if !terminal.keyboard_action_mode() {
                                if let Err(error) = shell.write(text.as_bytes()) {
                                    eprintln!("underterm.rs: could not write IME input: {error}");
                                }
                                if !terminal.send_receive_mode() {
                                    terminal.local_echo_text(&text);
                                }
                            }
                            window.request_redraw();
                        }

                        WindowEvent::ModifiersChanged(state) => modifiers = state.state(),
                        WindowEvent::Focused(focused) if terminal.focus_reporting() => {
                            let report: &[u8] = if focused { b"\x1b[I" } else { b"\x1b[O" };
                            if let Err(error) = shell.write(report) {
                                eprintln!("underterm.rs: could not report window focus: {error}");
                            }
                        }
                        WindowEvent::Focused(_) => {}
                        WindowEvent::Resized(size) => {
                            terminal.set_pixel_size(size.width, size.height);
                            let (columns, rows) = renderer.grid_size(size.width, size.height);
                            terminal.resize(rows, columns);
                            let _ = shell.resize(rows, columns);
                            window.request_redraw();
                        }
                        WindowEvent::MouseWheel { delta, .. } => {
                            let delta = match delta {
                                MouseScrollDelta::LineDelta(_, y) => y,
                                MouseScrollDelta::PixelDelta(position) => {
                                    (position.y / 18.0) as f32
                                }
                            };
                            if terminal.alternate_scroll_mode()
                                && terminal.alternate_screen_active()
                            {
                                let count =
                                    (delta.abs() * wheel_lines as f32).round().clamp(1.0, 16.0)
                                        as usize;
                                let sequence: &[u8] =
                                    if delta > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
                                for _ in 0..count {
                                    if let Err(error) = shell.write(sequence) {
                                        eprintln!(
                                            "underterm.rs: could not report alternate-screen scroll: {error}"
                                        );
                                        break;
                                    }
                                }
                            } else if terminal.mouse_tracking_mode() > 0 {
                                let button = if delta > 0.0 { 64 } else { 65 };
                                let (row, column) = renderer.cell_at(
                                    pointer_position.0,
                                    pointer_position.1,
                                    &terminal,
                                );
                                let bytes = mouse_report(
                                    button,
                                    row,
                                    column,
                                    pointer_position.0.max(0.0) as usize,
                                    pointer_position.1.max(0.0) as usize,
                                    modifiers,
                                    false,
                                    terminal.sgr_mouse_mode(),
                                    terminal.utf8_mouse_mode(),
                                    terminal.urxvt_mouse_mode(),
                                    terminal.pixel_mouse_mode(),
                                );
                                if let Err(error) = shell.write(&bytes) {
                                    eprintln!(
                                        "underterm.rs: could not report mouse wheel: {error}"
                                    );
                                }
                            } else {
                                let rows = (delta * wheel_lines as f32).round() as isize;
                                terminal.scroll_by(rows);
                            }
                            window.request_redraw();
                        }
                        WindowEvent::CursorMoved { position, .. } => {
                            pointer_position = (position.x, position.y);
                            if dragging_scrollbar {
                                let size = window.inner_size();
                                if let Some(offset) = renderer.scrollbar_offset_from_y(
                                    position.y,
                                    size.height as usize,
                                    &terminal,
                                ) {
                                    terminal.set_scrollback_offset(offset);
                                }
                                window.request_redraw();
                                return;
                            }
                            let mode = terminal.mouse_tracking_mode();
                            if !selecting
                                && (mode == 3 || (mode == 2 && pressed_mouse_button.is_some()))
                            {
                                let (row, column) =
                                    renderer.cell_at(position.x, position.y, &terminal);
                                let code = pressed_mouse_button.map_or(35, |button| button + 32);
                                let bytes = mouse_report(
                                    code,
                                    row,
                                    column,
                                    position.x.max(0.0) as usize,
                                    position.y.max(0.0) as usize,
                                    modifiers,
                                    false,
                                    terminal.sgr_mouse_mode(),
                                    terminal.utf8_mouse_mode(),
                                    terminal.urxvt_mouse_mode(),
                                    terminal.pixel_mouse_mode(),
                                );
                                if let Err(error) = shell.write(&bytes) {
                                    eprintln!(
                                        "underterm.rs: could not report mouse motion: {error}"
                                    );
                                }
                            } else if selecting {
                                let (row, column) =
                                    renderer.cell_at(position.x, position.y, &terminal);
                                terminal.extend_selection(row, column);
                                window.request_redraw();
                            }
                        }
                        WindowEvent::DroppedFile(path) => {
                            let text = shell_quote_path(&path);
                            if let Err(error) = shell.write(&terminal.paste_raw_bytes(&text)) {
                                eprintln!("underterm.rs: could not insert dropped path: {error}");
                            }
                        }
                        WindowEvent::MouseInput { state, button, .. } => {
                            if state == ElementState::Released && ignore_mouse_release {
                                ignore_mouse_release = false;
                                return;
                            }
                            if state == ElementState::Released && dragging_scrollbar {
                                dragging_scrollbar = false;
                                window.request_redraw();
                                return;
                            }
                            if state == ElementState::Pressed && button == MouseButton::Left {
                                let size = window.inner_size();
                                if let Some(offset) = renderer.scrollbar_offset_at(
                                    pointer_position.0,
                                    pointer_position.1,
                                    size.width as usize,
                                    size.height as usize,
                                    &terminal,
                                ) {
                                    dragging_scrollbar = true;
                                    terminal.set_scrollback_offset(offset);
                                    window.request_redraw();
                                    return;
                                }
                            }
                            let (row, column) =
                                renderer.cell_at(pointer_position.0, pointer_position.1, &terminal);
                            if state == ElementState::Pressed
                                && button == MouseButton::Left
                                && modifiers.control_key()
                            {
                                if let Some(link) = terminal.link_at(row, column) {
                                    if let Err(error) = open::that_detached(link) {
                                        eprintln!("underterm.rs: could not open link: {error}");
                                    }
                                    selecting = false;
                                    ignore_mouse_release = true;
                                    return;
                                }
                            }
                            if terminal.mouse_tracking_mode() > 0
                                && !modifiers.shift_key()
                                && !selecting
                            {
                                if terminal.mouse_tracking_mode() == 4
                                    && state == ElementState::Released
                                {
                                    pressed_mouse_button = None;
                                    selecting = false;
                                    return;
                                }
                                let code = pressed_mouse_button
                                    .unwrap_or_else(|| mouse_button_code(button));
                                let bytes = mouse_report(
                                    code,
                                    row,
                                    column,
                                    pointer_position.0.max(0.0) as usize,
                                    pointer_position.1.max(0.0) as usize,
                                    modifiers,
                                    state == ElementState::Released,
                                    terminal.sgr_mouse_mode(),
                                    terminal.utf8_mouse_mode(),
                                    terminal.urxvt_mouse_mode(),
                                    terminal.pixel_mouse_mode(),
                                );
                                if let Err(error) = shell.write(&bytes) {
                                    eprintln!(
                                        "underterm.rs: could not report mouse button: {error}"
                                    );
                                }
                                if state == ElementState::Pressed {
                                    pressed_mouse_button = Some(mouse_button_code(button));
                                } else {
                                    pressed_mouse_button = None;
                                }
                                selecting = false;
                                return;
                            }
                            if button == MouseButton::Middle {
                                if state == ElementState::Pressed
                                    && let Some(clipboard) = clipboard.as_mut()
                                {
                                    match clipboard.get_text() {
                                        Ok(text) => {
                                            if let Err(error) =
                                                shell.write(&terminal.paste_bytes(&text))
                                            {
                                                eprintln!(
                                                    "underterm.rs: could not paste clipboard: {error}"
                                                );
                                            }
                                        }
                                        Err(error) => eprintln!(
                                            "underterm.rs: could not read clipboard: {error}"
                                        ),
                                    }
                                }
                                return;
                            }
                            if button != MouseButton::Left {
                                return;
                            }
                            match state {
                                ElementState::Pressed => {
                                    let now = Instant::now();
                                    let click_count = match last_click {
                                        Some((previous, previous_row, previous_column, count))
                                            if previous_row == row
                                                && previous_column == column
                                                && now.duration_since(previous)
                                                    <= Duration::from_millis(
                                                        settings.double_click_time_ms,
                                                    ) =>
                                        {
                                            count % 3 + 1
                                        }
                                        _ => 1,
                                    };
                                    last_click = Some((now, row, column, click_count));
                                    match if modifiers.alt_key() { 1 } else { click_count } {
                                        1 => {
                                            if modifiers.alt_key() {
                                                terminal.begin_rectangular_selection(row, column);
                                            } else {
                                                terminal.begin_selection(row, column);
                                            }
                                            selecting = true;
                                        }
                                        2 => {
                                            terminal.select_word(row, column);
                                            selecting = false;
                                        }
                                        _ => {
                                            terminal.select_line(row);
                                            selecting = false;
                                        }
                                    }
                                }
                                ElementState::Released => {
                                    selecting = false;
                                    if let (Some(clipboard), Some(text)) =
                                        (clipboard.as_mut(), terminal.selected_text())
                                    {
                                        if let Err(error) = clipboard.set_text(text).map(|()| {
                                            terminal.note_copy();
                                            window.request_redraw();
                                        }) {
                                            eprintln!(
                                                "underterm.rs: could not copy selection: {error}"
                                            );
                                        }
                                    }
                                }
                            }
                            window.request_redraw();
                        }
                        WindowEvent::KeyboardInput { .. } if ime_composing => {}
                        WindowEvent::KeyboardInput { event, .. }
                            if event.state == ElementState::Released
                                && !terminal.keyboard_action_mode()
                                && terminal.kitty_keyboard_flags() & 2 != 0
                                && terminal.kitty_keyboard_flags() & 9 != 0 =>
                        {
                            if let Some(bytes) = kitty_release_bytes(
                                &event.logical_key,
                                event.physical_key,
                                modifiers,
                                terminal.kitty_keyboard_flags(),
                            ) && let Err(error) = shell.write(&bytes)
                            {
                                eprintln!(
                                    "underterm.rs: could not write key release to PTY: {error}"
                                );
                            }
                        }
                        WindowEvent::KeyboardInput { event, .. }
                            if event.state == ElementState::Pressed =>
                        {
                            if terminal.search_active() {
                                match &event.logical_key {
                                    Key::Named(NamedKey::Escape) => terminal.end_search(),
                                    Key::Named(NamedKey::Enter) => {
                                        terminal.search_next(!modifiers.shift_key());
                                    }
                                    Key::Named(NamedKey::Backspace) => terminal.search_backspace(),
                                    Key::Named(NamedKey::ArrowUp) => terminal.search_next(true),
                                    Key::Named(NamedKey::ArrowDown) => terminal.search_next(false),
                                    _ if !modifiers.control_key() && !modifiers.super_key() => {
                                        if let Some(text) = event.text.as_deref() {
                                            terminal.search_append(text);
                                        }
                                    }
                                    _ => {}
                                }
                                window.request_redraw();
                                return;
                            }
                            if modifiers.control_key()
                                && !modifiers.alt_key()
                                && !modifiers.super_key()
                            {
                                if modifiers.shift_key() {
                                    let offset = match &event.logical_key {
                                        Key::Named(NamedKey::Home) => Some(usize::MAX),
                                        Key::Named(NamedKey::End) => Some(0),
                                        _ => None,
                                    };
                                    if let Some(offset) = offset {
                                        terminal.set_scrollback_offset(offset);
                                        window.request_redraw();
                                        return;
                                    }
                                }
                                if let Key::Character(key) = &event.logical_key {
                                    if let Some(size) =
                                        zoom_font_size(runtime_font_size, settings.font_size, key)
                                    {
                                        runtime_font_size = size;
                                        renderer.set_font_size(size);
                                        let dimensions = window.inner_size();
                                        let (columns, rows) =
                                            renderer.grid_size(dimensions.width, dimensions.height);
                                        terminal.resize(rows, columns);
                                        if let Err(error) = shell.resize(rows, columns) {
                                            eprintln!(
                                                "underterm.rs: could not resize PTY after zoom: {error}"
                                            );
                                        }
                                        window.request_redraw();
                                        return;
                                    }
                                }
                            }
                            if modifiers.shift_key() {
                                let page = terminal.rows().saturating_sub(1).max(1) as isize;
                                match &event.logical_key {
                                    Key::Named(NamedKey::PageUp) => {
                                        terminal.scroll_by(page);
                                        window.request_redraw();
                                        return;
                                    }
                                    Key::Named(NamedKey::PageDown) => {
                                        terminal.scroll_by(-page);
                                        window.request_redraw();
                                        return;
                                    }
                                    _ => {}
                                }
                            }
                            let shortcut = if modifiers.control_key() && modifiers.shift_key() {
                                match &event.logical_key {
                                    Key::Named(NamedKey::ArrowUp) => {
                                        terminal.jump_prompt(true);
                                        window.request_redraw();
                                        true
                                    }
                                    Key::Named(NamedKey::ArrowDown) => {
                                        terminal.jump_prompt(false);
                                        window.request_redraw();
                                        true
                                    }
                                    Key::Character(character)
                                        if character.eq_ignore_ascii_case("c") =>
                                    {
                                        if let (Some(clipboard), Some(text)) =
                                            (clipboard.as_mut(), terminal.selected_text())
                                        {
                                            if let Err(error) = clipboard.set_text(text).map(|()| {
                                                terminal.note_copy();
                                                window.request_redraw();
                                            }) {
                                                eprintln!(
                                                    "underterm.rs: could not copy selection: {error}"
                                                );
                                            }
                                        }
                                        true
                                    }
                                    Key::Character(character)
                                        if character.eq_ignore_ascii_case("v") =>
                                    {
                                        if !terminal.keyboard_action_mode()
                                            && let Some(clipboard) = clipboard.as_mut()
                                        {
                                            match clipboard.get_text() {
                                                Ok(text) => {
                                                    if !terminal.send_receive_mode() {
                                                        terminal.local_echo_text(&text);
                                                        window.request_redraw();
                                                    }
                                                    if let Err(error) =
                                                        shell.write(&terminal.paste_bytes(&text))
                                                    {
                                                        eprintln!(
                                                            "underterm.rs: could not paste clipboard: {error}"
                                                        );
                                                    }
                                                }
                                                Err(error) => eprintln!(
                                                    "underterm.rs: could not read clipboard: {error}"
                                                ),
                                            }
                                        }
                                        true
                                    }
                                    Key::Character(character)
                                        if character.eq_ignore_ascii_case("f") =>
                                    {
                                        terminal.begin_search();
                                        window.request_redraw();
                                        true
                                    }
                                    _ => false,
                                }
                            } else {
                                false
                            };
                            if !shortcut
                                && !terminal.keyboard_action_mode()
                                && let Some(bytes) = key_bytes(
                                    &event.logical_key,
                                    event.text.as_deref(),
                                    modifiers,
                                    terminal.application_cursor_keys(),
                                    event.physical_key,
                                    terminal.application_keypad(),
                                    terminal.backarrow_sends_bs(),
                                    terminal.kitty_keyboard_flags(),
                                    terminal.modify_other_keys_level(),
                                    (event.repeat && terminal.kitty_keyboard_flags() & 2 != 0)
                                        .then_some(2),
                                )
                            {
                                if let Err(error) = shell.write(&bytes) {
                                    eprintln!("underterm.rs: could not write to PTY: {error}");
                                }
                                if !terminal.send_receive_mode() {
                                    match &event.logical_key {
                                        Key::Named(NamedKey::Enter) => {
                                            terminal.local_echo_text("\n");
                                            window.request_redraw();
                                        }
                                        Key::Named(NamedKey::Backspace) => {
                                            terminal.local_echo_text("\x08");
                                            window.request_redraw();
                                        }
                                        Key::Named(NamedKey::Tab) => {
                                            terminal.local_echo_text("\t");
                                            window.request_redraw();
                                        }
                                        _ if !modifiers.control_key()
                                            && !modifiers.alt_key()
                                            && !modifiers.super_key() =>
                                        {
                                            if let Some(text) = event.text.as_deref() {
                                                terminal.local_echo_text(text);
                                                window.request_redraw();
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        WindowEvent::RedrawRequested => {
                            let (row, column) = terminal.cursor();
                            let (cell_width, cell_height) = renderer.cell_size();
                            let (padding_x, padding_y) = renderer.window_size(0, 0);
                            window.set_ime_cursor_area(
                                PhysicalPosition::new(
                                    (column * cell_width + padding_x as usize / 2) as i32,
                                    (row * cell_height + padding_y as usize / 2) as i32,
                                ),
                                PhysicalSize::new(cell_width as u32, cell_height as u32),
                            );
                            if terminal.synchronized_output() {
                                return;
                            }
                            let size = window.inner_size();
                            if size.width == 0 || size.height == 0 {
                                return;
                            }
                            if surface
                                .resize(
                                    NonZeroU32::new(size.width).unwrap(),
                                    NonZeroU32::new(size.height).unwrap(),
                                )
                                .is_err()
                            {
                                target.exit();
                                return;
                            }
                            let mut buffer = match surface.buffer_mut() {
                                Ok(buffer) => buffer,
                                Err(error) => {
                                    eprintln!(
                                        "underterm.rs: could not get window buffer: {error:?}"
                                    );
                                    target.exit();
                                    return;
                                }
                            };
                            renderer.draw(
                                &mut buffer,
                                size.width as usize,
                                size.height as usize,
                                &terminal,
                            );
                            if buffer.present().is_err() {
                                target.exit();
                            }
                        }
                        _ => {}
                    }
                }
                Event::AboutToWait => {
                    let now = Instant::now();
                    if now >= next_history_maintenance {
                        if terminal.maintain_history() {
                            window.request_redraw();
                        }
                        next_history_maintenance = now
                            + Duration::from_millis(if terminal.history_reflow_pending() {
                                16
                            } else {
                                250
                            });
                    }
                    if now >= next_config_check {
                        next_config_check = now + Duration::from_secs(1);
                        let current_snapshot = Settings::file_snapshot();
                        if current_snapshot != config_snapshot {
                            config_snapshot = current_snapshot;
                            let updated = Settings::load();
                            let font_size_changed = updated.font_size != settings.font_size;
                            let font_family_changed = updated.font_family != settings.font_family;
                            let font_changed = font_size_changed || font_family_changed;
                            let size_changed = updated.columns != settings.columns
                                || updated.rows != settings.rows;
                            let colors_changed = updated.foreground != settings.foreground
                                || updated.background != settings.background
                                || updated.cursor_color != settings.cursor_color;
                            settings = updated;
                            wheel_lines = settings.wheel_lines;
                            terminal.set_scrollback_limit(settings.scrollback);
                            terminal.set_cursor_shape(settings.cursor_shape);
                            terminal.set_cursor_blink_phase(true);
                            next_cursor_blink = terminal
                                .cursor_blink_override()
                                .unwrap_or(settings.cursor_blink)
                                .then(|| {
                                    Instant::now()
                                        + Duration::from_millis(settings.cursor_blink_interval_ms)
                                });
                            if font_family_changed
                                && let Err(error) =
                                    renderer.set_font_family(settings.font_family.as_deref())
                            {
                                eprintln!("underterm.rs: could not change font family: {error}");
                            }
                            if font_size_changed {
                                runtime_font_size = settings.font_size;
                                renderer.set_font_size(runtime_font_size);
                            }
                            if colors_changed {
                                renderer.set_colors(
                                    settings.foreground,
                                    settings.background,
                                    settings.cursor_color,
                                );
                            }
                            if font_changed || size_changed {
                                terminal
                                    .set_cell_size(renderer.cell_size().0, renderer.cell_size().1);
                                let (width, height) =
                                    renderer.window_size(settings.columns, settings.rows);
                                let _ = window.request_inner_size(PhysicalSize::new(width, height));
                            }
                            window.request_redraw();
                        }
                    }
                    let mut changed = false;
                    while let Some(bytes) = shell.try_read() {
                        terminal.feed(&bytes);
                        changed = true;
                    }
                    if terminal.keyboard_leds_set() {
                        keyboard_led_controller.set_state(terminal.keyboard_leds());
                    }
                    for encoded in terminal.drain_clipboard_set_requests() {
                        if let Some(bytes) = decode_base64(&encoded)
                            && let Some(clipboard) = clipboard.as_mut()
                            && let Err(error) =
                                clipboard.set_text(String::from_utf8_lossy(&bytes).into_owned())
                        {
                            eprintln!("underterm.rs: could not set clipboard: {error}");
                        }
                    }
                    for selection in terminal.drain_clipboard_query_requests() {
                        let text = clipboard
                            .as_mut()
                            .and_then(|clipboard| match clipboard.get_text() {
                                Ok(text) => Some(text),
                                Err(error) => {
                                    eprintln!("underterm.rs: could not read clipboard: {error}");
                                    None
                                }
                            })
                            .unwrap_or_default();
                        let selection = String::from_utf8_lossy(&selection);
                        let response = format!(
                            "\x1b]52;{selection};{}\x1b\\",
                            encode_base64(text.as_bytes())
                        );
                        if let Err(error) =
                            shell.write(&terminal.encode_response(response.as_bytes()))
                        {
                            eprintln!("underterm.rs: could not answer clipboard query: {error}");
                        }
                    }
                    if terminal.take_bell() {
                        window.request_user_attention(Some(UserAttentionType::Informational));
                    }
                    if let Some((rows, columns)) = terminal.take_window_resize_request() {
                        let (width, height) = renderer.window_size(columns, rows);
                        let _ = window.request_inner_size(PhysicalSize::new(width, height));
                    }
                    if let Some((width, height)) = terminal.take_pixel_window_resize_request() {
                        let _ = window.request_inner_size(PhysicalSize::new(width, height));
                    }
                    if terminal.take_window_position_report_request()
                        && let Ok(position) = window.outer_position()
                    {
                        let response =
                            format!("\x1b[3;{};{}t", position.x as u16, position.y as u16);
                        if let Err(error) =
                            shell.write(&terminal.encode_response(response.as_bytes()))
                        {
                            eprintln!("underterm.rs: could not report window position: {error}");
                        }
                    }
                    for response in terminal.drain_responses() {
                        if let Err(error) = shell.write(&response) {
                            eprintln!("underterm.rs: could not answer terminal query: {error}");
                        }
                    }
                    if changed {
                        if let Some(title) = &terminal.title {
                            window.set_title(title);
                        }
                        pending_terminal_redraw = true;
                    }
                    let now = Instant::now();
                    if terminal.synchronized_output() {
                        let deadline =
                            sync_output_deadline.get_or_insert(now + SYNCHRONIZED_OUTPUT_TIMEOUT);
                        if now >= *deadline {
                            terminal.end_synchronized_output();
                            sync_output_deadline = None;
                        }
                    } else {
                        sync_output_deadline = None;
                    }
                    let cursor_blink_enabled = terminal
                        .cursor_blink_override()
                        .unwrap_or(settings.cursor_blink);
                    if !cursor_blink_enabled {
                        terminal.set_cursor_blink_phase(true);
                        next_cursor_blink = None;
                    } else if terminal.synchronized_output() {
                        if next_cursor_blink.is_some_and(|deadline| now >= deadline) {
                            next_cursor_blink = Some(
                                now + Duration::from_millis(settings.cursor_blink_interval_ms),
                            );
                        }
                    } else if next_cursor_blink.is_some_and(|deadline| now >= deadline) {
                        terminal.set_cursor_blink_phase(!terminal.cursor_blink_phase());
                        next_cursor_blink =
                            Some(now + Duration::from_millis(settings.cursor_blink_interval_ms));
                        window.request_redraw();
                    } else if next_cursor_blink.is_none() {
                        next_cursor_blink =
                            Some(now + Duration::from_millis(settings.cursor_blink_interval_ms));
                    }
                    if !terminal.has_blinking_text() {
                        terminal.set_text_blink_phase(true);
                        next_text_blink = None;
                    } else if terminal.synchronized_output() {
                        if next_text_blink.is_some_and(|deadline| now >= deadline) {
                            next_text_blink = Some(
                                now + Duration::from_millis(settings.cursor_blink_interval_ms),
                            );
                        }
                    } else if next_text_blink.is_some_and(|deadline| now >= deadline) {
                        terminal.set_text_blink_phase(!terminal.text_blink_phase());
                        next_text_blink =
                            Some(now + Duration::from_millis(settings.cursor_blink_interval_ms));
                        window.request_redraw();
                    } else if next_text_blink.is_none() {
                        next_text_blink =
                            Some(now + Duration::from_millis(settings.cursor_blink_interval_ms));
                    }
                    if !terminal.synchronized_output() && pending_terminal_redraw {
                        pending_terminal_redraw = false;
                        window.request_redraw();
                    }
                    let wake_at = [
                        Some(next_config_check),
                        Some(next_history_maintenance),
                        sync_output_deadline,
                        next_cursor_blink,
                        next_text_blink,
                    ]
                    .into_iter()
                    .flatten()
                    .min()
                    .expect("the config timer is always scheduled");
                    target.set_control_flow(ControlFlow::WaitUntil(wake_at));
                }
                _ => {}
            }
        },
    };
    event_loop.run_app(&mut app).context("run event loop")?;
    if let Some(error) = startup_error.borrow_mut().take() {
        return Err(error);
    }
    Ok(())
}

fn key_bytes(
    key: &Key,
    text: Option<&str>,
    modifiers: ModifiersState,
    application_cursor_keys: bool,
    physical_key: PhysicalKey,
    application_keypad: bool,
    backarrow_sends_bs: bool,
    kitty_keyboard_flags: u8,
    modify_other_keys_level: u8,
    event_type: Option<u8>,
) -> Option<Vec<u8>> {
    if kitty_keyboard_flags & 8 != 0
        && let Key::Character(character) = key
        && let Some(codepoint) = character.chars().next()
        && !codepoint.is_control()
    {
        let codepoint = codepoint.to_lowercase().next().unwrap_or(codepoint) as u32;
        let modifier = 1
            + u8::from(modifiers.shift_key())
            + 2 * u8::from(modifiers.alt_key())
            + 4 * u8::from(modifiers.control_key())
            + 8 * u8::from(modifiers.super_key());
        let text = if kitty_keyboard_flags & 16 != 0 {
            text.filter(|text| !text.is_empty())
        } else {
            None
        };
        return Some(kitty_text_key_sequence(
            codepoint, modifier, event_type, text,
        ));
    }
    if kitty_keyboard_flags == 0 && modify_other_keys_level > 0 {
        let modified = modifiers.shift_key()
            || modifiers.alt_key()
            || modifiers.control_key()
            || modifiers.super_key();
        let should_encode = modify_other_keys_level >= 2 && modified
            || modify_other_keys_level == 1
                && (modifiers.alt_key()
                    || modifiers.super_key()
                    || modifiers.control_key() && modifiers.shift_key());
        if should_encode {
            let code = match key {
                Key::Character(character) => character
                    .chars()
                    .next()
                    .filter(|character| !character.is_control())
                    .map(|character| character as u32),
                Key::Named(NamedKey::Escape) => Some(27),
                Key::Named(NamedKey::Enter) => Some(13),
                Key::Named(NamedKey::Tab) => Some(9),
                Key::Named(NamedKey::Backspace) => Some(127),
                _ => None,
            };
            if let Some(code) = code {
                let modifier = 1
                    + u8::from(modifiers.shift_key())
                    + 2 * u8::from(modifiers.alt_key())
                    + 4 * u8::from(modifiers.control_key())
                    + 8 * u8::from(modifiers.super_key());
                return Some(format!("\x1b[27;{modifier};{code}~").into_bytes());
            }
        }
    }
    if kitty_keyboard_flags & 1 != 0 {
        let keypad_code = match physical_key {
            PhysicalKey::Code(KeyCode::Numpad0) => Some(57_399),
            PhysicalKey::Code(KeyCode::Numpad1) => Some(57_400),
            PhysicalKey::Code(KeyCode::Numpad2) => Some(57_401),
            PhysicalKey::Code(KeyCode::Numpad3) => Some(57_402),
            PhysicalKey::Code(KeyCode::Numpad4) => Some(57_403),
            PhysicalKey::Code(KeyCode::Numpad5) => Some(57_404),
            PhysicalKey::Code(KeyCode::Numpad6) => Some(57_405),
            PhysicalKey::Code(KeyCode::Numpad7) => Some(57_406),
            PhysicalKey::Code(KeyCode::Numpad8) => Some(57_407),
            PhysicalKey::Code(KeyCode::Numpad9) => Some(57_408),
            PhysicalKey::Code(KeyCode::NumpadDecimal) => Some(57_409),
            PhysicalKey::Code(KeyCode::NumpadDivide) => Some(57_410),
            PhysicalKey::Code(KeyCode::NumpadMultiply) => Some(57_411),
            PhysicalKey::Code(KeyCode::NumpadSubtract) => Some(57_412),
            PhysicalKey::Code(KeyCode::NumpadAdd) => Some(57_413),
            PhysicalKey::Code(KeyCode::NumpadEnter) => Some(57_414),
            PhysicalKey::Code(KeyCode::NumpadEqual) => Some(57_415),
            _ => None,
        };
        if let Some(code) = keypad_code {
            let modifier = 1
                + u8::from(modifiers.shift_key())
                + 2 * u8::from(modifiers.alt_key())
                + 4 * u8::from(modifiers.control_key())
                + 8 * u8::from(modifiers.super_key());
            return Some(kitty_key_sequence(code, modifier, event_type));
        }
    }
    if kitty_keyboard_flags & 1 != 0 {
        if matches!(key, Key::Named(NamedKey::Escape)) {
            return Some(kitty_key_sequence(27, 1, event_type));
        }
        if (modifiers.alt_key() || modifiers.control_key() || modifiers.super_key())
            && let Key::Character(character) = key
            && let Some(codepoint) = character.chars().next()
            && !codepoint.is_control()
        {
            let codepoint = codepoint.to_lowercase().next().unwrap_or(codepoint) as u32;
            let modifier = 1
                + u8::from(modifiers.shift_key())
                + 2 * u8::from(modifiers.alt_key())
                + 4 * u8::from(modifiers.control_key())
                + 8 * u8::from(modifiers.super_key());
            return Some(kitty_key_sequence(codepoint, modifier, event_type));
        }
    }
    if application_keypad {
        let keypad_sequence = match physical_key {
            PhysicalKey::Code(KeyCode::Numpad0) => Some("\x1b[Op"),
            PhysicalKey::Code(KeyCode::Numpad1) => Some("\x1b[Oq"),
            PhysicalKey::Code(KeyCode::Numpad2) => Some("\x1b[Or"),
            PhysicalKey::Code(KeyCode::Numpad3) => Some("\x1b[Os"),
            PhysicalKey::Code(KeyCode::Numpad4) => Some("\x1b[Ot"),
            PhysicalKey::Code(KeyCode::Numpad5) => Some("\x1b[Ou"),
            PhysicalKey::Code(KeyCode::Numpad6) => Some("\x1b[Ov"),
            PhysicalKey::Code(KeyCode::Numpad7) => Some("\x1b[Ow"),
            PhysicalKey::Code(KeyCode::Numpad8) => Some("\x1b[Ox"),
            PhysicalKey::Code(KeyCode::Numpad9) => Some("\x1b[Oy"),
            PhysicalKey::Code(KeyCode::NumpadDecimal) => Some("\x1b[On"),
            PhysicalKey::Code(KeyCode::NumpadDivide) => Some("\x1b[Oo"),
            PhysicalKey::Code(KeyCode::NumpadMultiply) => Some("\x1b[Oj"),
            PhysicalKey::Code(KeyCode::NumpadSubtract) => Some("\x1b[Om"),
            PhysicalKey::Code(KeyCode::NumpadAdd) => Some("\x1b[Ok"),
            PhysicalKey::Code(KeyCode::NumpadEnter) => Some("\x1b[OM"),
            _ => None,
        };
        if let Some(sequence) = keypad_sequence {
            return Some(sequence.as_bytes().to_vec());
        }
    }
    if modifiers.control_key() {
        if let Key::Character(character) = key {
            let mut chars = character.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                let ch = ch.to_ascii_lowercase();
                if ('a'..='z').contains(&ch) {
                    return Some(vec![ch as u8 - b'a' + 1]);
                }
                return match ch {
                    '@' | ' ' => Some(vec![0]),
                    '[' => Some(vec![0x1b]),
                    '\\' => Some(vec![0x1c]),
                    ']' => Some(vec![0x1d]),
                    '^' => Some(vec![0x1e]),
                    '_' => Some(vec![0x1f]),
                    _ => None,
                };
            }
        }
    }

    let modifier_parameter = 1
        + u8::from(modifiers.shift_key())
        + 2 * u8::from(modifiers.alt_key())
        + 4 * u8::from(modifiers.control_key());
    if modifier_parameter > 1 {
        let suffix = match key {
            Key::Named(NamedKey::ArrowUp) => Some("A"),
            Key::Named(NamedKey::ArrowDown) => Some("B"),
            Key::Named(NamedKey::ArrowRight) => Some("C"),
            Key::Named(NamedKey::ArrowLeft) => Some("D"),
            Key::Named(NamedKey::Home) => Some("H"),
            Key::Named(NamedKey::End) => Some("F"),
            _ => None,
        };
        if let Some(suffix) = suffix {
            return Some(format!("\x1b[1;{modifier_parameter}{suffix}").into_bytes());
        }
        let code = match key {
            Key::Named(NamedKey::Insert) => Some(2),
            Key::Named(NamedKey::Delete) => Some(3),
            Key::Named(NamedKey::PageUp) => Some(5),
            Key::Named(NamedKey::PageDown) => Some(6),
            _ => None,
        };
        if let Some(code) = code {
            return Some(format!("\x1b[{code};{modifier_parameter}~").into_bytes());
        }
    }

    let function_key = match key {
        Key::Named(NamedKey::F1) => Some((1, Some('P'), false)),
        Key::Named(NamedKey::F2) => Some((1, Some('Q'), false)),
        Key::Named(NamedKey::F3) => Some((1, Some('R'), false)),
        Key::Named(NamedKey::F4) => Some((1, Some('S'), false)),
        Key::Named(NamedKey::F5) => Some((15, None, false)),
        Key::Named(NamedKey::F6) => Some((17, None, false)),
        Key::Named(NamedKey::F7) => Some((18, None, false)),
        Key::Named(NamedKey::F8) => Some((19, None, false)),
        Key::Named(NamedKey::F9) => Some((20, None, false)),
        Key::Named(NamedKey::F10) => Some((21, None, false)),
        Key::Named(NamedKey::F11) => Some((23, None, false)),
        Key::Named(NamedKey::F12) => Some((24, None, false)),
        Key::Named(NamedKey::F13) => Some((1, Some('P'), true)),
        Key::Named(NamedKey::F14) => Some((1, Some('Q'), true)),
        Key::Named(NamedKey::F15) => Some((1, Some('R'), true)),
        Key::Named(NamedKey::F16) => Some((1, Some('S'), true)),
        Key::Named(NamedKey::F17) => Some((15, None, true)),
        Key::Named(NamedKey::F18) => Some((17, None, true)),
        Key::Named(NamedKey::F19) => Some((18, None, true)),
        Key::Named(NamedKey::F20) => Some((19, None, true)),
        Key::Named(NamedKey::F21) => Some((20, None, true)),
        Key::Named(NamedKey::F22) => Some((21, None, true)),
        Key::Named(NamedKey::F23) => Some((23, None, true)),
        Key::Named(NamedKey::F24) => Some((24, None, true)),
        _ => None,
    };
    if let Some((number, suffix, shifted_function_key)) = function_key
        && (modifier_parameter > 1 || shifted_function_key)
    {
        let modifier = if shifted_function_key {
            2 + 2 * u8::from(modifiers.alt_key()) + 4 * u8::from(modifiers.control_key())
        } else {
            modifier_parameter
        };
        let sequence = if let Some(suffix) = suffix {
            format!("\x1b[{number};{modifier}{suffix}")
        } else {
            format!("\x1b[{number};{modifier}~")
        };
        return Some(sequence.into_bytes());
    }

    let sequence = match key {
        Key::Named(NamedKey::F1) => Some("\x1bOP"),
        Key::Named(NamedKey::F2) => Some("\x1bOQ"),
        Key::Named(NamedKey::F3) => Some("\x1bOR"),
        Key::Named(NamedKey::F4) => Some("\x1bOS"),
        Key::Named(NamedKey::F5) => Some("\x1b[15~"),
        Key::Named(NamedKey::F6) => Some("\x1b[17~"),
        Key::Named(NamedKey::F7) => Some("\x1b[18~"),
        Key::Named(NamedKey::F8) => Some("\x1b[19~"),
        Key::Named(NamedKey::F9) => Some("\x1b[20~"),
        Key::Named(NamedKey::F10) => Some("\x1b[21~"),
        Key::Named(NamedKey::F11) => Some("\x1b[23~"),
        Key::Named(NamedKey::F12) => Some("\x1b[24~"),
        Key::Named(NamedKey::F13) => Some("\x1b[1;2P"),
        Key::Named(NamedKey::F14) => Some("\x1b[1;2Q"),
        Key::Named(NamedKey::F15) => Some("\x1b[1;2R"),
        Key::Named(NamedKey::F16) => Some("\x1b[1;2S"),
        Key::Named(NamedKey::F17) => Some("\x1b[15;2~"),
        Key::Named(NamedKey::F18) => Some("\x1b[17;2~"),
        Key::Named(NamedKey::F19) => Some("\x1b[18;2~"),
        Key::Named(NamedKey::F20) => Some("\x1b[19;2~"),
        Key::Named(NamedKey::F21) => Some("\x1b[20;2~"),
        Key::Named(NamedKey::F22) => Some("\x1b[21;2~"),
        Key::Named(NamedKey::F23) => Some("\x1b[23;2~"),
        Key::Named(NamedKey::F24) => Some("\x1b[24;2~"),
        Key::Named(NamedKey::F25) => Some("\x1b[1;5P"),
        Key::Named(NamedKey::F26) => Some("\x1b[1;5Q"),
        Key::Named(NamedKey::F27) => Some("\x1b[1;5R"),
        Key::Named(NamedKey::F28) => Some("\x1b[1;5S"),
        Key::Named(NamedKey::F29) => Some("\x1b[15;5~"),
        Key::Named(NamedKey::F30) => Some("\x1b[17;5~"),
        Key::Named(NamedKey::F31) => Some("\x1b[18;5~"),
        Key::Named(NamedKey::F32) => Some("\x1b[19;5~"),
        Key::Named(NamedKey::F33) => Some("\x1b[20;5~"),
        Key::Named(NamedKey::F34) => Some("\x1b[21;5~"),
        Key::Named(NamedKey::F35) => Some("\x1b[23;5~"),
        Key::Named(NamedKey::Enter) => Some("\r"),
        Key::Named(NamedKey::Backspace) => Some(if backarrow_sends_bs { "\x08" } else { "\x7f" }),
        Key::Named(NamedKey::Tab) => Some(if modifiers.shift_key() {
            "\x1b[Z"
        } else {
            "\t"
        }),
        Key::Named(NamedKey::Escape) => Some("\x1b"),
        Key::Named(NamedKey::ArrowUp) => Some(if application_cursor_keys {
            "\x1bOA"
        } else {
            "\x1b[A"
        }),
        Key::Named(NamedKey::ArrowDown) => Some(if application_cursor_keys {
            "\x1bOB"
        } else {
            "\x1b[B"
        }),
        Key::Named(NamedKey::ArrowRight) => Some(if application_cursor_keys {
            "\x1bOC"
        } else {
            "\x1b[C"
        }),
        Key::Named(NamedKey::ArrowLeft) => Some(if application_cursor_keys {
            "\x1bOD"
        } else {
            "\x1b[D"
        }),
        Key::Named(NamedKey::Home) => Some(if application_cursor_keys {
            "\x1bOH"
        } else {
            "\x1b[H"
        }),
        Key::Named(NamedKey::End) => Some(if application_cursor_keys {
            "\x1bOF"
        } else {
            "\x1b[F"
        }),
        Key::Named(NamedKey::Delete) => Some("\x1b[3~"),
        Key::Named(NamedKey::Insert) => Some("\x1b[2~"),
        Key::Named(NamedKey::PageUp) => Some("\x1b[5~"),
        Key::Named(NamedKey::PageDown) => Some("\x1b[6~"),
        _ => None,
    };
    if let Some(sequence) = sequence {
        return Some(sequence.as_bytes().to_vec());
    }

    text.filter(|_| !modifiers.control_key() && !modifiers.super_key())
        .map(|text| {
            let mut bytes = Vec::with_capacity(text.len() + usize::from(modifiers.alt_key()));
            if modifiers.alt_key() {
                bytes.push(0x1b);
            }
            bytes.extend_from_slice(text.as_bytes());
            bytes
        })
}

fn kitty_key_sequence(code: u32, modifier: u8, event_type: Option<u8>) -> Vec<u8> {
    match event_type {
        Some(event_type) => format!("\x1b[{code};{modifier}:{event_type}u").into_bytes(),
        None => format!("\x1b[{code};{modifier}u").into_bytes(),
    }
}

fn kitty_text_key_sequence(
    code: u32,
    modifier: u8,
    event_type: Option<u8>,
    text: Option<&str>,
) -> Vec<u8> {
    let mut sequence = match event_type {
        Some(event_type) => format!("\x1b[{code};{modifier}:{event_type}"),
        None => format!("\x1b[{code};{modifier}"),
    };
    if let Some(text) = text {
        let codepoints = text
            .chars()
            .filter(|character| !character.is_control())
            .map(|character| character as u32)
            .map(|codepoint| codepoint.to_string())
            .collect::<Vec<_>>();
        if !codepoints.is_empty() {
            sequence.push(';');
            sequence.push_str(&codepoints.join(":"));
        }
    }
    sequence.push('u');
    sequence.into_bytes()
}

fn kitty_release_bytes(
    key: &Key,
    physical_key: PhysicalKey,
    modifiers: ModifiersState,
    kitty_keyboard_flags: u8,
) -> Option<Vec<u8>> {
    let modifier = 1
        + u8::from(modifiers.shift_key())
        + 2 * u8::from(modifiers.alt_key())
        + 4 * u8::from(modifiers.control_key())
        + 8 * u8::from(modifiers.super_key());
    let code = if matches!(key, Key::Named(NamedKey::Escape)) {
        Some(27)
    } else {
        match physical_key {
            PhysicalKey::Code(KeyCode::Numpad0) => Some(57_399),
            PhysicalKey::Code(KeyCode::Numpad1) => Some(57_400),
            PhysicalKey::Code(KeyCode::Numpad2) => Some(57_401),
            PhysicalKey::Code(KeyCode::Numpad3) => Some(57_402),
            PhysicalKey::Code(KeyCode::Numpad4) => Some(57_403),
            PhysicalKey::Code(KeyCode::Numpad5) => Some(57_404),
            PhysicalKey::Code(KeyCode::Numpad6) => Some(57_405),
            PhysicalKey::Code(KeyCode::Numpad7) => Some(57_406),
            PhysicalKey::Code(KeyCode::Numpad8) => Some(57_407),
            PhysicalKey::Code(KeyCode::Numpad9) => Some(57_408),
            PhysicalKey::Code(KeyCode::NumpadDecimal) => Some(57_409),
            PhysicalKey::Code(KeyCode::NumpadDivide) => Some(57_410),
            PhysicalKey::Code(KeyCode::NumpadMultiply) => Some(57_411),
            PhysicalKey::Code(KeyCode::NumpadSubtract) => Some(57_412),
            PhysicalKey::Code(KeyCode::NumpadAdd) => Some(57_413),
            PhysicalKey::Code(KeyCode::NumpadEnter) => Some(57_414),
            PhysicalKey::Code(KeyCode::NumpadEqual) => Some(57_415),
            _ if kitty_keyboard_flags & 8 != 0
                || modifiers.alt_key()
                || modifiers.control_key()
                || modifiers.super_key() =>
            {
                match key {
                    Key::Character(character) => character.chars().next().map(|codepoint| {
                        codepoint.to_lowercase().next().unwrap_or(codepoint) as u32
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }?;
    Some(kitty_key_sequence(code, modifier, Some(3)))
}

fn shell_quote_path(path: &Path) -> Vec<u8> {
    let mut quoted = vec![b'\''];
    for byte in path.as_os_str().as_bytes() {
        if *byte == b'\'' {
            quoted.extend_from_slice(b"'\\''");
        } else {
            quoted.push(*byte);
        }
    }
    quoted.extend_from_slice(b"' ");
    quoted
}

fn mouse_button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::Back => 8,
        MouseButton::Forward => 9,
        MouseButton::Other(button) => (button as u8).min(31),
    }
}

fn mouse_report(
    button: u8,
    row: usize,
    column: usize,
    pixel_x: usize,
    pixel_y: usize,
    modifiers: ModifiersState,
    release: bool,
    sgr: bool,
    utf8: bool,
    urxvt: bool,
    pixel: bool,
) -> Vec<u8> {
    let mut code = if release && !sgr { 3 } else { button };
    if modifiers.shift_key() {
        code |= 4;
    }
    if modifiers.alt_key() {
        code |= 8;
    }
    if modifiers.control_key() {
        code |= 16;
    }
    if sgr || pixel {
        let terminator = if release { 'm' } else { 'M' };
        let (x, y) = if pixel {
            (pixel_x + 1, pixel_y + 1)
        } else {
            (column + 1, row + 1)
        };
        format!("\x1b[<{code};{x};{y}{terminator}").into_bytes()
    } else if urxvt {
        format!("\x1b[{};{};{}M", code + 32, column + 1, row + 1).into_bytes()
    } else {
        let mut bytes = vec![0x1b, b'[', b'M', code.saturating_add(32)];
        for coordinate in [column, row] {
            let value = coordinate.saturating_add(33);
            if utf8 {
                let character = char::from_u32(value.min(0x10ffff) as u32).unwrap_or('\u{fffd}');
                let mut encoded = [0; 4];
                bytes.extend_from_slice(character.encode_utf8(&mut encoded).as_bytes());
            } else {
                bytes.push(value.min(255) as u8);
            }
        }
        bytes
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::zoom_font_size;
    #[test]
    fn zoom_clamps_and_reset_uses_configured_size() {
        assert_eq!(zoom_font_size(48.0, 16.0, "+"), Some(48.0));
        assert_eq!(zoom_font_size(6.0, 16.0, "-"), Some(6.0));
        assert_eq!(zoom_font_size(22.0, 14.5, "0"), Some(14.5));
        assert_eq!(zoom_font_size(16.0, 16.0, "="), Some(17.0));
        assert_eq!(zoom_font_size(16.0, 16.0, "a"), None);
    }
}
