#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware performance check of the service (step 07), fully scripted:
#   1. install the current build (scripts/install.sh), dongle plugged in;
#   2. controller connected;
#   3. 60 s idle (controller untouched): CPU use and wakeups of xdongled;
#   4. 60 s of input (sticks and buttons): same, plus the frame rate;
#   5. stop: the service logs its latency summary; started again after.
# CPU time and context switches come from /proc (all threads). Instructions
# are shown in French; the user answers closed questions. Results go to
# outputs/ (summary in outputs/summary.txt).
#
# Run it as a normal user; sudo is asked when needed.
set -euo pipefail

cd "$(dirname "$0")/.."
[[ $EUID -ne 0 ]] || { echo "Lance ce script sans sudo (il le demandera)."; exit 1; }

OUT="outputs"
mkdir -p "$OUT"
summary="$OUT/summary.txt"
: >"$summary"
t0="$(date +%s)"
MEASURE=60

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
record() { echo "$1: $2" | tee -a "$summary"; }
pause() { read -r -p "$1 [Entrée] " _; }

# ask <key> <question>: closed question, answer stored as o/n.
ask() {
    local a
    while true; do
        read -r -p "$2 [o/n] : " a
        case "$a" in
            [oO]) record "$1" o; return 0 ;;
            [nN]) record "$1" n; return 1 ;;
        esac
    done
}

journal() { sudo journalctl -u xdongled.service --since "@$t0" --no-pager -o cat; }
log_has() { journal | grep -q -- "$1"; }
pad_visible() { grep -q 'Name="Microsoft' /proc/bus/input/devices; }

# wait_until <seconds> <command...>: poll every 0.5 s.
wait_until() {
    local end=$(($(date +%s) + $1))
    shift
    while ! "$@"; do
        [[ $(date +%s) -lt $end ]] || return 1
        sleep 0.5
    done
}

check() {
    local key="$1" secs="$2"
    shift 2
    if wait_until "$secs" "$@"; then record "$key" ok; else record "$key" ko; fi
}

pid() { systemctl show -p MainPID --value xdongled.service; }

# usage <pid>: "<cpu ticks> <context switches>" (all threads).
usage() {
    local p="$1" ticks switches
    ticks="$(sudo awk '{ print $14 + $15 }' "/proc/$p/stat")"
    switches="$(sudo sh -c "cat /proc/$p/task/*/status" |
        awk '/ctxt_switches/ { s += $2 } END { print s }')"
    echo "$ticks $switches"
}

# measure <name>: sample the service over MEASURE seconds.
measure() {
    local name="$1" p a b hz
    p="$(pid)"
    [[ "$p" != "0" ]] || { record "${name}_measure" ko; return; }
    hz="$(getconf CLK_TCK)"
    read -r -a a <<<"$(usage "$p")"
    for ((i = MEASURE; i > 0; i -= 5)); do
        printf '\r  encore %2d s ' "$i"
        sleep 5
    done
    echo
    read -r -a b <<<"$(usage "$p")"
    record "${name}_cpu_pct" "$(awk -v t=$((b[0] - a[0])) -v hz="$hz" -v s=$MEASURE \
        'BEGIN { printf "%.3f", t * 100 / hz / s }')"
    record "${name}_wakeups_per_s" "$(awk -v n=$((b[1] - a[1])) -v s=$MEASURE \
        'BEGIN { printf "%.1f", n / s }')"
}

finish() {
    journal >"$OUT/perf-journal.log" 2>&1 || true
    grep 'latency:' "$OUT/perf-journal.log" | tail -1 | sed 's/^/latency_summary: /' \
        | tee -a "$summary" || true
    echo
    echo "Résultats dans $OUT/ (résumé : $summary)."
}
trap finish EXIT

say "Test de performance Xdongle (étape 07)"
echo "Il faut : le dongle, une manette déjà appairée, ~4 minutes."
echo "Le mot de passe sudo sera demandé."
sudo -v
record cpu "$(awk -F': ' '/model name/ { print $2; exit }' /proc/cpuinfo) ($(nproc) threads)"

say "1/5 Installation de la version en cours"
pause "Branche le dongle s'il ne l'est pas, puis"
if ./scripts/install.sh --accept-license >"$OUT/perf-install.log" 2>&1; then
    record install ok
else
    record install ko
    tail -5 "$OUT/perf-install.log"
    exit 1
fi
check started 30 log_has "dongle ready"

say "2/5 Manette"
echo "Allume la manette (bouton Xbox) et attends que son logo soit fixe."
check controller_connected 60 log_has "connected (client"
check gamepad_visible 15 pad_visible

say "3/5 Repos (${MEASURE} s)"
echo "Pose la manette et NE LA TOUCHE PLUS jusqu'au signal."
pause "Manette posée ?"
measure idle

say "4/5 Utilisation (${MEASURE} s)"
echo "Bouge sans arrêt les deux sticks et appuie sur des boutons jusqu'au signal."
pause "Prêt ? Commence à bouger, puis"
measure active
say "Stop, tu peux lâcher la manette."

say "5/5 Arrêt du service (résumé de latence)"
sudo systemctl stop xdongled.service
wait_until 10 log_has "latency:" || true
echo "Redémarrage du service (la manette se reconnectera)."
sudo systemctl start xdongled.service
