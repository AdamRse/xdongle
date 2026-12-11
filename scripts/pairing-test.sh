#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware check of controller pairing (step 03), fully scripted so that no
# step can be missed: for each trial it starts xdongled with logs, asks it to
# pair, checks with the computer's own Wi-Fi card that the dongle beacon is
# on the air, waits for a controller, stops the service and keeps every
# output in one directory.
#
# Before the trials it keeps the kernel driver mt76x2u away from the dongle
# (it applies its own ROM patch and firmware to the chip, which xone and xow
# both prevent) and has the dongle replugged so that the chip starts cold.
#
# Trials: "a" = default (channel scan while pairing), "b" = --no-pair-scan.
# Run it as a normal user: it builds the release binary, then restarts
# itself with sudo (the service needs root until step 06).
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ $EUID -ne 0 ]]; then
    echo "building xdongled (release)..."
    cargo build -q --release
    exec sudo "$0" "$@"
fi

readonly READY_TIMEOUT=40
readonly PAIR_WAIT=65
readonly AFTER_CONNECT=15

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]   (builds, then asks for sudo)

Run the pairing trials and store logs in the output directory.

Options:
  --bin <file>      xdongled binary (default: target/release/xdongled)
  --out <dir>       output directory (default: outputs)
  --iface <name>    Wi-Fi card used to look for the dongle beacon
                    (default: first managed interface not named wlx*)
  --trials <list>   trials to run, among a and b (default: ab)
  -h, --help        show this help
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

BIN="target/release/xdongled"
OUT="outputs"
IFACE=""
TRIALS="ab"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --bin) BIN="${2:?}"; shift 2 ;;
        --out) OUT="${2:?}"; shift 2 ;;
        --iface) IFACE="${2:?}"; shift 2 ;;
        --trials) TRIALS="${2:?}"; shift 2 ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done

[[ -x "$BIN" ]] || die "$BIN not found: run \`cargo build --release\` first"
[[ "$TRIALS" =~ ^[ab]+$ ]] || die "--trials takes a and/or b"
if [[ -z "$IFACE" ]] && command -v iw >/dev/null; then
    IFACE=$(iw dev | awk '$1 == "Interface" && $2 !~ /^wlx/ { print $2; exit }')
fi
mkdir -p "$OUT"

owner="${SUDO_USER:-}"
give_back() {
    [[ -n "$owner" ]] && chown -R "$owner:" "$OUT" 2>/dev/null || true
}

