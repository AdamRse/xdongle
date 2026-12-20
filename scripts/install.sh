#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Build and install Xdongle as a system service started when the dongle is
# plugged in: binary in /usr/local/bin, udev rule and systemd unit in /etc,
# Microsoft firmware (scripts/fetch-firmware.sh), mt76x2u guard
# (scripts/mt76x2u-guard.sh). Run it as your user: sudo is asked when needed.
# Running it again upgrades the installation. Undo: scripts/uninstall.sh.
set -euo pipefail

readonly HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly REPO="$(dirname "$HERE")"
readonly PIDS=(02e6 02fe 02f9 091e)

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Build Xdongle and install it as a service started when the dongle is plugged in.

Options:
  --accept-license   accept the Microsoft firmware terms without prompting
  --pid <pid>        dongle model for the firmware if it is not plugged in
                     (02e6, 02fe, 02f9, 091e); repeatable
  --no-build         install the binary already built (target/release)
  --no-firmware      do not download the firmware
  --root <dir>       install under <dir> instead of / (packaging/tests: no
                     systemctl, udevadm or driver change)
  -h, --help         show this help
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

step() {
    echo
    echo "==> $*"
}

as_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    else
        sudo "$@"
    fi
}

# Run a command as root only if <path> (or its closest existing parent) is
# not writable by the current user.
for_path() { # <path> <command...>
    local path="$1"
    shift
    while [ ! -e "$path" ]; do path="$(dirname "$path")"; done
    if [ -w "$path" ]; then
        "$@"
    else
        as_root "$@"
    fi
}

build=1
firmware=1
root="/"
fw_args=()
while [ $# -gt 0 ]; do
    case "$1" in
        --accept-license) fw_args+=("$1") ;;
        --pid)
            [ $# -ge 2 ] || die "--pid needs a value"
            fw_args+=("$1" "$2")
            shift
            ;;
        --no-build) build=0 ;;
        --no-firmware) firmware=0 ;;
        --root)
            [ $# -ge 2 ] || die "--root needs a value"
            root="$2"
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
done
root="${root%/}"
live=0
[ -n "$root" ] || live=1

readonly BIN="$REPO/target/release/xdongled"
readonly FW_DIR="$root/usr/local/lib/firmware/xdongle"

# 1. Build (as the user: root usually has no Rust toolchain).
if [ "$build" -eq 1 ]; then
    [ "$(id -u)" -ne 0 ] || die "run this script as your user, not with sudo (or use --no-build)"
    export PATH="$HOME/.cargo/bin:$PATH"
    command -v cargo >/dev/null || die "cargo is missing: see README (scripts/setup-dev.sh)"
    step "Building xdongled (release)"
    (cd "$REPO" && cargo build --release --locked -p xdongled)
fi
[ -x "$BIN" ] || die "$BIN is missing: build it first (cargo build --release)"

# 2. Firmware (never shipped: downloaded from Microsoft on this machine).
if [ "$firmware" -eq 1 ]; then
    if compgen -G "$FW_DIR/xdongle_*.bin" >/dev/null; then
        step "Firmware already installed in $FW_DIR"
    else
        step "Downloading the dongle firmware"
        "$HERE/fetch-firmware.sh" --dest "$FW_DIR" "${fw_args[@]}"
    fi
fi

# 3. Stop the running service before replacing its binary (upgrade).
if [ "$live" -eq 1 ] && systemctl is-active --quiet xdongled.service; then
    step "Stopping the running service"
    as_root systemctl stop xdongled.service
fi

# 4. Files.
step "Installing files"
install_file() { # <mode> <source> <destination>
    for_path "$(dirname "$3")" install -D -m "$1" "$2" "$3"
    echo "  $3"
}
install_file 0755 "$BIN" "$root/usr/local/bin/xdongled"
install_file 0644 "$REPO/dist/70-xdongle.rules" "$root/etc/udev/rules.d/70-xdongle.rules"
install_file 0644 "$REPO/dist/xdongled.service" "$root/etc/systemd/system/xdongled.service"
# systemd only reads sleep hooks from /usr/lib.
install_file 0755 "$REPO/dist/xdongle-sleep" "$root/usr/lib/systemd/system-sleep/xdongle"

# 5. Keep the kernel Wi-Fi driver away from the dongle (needed: see SPECS).
step "Keeping the Wi-Fi driver mt76x2u away from the dongle"
guard_args=(install --dir "$root/etc/modprobe.d")
[ "$live" -eq 1 ] || guard_args+=(--no-unload)
"$HERE/mt76x2u-guard.sh" "${guard_args[@]}"

# 6. Reload udev and systemd, start the service if the dongle is plugged in.
if [ "$live" -eq 1 ]; then
    step "Reloading udev and systemd"
    as_root systemctl daemon-reload
    as_root udevadm control --reload-rules
    for pid in "${PIDS[@]}"; do
        as_root udevadm trigger --action=add --subsystem-match=usb \
            --attr-match=idVendor=045e --attr-match=idProduct="$pid"
    done
    sleep 3
    echo
    if systemctl is-active --quiet xdongled.service; then
        echo "Done: the service runs (LED of the dongle off = ready)."
    else
        echo "Done. The service starts when the dongle is plugged in;"
        echo "if it is plugged in already, unplug and replug it."
    fi
    echo "Pair a controller: xdongled --pair (or the dongle button)."
    echo "Logs: journalctl -u xdongled -f    Check: xdongled --probe"
else
    echo
    echo "Done (installed under $root)."
fi
