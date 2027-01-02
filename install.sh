#!/bin/sh
# Install an already-built release without root privileges.
set -eu
cd "$(dirname "$0")"
: "${HOME:?HOME must be set}"
command -v tic >/dev/null 2>&1 || { echo "Install ncurses tic first." >&2; exit 1; }
[ -f target/release/underterm-rs ] || {
    echo "Build first: cargo build --release --locked" >&2
    exit 1
}
prefix=${PREFIX:-"$HOME/.local"}
config_home=${XDG_CONFIG_HOME:-"$HOME/.config"}
terminfo_dir=${TERMINFO:-"$HOME/.terminfo"}
mkdir -p "$prefix/bin" "$prefix/share/applications" "$prefix/share/underterm.rs" "$config_home/underterm" "$terminfo_dir"
tic -x -o "$terminfo_dir" data/underterm-rs.terminfo
install -m 755 target/release/underterm-rs "$prefix/bin/underterm-rs"
install -m 644 data/config "$prefix/share/underterm.rs/config.example"
# Preserve an existing configuration.
if [ ! -e "$config_home/underterm/config" ]; then
    install -m 644 data/config "$config_home/underterm/config"
fi
# Desktop Exec supports quoted absolute paths.
escaped_prefix=$(printf '%s' "$prefix" | sed 's/[\\"`$]/\\&/g')
cat > "$prefix/share/applications/underterm-rs.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=underterm.rs
Comment=Rust terminal emulator
Exec="$escaped_prefix/bin/underterm-rs"
Icon=utilities-terminal
Terminal=false
Categories=System;TerminalEmulator;
EOF
printf 'Installed underterm-rs in %s/bin. Ensure it is in PATH.\n' "$prefix"
