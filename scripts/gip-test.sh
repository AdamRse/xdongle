#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware check of the GIP protocol (step 04), fully scripted:
#   1. reconnection of an already paired controller: handshake (controller
#      LED steady), buttons, Guide, battery, power off at service stop;
#   2. pairing with the pairing buttons (dongle + controller).
# Instructions are shown in French; the user answers closed questions.
# Logs, captures and answers go to the output directory (default outputs/).
#
# Run it as a normal user: it builds the release binary, then restarts
# itself with sudo (the service needs root until step 06).
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ $EUID -ne 0 ]]; then
    echo "Compilation de xdongled (release)..."
    cargo build -q --release
    exec sudo "$0" "$@"
fi

BIN="target/release/xdongled"
OUT="outputs"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --bin) BIN="${2:?}"; shift 2 ;;
        --out) OUT="${2:?}"; shift 2 ;;
        -h | --help)
            echo "Usage: $(basename "$0") [--bin <xdongled>] [--out <dir>]"
            exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
[[ -x "$BIN" ]] || { echo "error: $BIN not found" >&2; exit 1; }
mkdir -p "$OUT"
summary="$OUT/summary.txt"
owner="${SUDO_USER:-}"
pid=""

cleanup() {
    if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
        kill -INT "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
    [[ -n "$owner" ]] && chown -R "$owner:" "$OUT" 2>/dev/null || true
}
trap cleanup EXIT

note() { echo "$*" | tee -a "$summary"; }

say() {
    echo
    echo ">>> $*"
}

pause() {
    read -r -p "    (Entrée pour continuer) " _
}

# Closed question: records "<key>: o|n".
ask() {
    local key="$1" question="$2" a
    while true; do
        read -r -p "    $question [o/n] : " a
        case "$a" in
            o | O) note "$key: o"; return 0 ;;
            n | N) note "$key: n"; return 1 ;;
        esac
    done
}

# Wait until the log (from line $start) matches a pattern; 0 if found.
wait_log() {
    local log="$1" start="$2" pattern="$3" timeout="$4" i
    for ((i = 0; i < timeout; i++)); do
        tail -n "+$start" "$log" | grep -qE "$pattern" && return 0
        kill -0 "$pid" 2>/dev/null || return 1
        sleep 1
    done
    return 1
}

lines() { wc -l <"$1"; }

start_service() {
    local trial="$1"
    log="$OUT/gip-$trial.log"
    "$BIN" -v --capture "$OUT/gip-$trial-capture.txt" >"$log" 2>&1 &
    pid=$!
    if ! wait_log "$log" 1 "dongle ready" 40; then
        note "$trial service: pas prêt (voir $log)"
        tail -5 "$log"
        exit 1
    fi
    echo "    Service démarré."
}

stop_service() {
    kill -INT "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pid=""
}

# Ask for a button and look for it in the logs.
check_button() {
    local name="$1" label="$2" pattern="$3" start
    # Other buttons may be held at the same time (e.g. "buttons A+RB").
    start=$(($(lines "$log") + 1))
    echo "    Appuie sur $label puis relâche-le."
    if wait_log "$log" "$start" "$pattern" 20; then
        echo "    ✔ $label détecté"
        note "1 bouton $name: ok"
    else
        echo "    ✘ $label non détecté"
        note "1 bouton $name: absent"
    fi
}

{
    echo "date: $(date -Iseconds)"
    echo "kernel: $(uname -r)"
    echo "binary: $("$BIN" --version 2>&1)"
    echo "commit: $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
} >"$summary"
since=$(date '+%Y-%m-%d %H:%M:%S')

# The kernel Wi-Fi driver must not touch the chip (step 03).
guard=$(scripts/mt76x2u-guard.sh status 2>&1 || true)
if grep -q 'rule: *not installed' <<<"$guard" ||
    grep -qE 'dongle interfaces bound: [1-9]' <<<"$guard"; then
    scripts/mt76x2u-guard.sh install >/dev/null
    say "Débranche le dongle, attends 3 s, rebranche-le."
    pause
    sleep 3
fi
scripts/mt76x2u-guard.sh status >>"$summary" 2>&1 || true

echo
echo "=== Test 1 : manette déjà appairée ==="
say "Éteins la manette : maintiens le bouton Xbox ~6 s jusqu'à ce qu'il s'éteigne."
pause
start_service 1
start=$(($(lines "$log") + 1))
say "Allume la manette (appui court sur le bouton Xbox) et regarde son bouton."
if wait_log "$log" "$start" "controller ready" 45; then
    echo "    ✔ Le service a terminé la poignée de main."
    note "1 handshake: ok"
    sleep 2
    ask "1 led fixe" "Le bouton Xbox de la manette est-il maintenant allumé fixe (il ne clignote plus) ?" || true
    check_button A "A" "buttons (.*\\+)?A(\\+|$)"
    check_button B "B" "buttons (.*\\+)?B(\\+|$)"
    check_button X "X" "buttons (.*\\+)?X(\\+|$)"
    check_button Y "Y" "buttons (.*\\+)?Y(\\+|$)"
    check_button LB "LB (gâchette haute gauche)" "buttons (.*\\+)?LB(\\+|$)"
    check_button Menu "Menu (☰, à droite du bouton Xbox)" "buttons (.*\\+)?Menu(\\+|$)"
    check_button Up "la croix vers le haut" "buttons (.*\\+)?Up(\\+|$)"
    check_button Guide "le bouton Xbox (appui court)" "Guide pressed"
    if grep -qE "batter|charge kit|no battery" "$log"; then note "1 batterie: ok"; else note "1 batterie: absent"; fi
    say "Le script va arrêter le service. Regarde le bouton Xbox de la manette."
    pause
    stop_service
    sleep 2
    ask "1 extinction" "La manette s'est-elle éteinte (bouton Xbox éteint) ?" || true
else
    echo "    ✘ Pas de poignée de main dans les 45 s."
    note "1 handshake: echec"
    ask "1 manette connue" "La manette était-elle déjà utilisée avec ce dongle (tests précédents) ?" || true
    stop_service
fi

echo
echo "=== Test 2 : appairage par les boutons ==="
say "Éteins la manette (maintiens le bouton Xbox ~6 s)."
pause
start_service 2
start=$(($(lines "$log") + 1))
say "1) Appuie brièvement sur le bouton du dongle : sa LED clignote.
    2) Allume la manette, puis maintiens son petit bouton d'appairage (sur la
       tranche, près du port USB) jusqu'à ce que le bouton Xbox clignote vite."
if wait_log "$log" "$start" "controller ready" 75; then
    echo "    ✔ Manette appairée et prête."
    note "2 handshake: ok"
    grep -q "controller .* paired" "$log" && note "2 pair_req: ok" || note "2 pair_req: absent"
    sleep 2
    ask "2 led fixe" "Le bouton Xbox de la manette est-il allumé fixe ?" || true
else
    echo "    ✘ Pas de manette prête dans les 75 s."
    note "2 handshake: echec"
    ask "2 led dongle" "La LED du dongle clignotait-elle après l'appui sur son bouton ?" || true
fi
stop_service

journalctl -k --no-pager --since "$since" 2>/dev/null |
    grep -iE 'usb|mt76|045e' | tail -40 >"$OUT/kernel.log" || true
echo
echo "Terminé. Résultats dans $OUT/ (résumé : $summary)."
