# underterm.rs

An independent Rust reimplementation of [underterm](https://github.com/tarilka0gg/underterm), a small terminal emulator for Linux. It uses a native window, CPU-side text rendering and a pseudo-terminal for the shell.

This is an incremental Rust port of the C project. The terminal core and everyday desktop features are being added in small, buildable steps; Kitty graphics, ligatures, Android, and some Wayland and X11 integrations remain to be ported.

See [CHANGELOG.md](CHANGELOG.md) for the feature history.

## Current features

- Opens a Wayland or X11 window through `winit`.
- Starts the user's `$SHELL` (or `/bin/sh`) in a PTY and keeps the PTY size in sync with the window.
- Draws text with a selectable installed monospace font using CPU-rendered pixels.
- Lets you configure the default text, background, and cursor colors; SGR colors from terminal programs and shell prompts are also rendered.
- Handles common cursor movement, erase, SGR colors (including indexed and true color), title changes, and cursor visibility.
- Supports OSC 22/23 to push and pop the window title.
- Supports CSI horizontal and vertical relative cursor positioning (`CSI Ps a` / `CSI Ps e`).
- Saves and restores cursor position and SGR text attributes with `ESC 7/8` or `CSI s/u`.
- Supports DECALN (`ESC # 8`) to fill the screen with `E` test characters.
- Supports DECSTR (`CSI ! p`) to reset terminal modes and text styling without clearing the screen.
- Supports RIS (`ESC c`) to reset modes, screen contents, scrollback, and the window title.
- Answers DECRQM mode queries (`CSI ? Ps $ p`) with set, reset, or unrecognized status replies.
- Renders SGR italic, faint, conceal, blink, overline, framed, encircled, strikethrough, colored underline, and double underline, alongside bold, underline, and inverse text.
- Supports DECSCA-protected cells and selective erase (`CSI ? J/K`) that skips protected text.
- Supports CSI insert, delete, erase, and scroll operations for characters and screen rows.
- Supports ANSI insert mode (`CSI 4 h` / `CSI 4 l`) to shift existing text as new characters are typed.
- Supports ANSI newline mode (`CSI 20 h` / `CSI 20 l`) to make LF return to column one.
- Supports CSI REP (`CSI n b`) to repeat the previous printed character.
- Honors DEC synchronized output (`?2026h` / `?2026l`) so full-screen redraws are presented together.
- Supports DEC reverse video (`CSI ?5h` / `CSI ?5l`) for full-screen terminal applications.
- Can blink the cursor at a configurable interval with `cursor-blink` and `cursor-blink-interval` settings.
- Supports block, underline, and bar cursor shapes through `cursor-shape`; DECSCUSR (`CSI Ps SP q`) can select blinking or steady styles and restore the configured default.
- Supports the alternate screen used by many full-screen terminal programs.
- Restores the prior SGR colors and text style when leaving the alternate screen.
- Supports DEC automatic line wrapping (`CSI ?7h` / `CSI ?7l`).
- Supports DEC top/bottom scroll margins (`CSI top;bottom r`) and origin mode (`CSI ?6h` / `CSI ?6l`).
- Keeps CSI insert/delete-line operations inside the active scroll margins.
- Retains up to 10,000 rows when output scrolls and lets the mouse wheel browse that history.
- Supports `CSI 3 J` to clear scrollback without erasing the visible screen.
- Reflows soft-wrapped output and scrollback when the window width changes, while keeping hard line breaks intact.
- Selects text with the mouse, copies on release or with `Ctrl+Shift+C`, and pastes with `Ctrl+Shift+V`.
- Double-clicks select a word and triple-clicks select its line; the double-click interval is configurable.
- Dropping files into the window inserts shell-quoted paths, including names with spaces and apostrophes.
- Middle-click pastes clipboard text, respecting bracketed-paste mode.
- `Shift+PageUp` and `Shift+PageDown` move through scrollback by one screen at a time.
- A scrollbar at the right edge shows the scrollback position and can be clicked or dragged.
- Searches scrollback as you type with `Ctrl+Shift+F`; Enter and Shift+Enter move through older and newer matches.
- Records OSC 133 prompt marks and jumps to older or newer prompts with `Ctrl+Shift+Up` and `Ctrl+Shift+Down`.
- Underlines OSC 8 links and opens HTTP, HTTPS, and mail links with `Ctrl`+click.
- Sends application-mode arrow sequences when a full-screen program enables DEC cursor-key mode.
- Sends DEC application keypad sequences when a program enables application keypad mode (`ESC =`); `ESC >` restores normal keypad input.
- Honors DEC backarrow mode (`CSI ?67h` / `CSI ?67l`) to send BS or DEL for Backspace.
- Reports mouse clicks, drags, motion, and wheel events to programs that enable DEC mouse tracking; otherwise the wheel navigates scrollback and left-drag selects text.
- Reports window focus changes as `CSI I` and `CSI O` when a terminal application enables DEC focus reporting (`CSI ?1004 h`).
- Honors bracketed-paste mode when the running program enables it.
- Reads startup settings for font family and size, terminal colors, window size, scrollback length, wheel speed, and shell.
- Sends printable input, control keys, arrows, navigation keys, and terminal query replies.
- Sends xterm function-key sequences for F1 through F12.
- Encodes Shift, Alt, and Ctrl modifiers on arrow and navigation keys using xterm CSI sequences.
- Sends Alt-modified printable input as an ESC prefix followed by the character.
- Sends Home and End as application-cursor sequences while DEC cursor-key mode is enabled.
- Supports DEC cursor save/restore mode (`CSI ?1048 h` / `CSI ?1048 l`) for cursor position and text attributes.
- Supports DEC cursor blink mode (`CSI ?12 h` / `CSI ?12 l`) and reports its state through DECRQM.
- Supports DEC reverse-wrap mode (`CSI ?45 h` / `CSI ?45 l`) for backspace across soft-wrapped rows.
- Supports UTF-8 extended mouse coordinates (`CSI ?1005 h` / `CSI ?1005 l`) when legacy mouse reports exceed the byte range.
- Supports urxvt mouse reports (`CSI ?1015 h` / `CSI ?1015 l`) with decimal CSI coordinates.
- Supports SGR pixel mouse reports (`CSI ?1016 h` / `CSI ?1016 l`) using pixel rather than cell coordinates.
- Encodes Shift, Alt, and Ctrl modifiers on F1–F24 with xterm function-key sequences.
- Sends Shift+Tab as the standard back-tab sequence (`CSI Z`).
- Sends xterm Ctrl-function sequences for F25 through F35.
- Supports DEC application keypad mode (`CSI ?66 h` / `CSI ?66 l`) and reports it through DECRQM.
- Reports ANSI insert mode (`CSI 4 $ p`) and newline mode (`CSI 20 $ p`) through DECRQM.
- Supports DEC left/right margin mode (`CSI ?69 h/l`) and DECSLRM (`CSI left;right s`).
- Wraps output at the active right margin when DEC left/right margin mode is enabled.
- Keeps tab, carriage return, line feed, reverse-wrap, and restored cursor positions within active horizontal margins.
- Handles OSC 9 notifications by requesting window-manager attention.
- Answers DECRQSS SGR queries (`DCS $ q m ST`) with a sequence that restores current text styling.
- Answers DECRQSS queries for vertical (`r`) and horizontal (`s`) cursor margins.
- Answers DECRQSS queries for cursor style (`SP q`) and DECSCA protection (`"q`).
- Supports colon-form indexed and RGB SGR colors (`38:5:n`, `48:2::r:g:b`, and `58:...`).
- Supports SGR colon underline styles: single, double, curly, dotted, and dashed (`4:0`–`4:5`).
- Supports DECFRA (`CSI Pc;Pt;Pl;Pb;Pr $ x`) to fill rectangular screen areas.
- Supports DECERA (`CSI Pt;Pl;Pb;Pr $ z`) to erase rectangular screen areas.
- Supports DECSERA (`CSI Pt;Pl;Pb;Pr $ {`) to erase rectangular areas while preserving protected cells.
- Supports DECCRA (`CSI ... $ v`) to copy rectangles within the current screen page, including overlapping copies.
- Supports DECCARA (`CSI Pt;Pl;Pb;Pr;Ps... $ r`) to apply SGR attributes to rectangular areas.
- Supports DECRARA (`CSI Pt;Pl;Pb;Pr;Ps... $ t`) to reverse selected attributes in rectangular areas.
- Supports XTPUSHSGR/XTPOPSGR (`CSI # {` / `CSI # }`) with a ten-entry full-style stack.
- Answers `CSI 13 t` with the window's screen position when the window system exposes it.
- Supports OSC 52 clipboard writes from terminal applications using base64 encoded text.
- Answers OSC 52 clipboard read requests with base64 encoded clipboard text.
- Supports pixel-size window requests with `CSI 4;height;width t`.
- Answers `CSI 11 t` with normal window state and `CSI 19 t` with screen rows and columns.
- Supports DECCOLM 80/132-column switching (`CSI ?40 h`, then `CSI ?3 h/l`) and reports both mode states through DECRQM.
- Supports X10 mouse mode (`CSI ?9 h` / `CSI ?9 l`), reporting button presses without motion or release reports.
- Supports xterm alternate-scroll mode (`CSI ?1007 h` / `CSI ?1007 l`) to send arrow keys for wheel input in the alternate screen.
- Sends xterm function-key sequences for F13 through F24 as well as F1 through F12.
- Supports default eight-column tab stops, custom stops (`ESC H`), and clearing stops (`CSI g`, `CSI 3g`).
- Supports CSI CHT/CBT (`CSI n I` / `CSI n Z`) to move forward or backward between tab stops.
- Supports DECST8C (`CSI ?5 W`) to restore tab stops every eight columns.
- Supports program-controlled terminal window resizing with `CSI 8;rows;columns t`.
- Requests window-manager attention when the terminal receives BEL (`\x07`).
- Answers device status and cursor-position reports (`CSI 5n`, `CSI 6n`, and DEC-private `CSI ?6n`).
- Answers `CSI 18 t` with the current terminal grid size in rows and columns.
- Answers `CSI 14 t` and `CSI 16 t` with window and cell dimensions in pixels.
- Answers secondary device-attribute queries (`CSI > c`) with a generic VT100 identity.
- Answers tertiary device-attribute queries (`CSI = c`) with a zeroed terminal-unit ID.
- Supports Kitty keyboard protocol mode push/pop and current-flag queries (`CSI > u`, `CSI < u`, `CSI ? u`).
- Encodes Escape and modified printable keys with Kitty `CSI u` sequences when disambiguation is enabled.
- Reports numeric keypad keys with distinct Kitty protocol key codes when disambiguation is enabled.
- Reports repeat and release event types for disambiguated Kitty keyboard keys.
- Can report printable keys with Kitty `CSI u` key codes and include their produced text as Unicode code points.
- Reports only the Kitty keyboard enhancement flags implemented by the port (1, 2, 8, and 16).
- Supports ISO 2022 ASCII, UK, and DEC Special Graphics sets in G0/G1, switched with SI and SO.
- Supports ISO 2022 national replacement character sets for Dutch, Finnish, French, French Canadian, German, Italian, Norwegian/Danish, Portuguese, Spanish, Swedish, and Swiss (`ESC ( C`, with documented aliases).
- Supports G2/G3 charset designation (`ESC *` / `ESC +`), locking shifts (`ESC n` / `ESC o`), and single shifts (`ESC N` / `ESC O`).
- Supports ISO 2022 right locking shifts (LS1R/LS2R/LS3R, `ESC ~` / `ESC }` / `ESC |`) in single-byte mode (`ESC % @`). Use `ESC % G` to return to UTF-8.
- Accepts raw 8-bit C1 controls and selects 7-bit or 8-bit C1 reply encoding with S7C1T (`ESC SP F`) and S8C1T (`ESC SP G`).
- Supports DECSCL (`CSI Pl;Pc "p`) to select VT100–VT500 conformance level, reset terminal modes, and choose 7-bit or 8-bit C1 response encoding. DECRQSS (`DCS $ q "p ST`) reports the active setting.
- Supports ANSI Keyboard Action Mode (`CSI 2 h/l`) to suppress or resume keyboard input to the PTY.
- Implements ANSI Send/Receive Mode (`CSI 12 h/l`): in reset/local-echo mode, printable keys, Enter, Backspace, Tab, and pasted text are echoed in the terminal; the mode is reported through DECRQM (`CSI Ps $ p`).
- Answers DECREQTPARM (`CSI 0x` / `CSI 1x`) with the terminal's fixed 8-bit, no-parity, 38.4 kbaud parameter report.
- Implements DECLL (`CSI Ps q`) for Num Lock, Caps Lock, and Scroll Lock. X11 applies named indicator states to the core keyboard through XKB; Wayland records the terminal LED state because the compositor owns physical keyboard LEDs.
- Supports DECIC/DECDC (`CSI Pn ' }` / `CSI Pn ' ~`) to insert or delete columns throughout the active vertical scrolling region.
- Supports ECMA-48 horizontal shifts (`CSI Pn SP @` / `CSI Pn SP A`) to shift the active scrolling region left or right.
- Supports DECSACE (`CSI Ps * x`) to choose stream or rectangular extents for DECCARA and DECRARA; DECRQSS reports the selected extent.
- Supports DEC double-height top/bottom and double-width line attributes (`ESC # 3` through `ESC # 6`). Rows keep their DEC line attributes during width reflow.
- Answers DECID (`ESC Z`) with a primary device-attributes response.
- Saves and restores supported DEC private modes with `CSI ? Ps s` and `CSI ? Ps r`.
- Answers xterm icon-label and window-title queries with `CSI 20 t` and `CSI 21 t`.
- Supports xterm `modifyOtherKeys` levels 0–2 with set and query sequences.

## Build and run

Rust 1.85 or newer and a Linux desktop with Wayland or X11 are required. The selected display stack also needs its system development libraries, as required by `winit` and `softbuffer`.

```sh
cargo run --release
```

The first launch uses the first installed monospace font selected by `fontdb`. Until this port ships its own terminfo entry, the PTY reports `TERM=xterm-256color` and `COLORTERM=truecolor`.

Copy `data/config` to `~/.config/underterm/config` to set the startup options. `UNDERTERM_CONFIG` can point at a different file. The file is checked once a second: font family and size, window dimensions, scrollback length, wheel speed, cursor blinking and shape, and terminal colors update in an open window. A shell change applies when a new terminal starts. `font-family` and `font_family` are accepted; the value must match an installed monospace family. Leave it commented to use the system default.

The prompt itself is colored by your shell's `PS1` setting. For Bash, add this to `~/.bashrc`:

```bash
PS1='\[\e[1;32m\]\u@\h \[\e[1;34m\]\w\[\e[0m\]\$ '
```

For Zsh, add this to `~/.zshrc`:

```zsh
PROMPT='%F{green}%n@%m %F{blue}%~%f %# '
```

## Port plan

1. Make the terminal grid and escape-sequence handling reliable, including alternate screen and wrapping.
2. Add reliable terminal input, scrollback, selection, clipboard, and settings behavior.
3. Port the Kitty graphics protocol and under-text image layer.
4. Add the remaining terminal protocol and input behavior.
5. Tune input latency and memory use against the C version, then add packaging and platform integrations.

The original underterm is distributed under the MIT/X Consortium License. This repository keeps its notice and license terms while the Rust implementation is developed separately.
