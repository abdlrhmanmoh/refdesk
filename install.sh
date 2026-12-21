#!/bin/sh
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release --locked
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin/refdesk"
install -Dm755 target/release/refdesk "$bin"
install -Dm644 assets/io.refdesk.Refdesk.svg "$data/icons/hicolor/scalable/apps/io.refdesk.Refdesk.svg"
install -Dm644 assets/io.refdesk.Refdesk.xml "$data/mime/packages/io.refdesk.Refdesk.xml"
mkdir -p "$data/applications"
case "$bin" in *[!a-zA-Z0-9_./-]*) launch="\"$bin\"" ;; *) launch="$bin" ;; esac
printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Refdesk' 'Comment=Shared reference board and sketch canvas' "Exec=$launch %f" 'MimeType=application/x-refdesk;' 'Icon=io.refdesk.Refdesk' 'Categories=Graphics;2DGraphics;' 'Terminal=false' > "$data/applications/io.refdesk.Refdesk.desktop"
if command -v update-mime-database >/dev/null; then update-mime-database "$data/mime"; fi
if command -v update-desktop-database >/dev/null; then update-desktop-database "$data/applications"; fi
if command -v xdg-mime >/dev/null; then xdg-mime default io.refdesk.Refdesk.desktop application/x-refdesk; fi
# On generic XDG desktops xdg-mime can delegate detection to libmagic.
# Only install this optional rule when the user has no existing magic file.
if [ "${1:-}" = "--generic-mime" ] && [ ! -e "$HOME/.magic" ] && [ ! -L "$HOME/.magic" ] && [ ! -e "$HOME/.magic.mgc" ]; then
    ( set -C; cp -n assets/refdesk.magic "$HOME/.magic" )
fi
if [ "${1:-}" = "--pi" ]; then
    pi mcp add refdesk --description "See and edit the live Refdesk reference board: arrange images, sketch, annotate and undo. Start Refdesk first." -- "$bin" mcp
fi
