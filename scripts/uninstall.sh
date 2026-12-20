#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Remove what scripts/install.sh installed. The firmware is kept unless
# --purge is given. Run it as your user: sudo is asked when needed.
set -euo pipefail

readonly HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Stop the Xdongle service and remove its files.

Options:
  --purge        also remove the firmware (/usr/local/lib/firmware/xdongle)
  --keep-guard   keep the rule that keeps mt76x2u away from the dongle
  --root <dir>   uninstall from <dir> instead of / (packaging/tests)
  -h, --help     show this help
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

as_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    else
        sudo "$@"
    fi
}

for_path() { # <path> <command...>
    local path="$1"
    shift
    if [ -w "$path" ]; then
        "$@"
    else
        as_root "$@"
    fi
}

purge=0
guard=1
root="/"
while [ $# -gt 0 ]; do
    case "$1" in
        --purge) purge=1 ;;
        --keep-guard) guard=0 ;;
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

# Stopping turns the controllers and the dongle off cleanly.
if [ "$live" -eq 1 ] && systemctl is-active --quiet xdongled.service; then
    echo "Stopping the service"
    as_root systemctl stop xdongled.service
fi

for f in \
    "$root/etc/udev/rules.d/70-xdongle.rules" \
    "$root/etc/systemd/system/xdongled.service" \
    "$root/usr/local/bin/xdongled"; do
    if [ -e "$f" ]; then
        for_path "$(dirname "$f")" rm -f "$f"
        echo "Removed $f"
    fi
done

# Sleep hook: only ours (the package installs its own at the same place).
hook="$root/usr/lib/systemd/system-sleep/xdongle"
if [ -f "$hook" ] && grep -q 'removed by scripts/uninstall.sh' "$hook"; then
    for_path "$(dirname "$hook")" rm -f "$hook"
    echo "Removed $hook"
fi

if [ "$purge" -eq 1 ] && [ -d "$root/usr/local/lib/firmware/xdongle" ]; then
    for_path "$root/usr/local/lib/firmware" rm -r "$root/usr/local/lib/firmware/xdongle"
    echo "Removed the firmware ($root/usr/local/lib/firmware/xdongle)"
fi

if [ "$guard" -eq 1 ]; then
    "$HERE/mt76x2u-guard.sh" remove --dir "$root/etc/modprobe.d"
fi

if [ "$live" -eq 1 ]; then
    as_root systemctl daemon-reload
    as_root udevadm control --reload-rules
fi
echo "Xdongle uninstalled."
