# underterm.rs

An independent Rust reimplementation of [underterm](https://github.com/tarilka0gg/underterm), a small terminal emulator for Linux. It uses a native window, CPU-side text rendering and a pseudo-terminal for the shell.

This is an incremental Rust port of the C project. The terminal core and everyday desktop features are being added in small, buildable steps; Kitty graphics, ligatures, Android, and some Wayland and X11 integrations remain to be ported.

See [CHANGELOG.md](CHANGELOG.md) for the feature history.

## Current features

`CSI` means `ESC [`; `OSC` and `DCS` are the corresponding string-control introducers.

### Window, shell, and configuration

- Opens a Wayland or X11 window, starts `$SHELL` (or `/bin/sh`) in a PTY, and keeps the PTY dimensions synced with the window.
- Uses CPU-rendered text with a selectable installed monospace font. Font, colors, cursor, window size, scrollback, wheel speed, and shell are configurable; most settings reload in an open window.
- Accepts committed IME text through winit on Wayland and X11, including search and local echo. Composition UI is provided by the system input method; inline preedit rendering is not implemented.
- Supports runtime font zoom with Ctrl+Plus (or Ctrl+=), Ctrl+Minus, and Ctrl+0 to reset to the configured size. Zoom preserves the window dimensions and resizes the PTY grid. It does not write configuration; an explicit font-size config change resets zoom.
- Supports window-manager attention requests on BEL and changes to the window title and icon label.

### Screen, cursor, and scrollback

- Supports absolute and relative cursor movement, including `CSI A`–`F`, `G`, `H`/`f`, `d`, `a`, and `e`.
- Groups screen editing under CSI: erase display/line/characters (`J`, `K`, `X`), insert/delete characters and lines (`@`, `P`, `L`, `M`), scroll vertically (`S`, `T`), repeat the last character (`b`), and shift columns (`SP @`, `SP A`). DECIC/DECDC (`' }`, `' ~`) insert or delete columns in the active scrolling region.
- Supports DEC top/bottom scroll margins, origin mode, left/right margins, automatic wrapping, reverse wrapping, and ANSI insert/newline modes. Output and editing stay within active margins.
- Supports the main and alternate screens, restores SGR attributes when leaving the alternate screen, and keeps DEC line modes during reflow.
- Saves/restores cursor position and SGR attributes with `ESC 7/8` or `CSI s/u`; also supports DEC cursor save mode, cursor visibility, configurable blinking, and block/underline/bar shapes.
- Implements DECSTR and RIS resets, DECALN screen fill, synchronized output, and 80/132-column mode switching.
- Retains 100,000 scrollback rows by default (configurable up to 1,000,000), reflows recent soft-wrapped lines on resize and processes older history in background batches, and supports clearing history, searching, prompt navigation, a draggable scrollbar, and page-wise scrolling.

Cold history rows are compressed losslessly by storing characters separately from runs of common attributes. Rows with too many attribute changes stay unpacked when compression would increase storage. Full cells are decoded on access; maintenance releases decoded caches outside the visible history.

A width change immediately reflows the screen and roughly the newest 1,500 history rows. Older rows retain their previous widths until background batches reach them, without unpacking the entire history during the resize. Each batch targets 128 old rows and extends to a logical-line boundary, so an unusually long wrapped line can require more work. Scrolling, selection, prompt navigation, and search finish pending history reflow before using row positions; a jump into a large backlog may still pause. DEC line modes, cell attributes, and prompt marks are preserved. History limits continue to count physical rows.

### Text, color, and character sets

- Renders bold, faint, italic, underline (including colored and styled variants), blink, conceal, overline, framed, encircled, strikethrough, and inverse SGR attributes. Supports indexed and RGB colors, including colon-form SGR.
- Supports protected cells and selective erase, plus rectangular fill, erase, selective erase, copy, change-attribute, and reverse-attribute operations. DECSACE selects stream or rectangular attribute extents; XTPUSHSGR/XTPOPSGR save and restore up to ten full styles.
- Supports ISO 2022 ASCII, UK, DEC Special Graphics, and Dutch, Finnish, French, French Canadian, German, Italian, Norwegian/Danish, Portuguese, Spanish, Swedish, and Swiss national replacement sets in G0–G3. SI/SO, locking shifts, and single shifts are supported. Right locking shifts work in single-byte mode; UTF-8 mode can be restored with `ESC % G`.
- Accepts raw 8-bit C1 controls and controls the C1 response encoding with S7C1T, S8C1T, or DECSCL. DECSCL also selects VT100–VT500 conformance levels and resets terminal modes. DEC double-width and double-height line modes survive width reflow.

### Keyboard and terminal replies

- Sends printable input, control and navigation keys, xterm function keys F1–F35, modified-key sequences, application cursor/keypad sequences, and standard back-tab input.
- Supports DEC backarrow mode, ANSI Keyboard Action Mode (which locks PTY input), and Send/Receive Mode with local echo for printable text, Enter, Backspace, Tab, and pasted text.
- Supports xterm `modifyOtherKeys` levels 0–2 and Kitty keyboard protocol negotiation, mode push/pop and flag queries, key disambiguation, keypad codes, repeat/release reports, and printable key-code/text reports. Kitty keyboard flags 1, 2, 8, and 16 are implemented.
- Supports bracketed paste and answers DECREQTPARM with the terminal's fixed parameter profile. DECLL controls named Num/Caps/Scroll Lock indicators on X11; on Wayland the terminal retains the state while the compositor owns physical LEDs.
- Supports default and custom tab stops, clearing stops, CHT/CBT movement, and DECST8C reset.
- Answers device status, cursor-position, device-attribute, and DECRQSS queries. Replies include DSR/CPR, primary/secondary/tertiary DA, DECRQM for supported ANSI and DEC modes, and DECRQSS for SGR, margins, cursor style, DECSCA, DECSCL, and DECSACE. Supported DEC private modes can be saved and restored independently.

### Mouse, selection, and clipboard

- Reports mouse clicks, drags, motion, and wheel events in X10, UTF-8, urxvt, SGR, and pixel-SGR formats. Without mouse tracking, the wheel scrolls history and dragging selects text.
- Ctrl+Shift+Home jumps to the oldest retained history; Ctrl+Shift+End returns to live output. These shortcuts leave the alternate screen alone.
- Reports window focus changes when DEC focus reporting is enabled.
- Supports text selection, word/line selection by double/triple click, `Ctrl+Shift+C/V`, middle-click paste, bracketed paste, and shell-quoted file drops.
- Alt+left-drag selects a rectangular block, preserving spaces and inserting a newline between each selected row. Hold Shift as well to override application mouse reporting; a window manager may reserve Alt+drag.
- Ordinary text copying joins soft-wrapped rows and retains explicit newlines; rectangular copying keeps its row boundaries.
- Clipboard text normalizes CRLF and LF to terminal Enter (CR), including bracketed paste. Raw dropped-file paths retain their original bytes.
- Supports OSC 52 clipboard reads and writes, automatic detection of HTTP/HTTPS/mailto addresses across soft-wrapped rows, and OSC 8 links that open HTTP, HTTPS, and mail targets with `Ctrl`+click.

### OSC, window operations, and prompt integration

- Searches across soft-wrapped rows without joining explicit newlines; highlights all rows covered by a match and retains smart case matching.
- Shows a two-second `Copied` confirmation after successful selection or keyboard clipboard copies. Search takes precedence over this message.
- Supports title push/pop and OSC 133 prompt marks, with keyboard navigation between prompts.
- Supports terminal window and pixel-size queries, screen-position reports, program-requested resizing, and DECCOLM 80/132-column switching.
- Supports OSC 9 notifications and xterm window-state, icon-label, and title queries.

## Build and run

Rust 1.85 or newer and a Linux desktop with Wayland or X11 are required. The selected display stack also needs its system development libraries, as required by `winit` and `softbuffer`.

```sh
cargo run --release
```

The first launch uses the first installed monospace font selected by `fontdb`. The PTY reports `TERM=underterm-rs-256color` when `infocmp` can resolve the installed entry, otherwise `TERM=xterm-256color`. It also sets `COLORTERM=truecolor`, `TERM_PROGRAM=underterm.rs`, and `TERM_PROGRAM_VERSION`. The terminfo entry inherits the existing xterm-256color compatibility baseline; it does not advertise graphics. When using SSH, install the entry on the remote machine too or use `TERM=xterm-256color ssh host`.

Install the release locally (requires ncurses `tic`):

```sh
cargo build --release --locked
./install.sh
```

This installs the binary in `~/.local/bin`, a desktop menu entry, the terminfo entry in `~/.terminfo`, and an example configuration. Existing configuration is preserved. `PREFIX`, `XDG_CONFIG_HOME`, and `TERMINFO` override the install locations; keep a custom `TERMINFO` exported when launching. Add `~/.local/bin` to `PATH` if needed. To install only the terminal description, run `tic -x -o ~/.terminfo data/underterm-rs.terminfo`.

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
