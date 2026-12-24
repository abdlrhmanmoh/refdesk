#!/bin/bash
# Install a .deb or .rpm on a clean system as a person would, use it, remove it.
# An .AppImage is only used, on Ubuntu with what any desktop has.
# Changes the system, so run it as root in a container:
#   docker run --rm -v "$PWD:/refdesk:ro" fedora:latest \
#     bash /refdesk/packaging/packages/test.sh /refdesk/target/packages/*.rpm
set -euo pipefail
package=$(realpath "$1")
smoke=$(dirname "$(realpath "$0")")/../appimage/smoke.py
. /etc/os-release
echo "== $PRETTY_NAME"

# The program first, so that only what it asks for itself comes along.
case "$package" in
*.deb)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -q
    apt-get install -qy "$package"
    remove=(apt-get purge -qy refdesk)
    tools=(apt-get install -qy --no-install-recommends python3 xvfb weston) ;;
*.rpm)
    if command -v zypper; then
        # Not signed yet, which a person has to agree to as well.
        zypper --non-interactive install --allow-unsigned-rpm "$package"
        remove=(zypper --non-interactive remove refdesk)
        tools=(zypper --non-interactive install --no-recommends python3 xorg-x11-server-Xvfb weston)
    else
        dnf install -qy "$package"
        remove=(dnf remove -qy refdesk)
        tools=(dnf install -qy python3 xorg-x11-server-Xvfb weston)
    fi ;;
*.AppImage)
    export DEBIAN_FRONTEND=noninteractive APPIMAGE_EXTRACT_AND_RUN=1
    apt-get update -q
    apt-get install -qy --no-install-recommends fontconfig libgl1 libegl1 libx11-xcb1
    remove=()
    tools=(apt-get install -qy --no-install-recommends python3 xvfb weston) ;;
esac
if [ ${#remove[@]} = 0 ]; then
    # A download may not run as a program until someone allows it.
    program=$(mktemp -d)/$(basename "$package")
    cp "$package" "$program"
    chmod +x "$program"
    "$program" --help >/dev/null
    libraries=()
else
    program=$(command -v refdesk)
    refdesk --help >/dev/null
    libraries=(libxkbcommon.so.0 libxkbcommon-x11.so.0 libXcursor.so.1 libXi.so.6
        libX11-xcb.so.1 libwayland-client.so.0 libwayland-egl.so.1 libEGL.so.1)
fi
if missing=$(ldd "$program" 2>/dev/null | grep 'not found'); then
    echo "$missing"
    exit 1
fi
for library in "${libraries[@]}"; do
    ldconfig -p | grep -q "$library" || { echo "Not installed with Refdesk: $library"; exit 1; }
done
"${tools[@]}"

XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
chmod 700 "$XDG_RUNTIME_DIR"
weston --backend=headless --socket=wayland-0 --idle-time=0 &
compositor=$!
# Systems tested side by side can share the network, where X servers also listen.
display=$((RANDOM % 900 + 100))
# Without -noreset it starts over whenever its last window closes, and refuses the
# one that opens just then.
Xvfb ":$display" -screen 0 1280x1024x24 -nolisten tcp -noreset &
xserver=$!
trap 'kill "$compositor" "$xserver" 2>/dev/null || true' EXIT
for _ in {1..100}; do
    [ -S "$XDG_RUNTIME_DIR/wayland-0" ] && [ -S "/tmp/.X11-unix/X$display" ] && break
    kill -0 "$compositor" "$xserver"
    sleep 0.1
done
DISPLAY=":$display" WAYLAND_DISPLAY=wayland-0 python3 "$smoke" --both "$program"

if [ ${#remove[@]} = 0 ]; then
    echo "== Passed on $PRETTY_NAME"
    exit
fi
"${remove[@]}"
# The system's own lists of file types may keep an entry until they are next made.
left=$(python3 -c 'import pathlib
print(*(p for p in pathlib.Path("/usr").rglob("*[rR]efdesk*") if "mime" not in p.parts))')
if [ -n "$left" ]; then
    echo "Left behind: $left"
    exit 1
fi
echo "== Passed on $PRETTY_NAME"
