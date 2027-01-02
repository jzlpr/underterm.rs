# Changelog

## 0.12.0

### Added

- Add runtime font zoom with Ctrl+Plus/Equals, Ctrl+Minus, and Ctrl+0, keeping window dimensions fixed and syncing the PTY grid.
- Add Alt+drag rectangular selection with consistent highlighting, preserved column spacing, and Shift override for application mouse tracking.
- Join soft-wrapped rows when copying ordinary selections while preserving explicit newlines and rectangular row boundaries.
- Add Ctrl+Shift+Home/End navigation to the oldest retained history and live output.
- Normalize clipboard text line endings from CRLF/LF to CR while preserving bracketed-paste framing and raw dropped paths.

## 0.11.0

### Added

- Compress cold scrollback rows losslessly using character arrays and attribute runs, with lazy cell decoding and background cache reclamation. Keep unpacked rows when compression would increase storage.
- Reflow the screen and about 1,500 recent history rows immediately on resize, then process older rows in background batches targeting 128 rows and respecting logical-line boundaries. Navigation, selection, and search finish pending work before using row positions. Preserve DEC line modes, attributes, and prompt marks, including across consecutive resizes.
- Detect plain HTTP, HTTPS, and mailto links across soft-wrapped rows.
- Match and highlight search queries across soft-wrapped rows while preserving explicit newline boundaries and smart case matching.
- Display a two-second confirmation after successful selection or keyboard clipboard copies.

## 0.10.0

### Added

- Detect plain HTTP, HTTPS, and mailto addresses on visible rows for Ctrl+click; explicit OSC 8 links take priority. Wrapped address detection remains unsupported.
- Enable system IME and accept committed text in the shell, search, and SRM local echo. Inline preedit rendering remains unsupported.
- Increase default scrollback to 100,000 rows, matching the original default capacity. Compression and incremental reflow remain future work.
- Add an underterm-rs-256color terminfo entry based on the existing xterm-256color baseline, with runtime fallback when unavailable and terminal program/version identification.
- Add local release installation with a desktop entry, terminfo, and example configuration while preserving existing user configuration.

## 0.9.0

### Added

- Implemented local echo for ANSI Send/Receive Mode (`CSI 12 l`) for printable key input, Enter, Backspace, Tab, and pasted text.
- Connected DECLL Num Lock, Caps Lock, and Scroll Lock state to named physical XKB indicators on X11.
- Added DECIC/DECDC column insertion and deletion across the active vertical scrolling region.
- Added ECMA-48 horizontal left and right scrolling (`CSI Pn SP @` / `CSI Pn SP A`).
- Added DECSACE stream and rectangular attribute extents for DECCARA/DECRARA, including DECRQSS reporting.

## 0.8.0

### Added

- Added ANSI Keyboard Action Mode (`CSI 2 h/l`) to suppress or resume keyboard input to the PTY.
- Added ANSI Send/Receive Mode (`CSI 12 h/l`) state tracking and DECRQM status replies.
- Added standard ANSI DECRQM replies for Keyboard Action Mode and Send/Receive Mode.
- Added DECREQTPARM replies for the terminal's fixed serial parameter profile.
- Added DECLL state for Num Lock, Caps Lock, and Scroll Lock indicators.

## 0.7.0

### Added

- Added DECSCL conformance-level selection and its DECRQSS status response for 7-bit/8-bit C1 output mode.

## 0.6.0

### Added

- Added ISO 2022 national replacement character sets for Dutch, Finnish, French, French Canadian, German, Italian, Norwegian/Danish, Portuguese, Spanish, Swedish, and Swiss.

## 0.5.0

### Added

- Added ISO 2022 right locking shifts and switching between single-byte and UTF-8 input.

### Fixed

- Preserved DEC line attributes during width reflow on the main screen and in scrollback.

## 0.4.0

### Added

- Added G2/G3 charset designation, locking shifts, and single shifts.
- Added raw 8-bit C1 control input and S7C1T/S8C1T response encoding.
- Added DEC double-height and double-width line attributes (`ESC # 3`–`6`).

## 0.3.0

### Added

- Added Kitty keyboard protocol mode push/pop and flag queries.
- Added Kitty keyboard escape disambiguation for Escape and modified printable keys.
- Added distinct Kitty keyboard codes for numeric keypad keys.
- Added Kitty keyboard repeat and release event reporting for disambiguated keys.
- Added Kitty keyboard reporting for printable key codes and associated text code points.
- Limited Kitty keyboard negotiation to the enhancement flags implemented by this port.
- Added ISO 2022 ASCII, UK, and DEC Special Graphics designation and SI/SO switching.
- Added a primary device-attributes reply to DECID (`ESC Z`).
- Added save and restore of supported DEC private modes.
- Added xterm icon-label and window-title reports.
- Added xterm `modifyOtherKeys` modes and key encoding for modified characters and control keys.
- Accepted `font_family` as an alias for the documented `font-family` config setting.

## 0.2.0

### Added

