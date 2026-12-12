#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Optional fallback: keep the kernel Wi-Fi driver mt76x2u away from the Xbox
# wireless dongles ONLY (045e:02e6 and 045e:02fe), so it cannot take the
# dongle back while xdongled runs. Other MT7612U Wi-Fi adapters keep working.
#
# Method from xow (install/modprobe.conf, GPL-2.0-or-later,
# https://github.com/medusalix/xow): the dongle USB ids are aliased to a
# module that does not exist, so udev never loads mt76x2u for them.
# Fully reversible with `remove`. sudo is only used when needed.
set -euo pipefail

readonly CONF_NAME="xdongle-mt76x2u.conf"
readonly DRIVER="mt76x2u"
# Dongles declared by mt76x2u (the other models are not claimed by it).
readonly PIDS=(02e6 02fe)

usage() {
    cat <<EOF
Usage: $(basename "$0") <install|release|remove|status> [options]

Stop the kernel Wi-Fi driver $DRIVER from taking the Xbox wireless dongle
(045e:${PIDS[0]}, 045e:${PIDS[1]} only). Use it only if \`sudo xdongled\` fails
because $DRIVER takes the dongle back.

Commands:
  install    write the modprobe rule and release the dongle from $DRIVER now
  release    only release the dongle from $DRIVER now (rule shipped
             elsewhere, e.g. by the Debian package)
  remove     delete the rule (the dongle becomes a Wi-Fi adapter again
             after being replugged)
  status     show the current state

Options:
  --dir <dir>     modprobe configuration directory (default: /etc/modprobe.d)
  --sysfs <dir>   sysfs root (default: /sys; for tests)
  --no-unload     only write/delete the rule, do not touch the loaded driver
  -h, --help      show this help
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

# Run a command as root, through sudo only if needed.
as_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    else
        sudo "$@"
    fi
}

# Run a command as root only if <path> is not writable by the current user.
for_path() { # <path> <command...>
    local path="$1"
    shift
    if [ -w "$path" ]; then
        "$@"
    else
        as_root "$@"
    fi
}

cmd=""
dir="/etc/modprobe.d"
sysfs="/sys"
unload=1

while [ $# -gt 0 ]; do
    case "$1" in
        install | release | remove | status)
            [ -z "$cmd" ] || die "only one command allowed"
            cmd="$1"
            ;;
        --dir)
            [ $# -ge 2 ] || die "--dir needs a value"
            dir="$2"
            shift
            ;;
        --sysfs)
            [ $# -ge 2 ] || die "--sysfs needs a value"
            sysfs="$2"
            shift
            ;;
        --no-unload) unload=0 ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown argument: $1 (see --help)" ;;
    esac
    shift
done
[ -n "$cmd" ] || {
    usage >&2
    exit 2
}

conf="$dir/$CONF_NAME"
driver_dir="$sysfs/bus/usb/drivers/$DRIVER"

conf_content() {
    echo "# Written by Xdongle (scripts/mt76x2u-guard.sh). Remove with:"
    echo "#   scripts/mt76x2u-guard.sh remove"
    echo "# Bind the Xbox wireless dongles to a module that does not exist so the"
    echo "# $DRIVER Wi-Fi driver is never loaded for them (method from xow)."
    local pid
    for pid in "${PIDS[@]}"; do
        echo "alias usb:v045Ep${pid^^}d*dc*dsc*dp*ic*isc*ip*in* xdongle_blacklist"
    done
}

is_dongle() { # <usb device sysfs dir>
    local vid pid p
    vid=$(cat "$1/idVendor" 2>/dev/null) || return 1
    pid=$(cat "$1/idProduct" 2>/dev/null) || return 1
    [ "$vid" = "045e" ] || return 1
    for p in "${PIDS[@]}"; do
        [ "$pid" = "$p" ] && return 0
    done
    return 1
}

# Interfaces bound to the driver, split into dongles and other devices.
dongle_ifaces=()
other_ifaces=()
scan_bound() {
    dongle_ifaces=()
    other_ifaces=()
    [ -d "$driver_dir" ] || return 0
    local link iface dev
    for link in "$driver_dir"/*:*; do
        [ -e "$link" ] || continue
        iface=$(basename "$link")
        dev=$(dirname "$(readlink -f "$link")")
        if is_dongle "$dev"; then
            dongle_ifaces+=("$iface")
        else
            other_ifaces+=("$iface")
        fi
    done
}

module_loaded() {
    [ -d "$sysfs/module/$DRIVER" ]
}

do_status() {
    if [ -f "$conf" ]; then
        echo "rule:    installed ($conf)"
    else
        echo "rule:    not installed"
    fi
    if module_loaded; then
        scan_bound
        echo "driver:  $DRIVER loaded; dongle interfaces bound: ${#dongle_ifaces[@]}; other devices: ${#other_ifaces[@]}"
    else
        echo "driver:  $DRIVER not loaded"
    fi
}

tmp=""
cleanup() {
    [ -z "$tmp" ] || rm -f "$tmp"
}
trap cleanup EXIT

do_install() {
    tmp=$(mktemp)
    conf_content >"$tmp"
    [ -d "$dir" ] || for_path "$(dirname "$dir")" install -d -m 0755 "$dir"
    for_path "$dir" install -m 0644 "$tmp" "$conf"
    echo "Rule written: $conf"
    [ "$unload" -eq 0 ] || do_release
    echo
    echo "If the dongle is plugged in and xdongled cannot drive it, unplug and replug it."
}

do_release() {
    if module_loaded; then
        scan_bound
        if [ "${#other_ifaces[@]}" -eq 0 ]; then
            # Only Xbox dongles use the driver: unloading it is harmless.
            as_root modprobe -r "$DRIVER"
            echo "Driver $DRIVER unloaded (it only served the Xbox dongle)."
        else
            local iface
            for iface in "${dongle_ifaces[@]}"; do
                echo "$iface" | for_path "$driver_dir/unbind" tee "$driver_dir/unbind" >/dev/null
                echo "Dongle interface $iface released from $DRIVER."
            done
            echo "Note: $DRIVER stays loaded for your other Wi-Fi adapter(s);"
            echo "the rule takes full effect after a reboot."
        fi
    fi
}

do_remove() {
    if [ -f "$conf" ]; then
        for_path "$dir" rm -f "$conf"
        echo "Rule removed: $conf"
    else
        echo "No rule installed ($conf)."
    fi
    echo "Unplug and replug the dongle to use it as a Wi-Fi adapter again ($DRIVER)."
}

case "$cmd" in
    install) do_install ;;
    release) do_release ;;
    remove) do_remove ;;
    status) do_status ;;
esac