# Sysfs directory of the plugged dongle, empty if none.
dongle_dev() {
    local d
    for d in /sys/bus/usb/devices/*; do
        [[ -f "$d/idVendor" ]] || continue
        [[ "$(<"$d/idVendor")" == 045e ]] || continue
        case "$(<"$d/idProduct")" in 02e6 | 02fe) echo "$d"; return ;; esac
    done
}

# Kernel drivers bound to the dongle interfaces ("none" if free).
dongle_drivers() {
    local dev="$1" i out=""
    for i in "$dev":*; do
        [[ -L "$i/driver" ]] && out+="$(basename "$(readlink "$i/driver")") "
    done
    echo "${out:-none}"
}

keep_kernel_driver_away() {
    local dev drivers i
    # Rule + unload (undo: scripts/mt76x2u-guard.sh remove).
    scripts/mt76x2u-guard.sh install | grep -v '^Now unplug' || true
    echo
    echo ">>> UNPLUG the dongle, wait 3 s, PLUG it back in, then press Enter."
    read -r
    for ((i = 0; i < 15; i++)); do
        dev=$(dongle_dev)
        [[ -n "$dev" ]] && break
        sleep 1
    done
    [[ -n "$dev" ]] || die "dongle not found after replug"
    sleep 2
    drivers=$(dongle_drivers "$dev")
    echo "kernel driver on the dongle: $drivers"
    echo "kernel driver on the dongle after replug: $drivers" >>"$summary"
}

summary="$OUT/summary.txt"
{
    echo "date: $(date -Iseconds)"
    echo "kernel: $(uname -r)"
    echo "binary: $("$BIN" --version 2>&1)"
    echo "commit: $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
    echo "wifi card: ${IFACE:-none}"
} >"$summary"
keep_kernel_driver_away

# Wait until the log contains a pattern or the process ends.
wait_for() {
    local log="$1" pattern="$2" timeout="$3" pid="$4" i
    for ((i = 0; i < timeout; i++)); do
        grep -qE "$pattern" "$log" && return 0
        kill -0 "$pid" 2>/dev/null || return 1
        sleep 1
    done
    return 1
}

# Look for the dongle beacon with the computer's own Wi-Fi card.
check_beacon() {
    local trial="$1" mac="$2" file="$OUT/iw-$trial.txt"
    if [[ -z "$IFACE" ]]; then
        echo "no Wi-Fi card found: beacon not checked" | tee "$file"
        return
    fi
    if ! iw dev "$IFACE" scan >"$file.full" 2>&1; then
        sleep 3
        if ! iw dev "$IFACE" scan >"$file.full" 2>&1; then
            echo "scan failed: $(head -1 "$file.full")" | tee "$file"
            rm -f "$file.full"
            echo ">> beacon not checked (Wi-Fi scan failed)"
            return
        fi
    fi
    {
        echo "networks seen: $(grep -c '^BSS ' "$file.full" || true)"
        grep -i -A25 "^BSS $mac" "$file.full" || echo "dongle $mac NOT seen"
    } >"$file"
    # The full scan lists the neighbours' networks: not kept.
    rm -f "$file.full"
    if grep -q "NOT seen" "$file"; then
        echo ">> beacon of the dongle NOT seen by $IFACE"
    else
        echo ">> beacon of the dongle seen by $IFACE: $(grep -m1 -E 'freq|primary channel' "$file" | xargs)"
    fi
}

run_trial() {
    local trial="$1" extra=() label log pid mac result led trial_start
    case "$trial" in
        a) label="default (channel scan)" ;;
        b) label="fixed channel (--no-pair-scan)"; extra=(--no-pair-scan) ;;
    esac
    log="$OUT/log-$trial.txt"
    echo
    echo "=== Trial $trial: $label ==="
    echo "Turn the controller OFF (hold its Xbox button ~6 s), then press Enter."
    read -r _

    trial_start=$(date '+%Y-%m-%d %H:%M:%S')
    "$BIN" -v "${extra[@]}" --capture "$OUT/capture-$trial.txt" >"$log" 2>&1 &
    pid=$!
    echo "starting the dongle..."
    if ! wait_for "$log" "dongle ready" "$READY_TIMEOUT" "$pid"; then
        echo ">> the service did not start, see $log:"
        tail -5 "$log"
        kill -INT "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
        echo "trial $trial: service did not start" >>"$summary"
        return
    fi
    mac=$(grep -oE 'address ([0-9a-f]{2}:){5}[0-9a-f]{2}' "$log" | head -1 | cut -d' ' -f2)

    echo
    echo "Dongle ready. Look at the dongle LED now:"
    echo "  o = off   b = blinking   s = solid on"
    read -r -p "LED state [o/b/s]: " led
    echo "trial $trial: LED after start = ${led:-?}" >>"$summary"

    kill -USR1 "$pid"
    echo
    echo ">> PAIRING ON. Now: turn the controller on and HOLD its small pairing"
    echo ">> button (top edge, next to the USB port) until the logo blinks FAST."
    echo
    sleep 8
    check_beacon "$trial" "$mac"

    echo "waiting up to $PAIR_WAIT s for the controller..."
    if wait_for "$log" "connected \(client|no controller paired" "$PAIR_WAIT" "$pid" &&
        grep -q "connected (client" "$log"; then
        result="controller connected"
        echo ">> $result, recording ${AFTER_CONNECT} s of data"
        sleep "$AFTER_CONNECT"
    elif grep -q "controller .* paired" "$log"; then
        result="paired but not connected"
    else
        result="no controller"
    fi
    echo ">> trial $trial: $result"
    echo "trial $trial ($label): $result" >>"$summary"

    kill -INT "$pid" 2>/dev/null || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        kill -0 "$pid" 2>/dev/null || break
        sleep 1
    done
    kill -KILL "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true

    # Kernel messages about USB / mt76 during the trial (driver conflicts).
    journalctl -k --no-pager --since "$trial_start" 2>/dev/null |
        grep -iE 'mt76|usb' | tail -40 >"$OUT/kernel-$trial.txt" || true
}

trap give_back EXIT
for ((n = 0; n < ${#TRIALS}; n++)); do
    run_trial "${TRIALS:n:1}"
done

echo
echo "Done. Results in $OUT/:"
ls "$OUT"
echo
cat "$summary"
