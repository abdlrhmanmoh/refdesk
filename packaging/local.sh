#!/bin/bash
# Build every download on any x86-64 Linux, without Docker or root: in an Ubuntu
# 24.04 of its own, which the first run sets up in target/ubuntu.
#   packaging/local.sh            everything, to target/dist
#   packaging/local.sh COMMAND    something else in there, such as `bash`
# It uses your Rust from rustup. To start over: packaging/local.sh --reset
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
work=$repo/target/ubuntu
system=$work/system
base=https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release
packages="build-essential curl ca-certificates python3 desktop-file-utils squashfs-tools dpkg-dev rpm
    mingw-w64 nsis libxkbcommon0 libxkbcommon-x11-0 libxcursor1 libxi6 libwayland-client0 libwayland-egl1"

# Root in there is you out here, and nobody else's files are within reach.
as_root=(unshare --user --map-auto --map-root-user)

inside() {
    REPO=$repo SYSTEM=$system CARGO=${CARGO_HOME:-$HOME/.cargo} RUSTUP=${RUSTUP_HOME:-$HOME/.rustup} \
        "${as_root[@]}" --mount --pid --fork --kill-child bash -euc '
        cd "$SYSTEM"
        mkdir -p src cargo rustup
        mount --rbind "$REPO" src
        mount --rbind "$CARGO" cargo
        mount --rbind "$RUSTUP" rustup
        mount -t proc proc proc
        mount -t tmpfs -o mode=1777 tmpfs tmp
        mount -t tmpfs -o mode=755 tmpfs dev
        for device in null zero full random urandom; do
            touch "dev/$device"
            mount --bind "/dev/$device" "dev/$device"
        done
        ln -s /proc/self/fd dev/fd
        cat /etc/resolv.conf > etc/resolv.conf
        exec chroot . /usr/bin/env -i HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive \
            PATH=/cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin CARGO_HOME=/cargo RUSTUP_HOME=/rustup \
            CARGO_TARGET_DIR=/src/target/ubuntu/build bash -euc "cd /src; exec \"\$@\"" - "$@"' - "$@"
}

if [ "${1:-}" = --reset ]; then
    "${as_root[@]}" rm -rf "$work"
    exit
fi
if [ ! -e "$work/ready" ]; then
    echo "Setting up Ubuntu 24.04 in $work (once)"
    "${as_root[@]}" rm -rf "$system"
    mkdir -p "$system"
    read -r sum name < <(curl -fsSL "$base/SHA256SUMS" | tr -d '*' | grep 'base-amd64.tar.gz$' | tail -1)
    curl -fL --progress-bar -o "$work/$name" "$base/$name"
    (cd "$work" && sha256sum -c <<<"$sum  $name")
    "${as_root[@]}" tar -C "$system" --exclude='dev/*' -xf "$work/$name"
    rm "$work/$name" "$system/etc/resolv.conf" 2>/dev/null || true
    # apt's own user is not needed here and could not read its files.
    echo 'APT::Sandbox::User "root";' > "$system/etc/apt/apt.conf.d/99root"
    inside sh -c "apt-get update -q && apt-get install -qy --no-install-recommends $(echo $packages)"
    touch "$work/ready"
fi
if [ $# -gt 0 ]; then
    inside "$@"
    exit
fi
# Nothing of an older version among the downloads.
rm -rf "$work/build/dist" "$repo/target/dist"
inside python3 packaging/build.py
mkdir -p "$repo/target/dist"
cp "$work/build/dist/"* "$repo/target/dist/"
echo "Done: $repo/target/dist"