- Added SGR framed (`51`) and encircled (`52`) text, reset by `54`.
- Added SGR underline colors with indexed/RGB `58` and reset `59`.
- Added DECST8C to restore default eight-column tab stops.
- Added program-controlled window resizing with `CSI 8;rows;columns t`.
- Added BEL (`\x07`) notifications through the window manager.
- Added xterm function-key input sequences for F1 through F12.
- Added xterm modified arrow and navigation key sequences for Shift, Alt, and Ctrl.
- Added ESC-prefix input for Alt-modified printable characters.
- Added application-cursor sequences for Home and End keys.
- Added DEC cursor save/restore mode `CSI ?1048 h` / `CSI ?1048 l`.
- Added DEC cursor blink mode `CSI ?12 h` / `CSI ?12 l` and DECRQM reporting.
- Added DEC reverse-wrap mode `CSI ?45 h` / `CSI ?45 l`.
- Added UTF-8 extended mouse coordinates through DEC mode `?1005`.
- Added urxvt decimal CSI mouse reports through DEC mode `?1015`.
- Added SGR pixel-coordinate mouse reports through DEC mode `?1016`.
- Added xterm modifier encoding for Shift, Alt, and Ctrl with F1–F24.
- Added Shift+Tab input using the `CSI Z` back-tab sequence.
- Added xterm Ctrl-function input sequences for F25 through F35.
- Added DEC application keypad mode `CSI ?66 h` / `CSI ?66 l` with DECRQM status.
- Added DECRQM status replies for ANSI insert and newline modes.
- Added DEC left/right margin mode and DECSLRM horizontal margin setting.
- Made output wrap and pending-wrap behavior respect the active horizontal margins.
- Applied horizontal margins to tab, carriage return, line feed, reverse-wrap, and cursor restoration.
- Added OSC 9 notification requests for window-manager attention.
- Added DECRQSS reporting of current SGR attributes.
- Added DECRQSS reports for vertical and horizontal margins.
- Added DECRQSS reports for DECSCUSR cursor style and DECSCA protection state.
- Added colon-form indexed and RGB SGR colors for foreground, background, and underline.
- Added SGR colon underline styles for single, double, curly, dotted, and dashed lines.
- Added DECFRA rectangular area fill.
- Added DECERA rectangular area erase.
- Added DECSERA selective rectangular erase for unprotected cells.
- Added DECCRA copying of rectangular screen regions.
- Added DECCARA rectangular SGR attribute changes.
- Added DECRARA rectangular attribute reversal.
- Added XTPUSHSGR and XTPOPSGR full-style stack operations.
- Added `CSI 13 t` window-position reports.
- Added OSC 52 base64 clipboard writes from terminal applications.
- Added OSC 52 clipboard read replies with base64 encoded text.
- Added pixel-size window requests with `CSI 4;height;width t`.
- Added window-state (`CSI 11 t`) and screen-size (`CSI 19 t`) reports.
- Added DECCOLM 80/132-column switching gated by DEC mode `?40`.
- Added X10 mouse tracking mode `CSI ?9 h` / `CSI ?9 l` for button-press reports.
- Added xterm alternate-scroll mode `CSI ?1007 h` / `CSI ?1007 l` for alternate-screen wheel input.
- Added xterm function-key input sequences for F13 through F24.
- Added DEC backarrow mode to choose BS or DEL for Backspace.
- Added a secondary device-attributes response for `CSI > c` queries.
- Added tertiary device-attributes (`CSI = c`) with a zeroed DECRPTUI report.
- Added `CSI 18 t` terminal grid-size reports.
- Added `CSI 14 t` and `CSI 16 t` pixel geometry reports.
- Added ANSI newline mode (`CSI 20 h` / `CSI 20 l`).
- Made CSI insert/delete-line operations respect active scroll margins.
- Added blinking text with SGR `5`/`6` and reset `25`.
- Added blinking and steady DECSCUSR cursor styles, including reset to configured defaults.
- Added DECSCA protection and selective erase for protected text.
- Added `CSI 3 J` to clear scrollback while preserving the visible screen.
- Added RIS (`ESC c`) to reset terminal state and clear screen history.
- Preserved cursor SGR colors and text attributes across alternate-screen switches.
- Added OSC 22/23 push and pop support for window titles.
- Added ANSI insert mode (`CSI 4 h` / `CSI 4 l`).
- Added CSI horizontal and vertical relative cursor positioning.
- Added SGR attribute preservation to cursor save/restore sequences.
- Added DECALN screen alignment test (`ESC # 8`).
- Added DECSTR soft reset (`CSI ! p`) while preserving screen contents.
- Added DECRQM reports for supported DEC modes.
- Added live configuration for monospace font family, terminal foreground/background, and cursor color, plus Bash and Zsh colored prompt examples in the README.
- Added a Linux terminal window with CPU-rendered text, a PTY-backed shell, and automatic PTY resizing on Wayland and X11.
- Added cursor movement, alternate-screen handling, title updates, cursor visibility, SGR colors (including indexed and true color), bold, italic, underline, inverse, faint, conceal, and strikethrough text.
- Added default and custom horizontal tab stops, including terminal sequences to set and clear them.
- Added SGR overline styling (`53` to enable and `55` to disable).
- Added DEC reverse video mode (`CSI ?5h` / `CSI ?5l`).
- Added DECKPAM and DECKPNM application keypad modes with numeric keypad sequences.
- Added DEC automatic line wrapping mode (`CSI ?7h` / `CSI ?7l`).
- Added CSI REP to repeat the previous printed character.
- Added CSI CHT/CBT movement between horizontal tab stops.
- Added SGR double underline (`21`, disabled with `24`).
- Added DEC scroll margins and origin mode for full-screen terminal applications.
- Added CSI character and row insertion, deletion, erasure, scrolling, device status replies, cursor-position reports, and DECSCUSR cursor shapes.
- Added DEC application cursor keys, mouse tracking and focus reports, bracketed paste, and synchronized output with a recovery timeout.
- Added configurable scrollback, mouse-wheel and keyboard navigation, a draggable scrollbar, and soft-wrap reflow on window resize.
- Added mouse text selection, double-click word selection, triple-click row selection, clipboard copy and paste, middle-click paste, and shell-quoted file drop.
- Added incremental scrollback search, OSC 8 clickable links, and OSC 133 prompt navigation.
- Added startup settings and live reload for font size, window size, scrollback, wheel speed, shell, cursor blinking, cursor shape, and click timing.
- Migrated the window event loop to winit's `ApplicationHandler` API.

