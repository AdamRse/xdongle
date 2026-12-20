#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware check of B01 (dongle stuck: slow boot and resume). Two phases:
#   scripts/sleep-boot-test.sh                 build + install the package,
#       check the dongle init, then 3 suspend/resume cycles (woken up by the
#       RTC alarm), each checked for USB errors and for the service.
#   scripts/sleep-boot-test.sh --after-reboot  run after a reboot or a full
#       shutdown: kernel boot time, USB errors, firmware restart path.
# Instructions are shown in French; the user answers closed questions.
# Results: outputs/summary.txt (appended), one file per step in outputs/.
#
# Run it as a normal user; sudo is asked when needed.
set -euo pipefail

cd "$(dirname "$0")/.."
[[ $EUID -ne 0 ]] || { echo "Lance ce script sans sudo (il le demandera)."; exit 1; }

readonly VID_PID="045e:02e6"
readonly CYCLES=3
readonly SLEEP_SECONDS=25
OUT="outputs"
mkdir -p "$OUT"
summary="$OUT/summary.txt"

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

# choose <key> <question> <choice...>: numbered choice, stored as its text.
choose() {
    local key="$1" q="$2" a i
    shift 2
    echo "$q"
    for ((i = 1; i <= $#; i++)); do echo "  $i) ${!i}"; done
    while true; do
        read -r -p "Choix : " a
        if [[ "$a" =~ ^[0-9]+$ ]] && ((a >= 1 && a <= $#)); then
            record "$key" "${!a}"
            return 0
        fi
    done
}

dongle_present() { lsusb -d "$VID_PID" >/dev/null 2>&1; }

# USB enumeration errors in the kernel log since <since>.
usb_errors() {
    journalctl -k --no-pager -o cat --since "$1" 2>/dev/null |
        grep -cE 'device descriptor read|not accepting address|Timeout while waiting for setup device' || true
}

wait_service() { # <seconds>
    local i
    for ((i = 0; i < $1; i++)); do
        systemctl is-active --quiet xdongled.service && return 0
        sleep 1
    done
    return 1
}

lpm_state() {
    local d
    for d in /sys/bus/usb/devices/*; do
        [[ -f "$d/idVendor" && "$(cat "$d/idVendor")" == 045e && "$(cat "$d/idProduct")" == 02e6 ]] || continue
        cat "$d/power/usb2_hardware_lpm" 2>/dev/null || echo "absent"
        return
    done
    echo "dongle absent"
}

after_reboot() {
    local f="$OUT/boot-$(date +%H%M%S).txt"
    say "Contrôle après redémarrage"
    choose boot_type "Comment l'ordinateur a-t-il été relancé ?" \
        "Redémarrer (à chaud)" "Arrêter puis rallumer"
    {
        echo "== systemd-analyze"
        systemd-analyze 2>&1 | head -2
        echo "== previous boot: end of xdongled"
        journalctl -b -1 -u xdongled --no-pager -o short-monotonic 2>/dev/null | tail -8
        echo "== this boot: xdongled"
        journalctl -b -u xdongled --no-pager -o short-monotonic 2>/dev/null | head -40
        echo "== this boot: kernel usb errors"
        journalctl -b -k --no-pager -o cat 2>/dev/null |
            grep -E 'device descriptor read|not accepting address|setup device command' | head -20 ||
            true
    } >"$f" 2>&1
    record boot_kernel "$(systemd-analyze 2>/dev/null | head -1 | grep -oE '[0-9.min ]+s \(kernel\)' || echo '?')"
    record boot_usb_errors "$(journalctl -b -k --no-pager -o cat 2>/dev/null |
        grep -cE 'device descriptor read|not accepting address|setup device command' || true)"
    record boot_dongle_present "$(dongle_present && echo o || echo n)"
    record boot_service_active "$(systemctl is-active xdongled.service 2>/dev/null || true)"
    record boot_prev_stopped "$(journalctl -b -1 -u xdongled --no-pager -o cat 2>/dev/null |
        grep -c 'dongle stopped' || true)"
    record boot_fw_reset "$(journalctl -b -u xdongled --no-pager -o cat 2>/dev/null |
        grep -c 'already running' || true)"
    record boot_init_failed "$(journalctl -b -u xdongled --no-pager -o cat 2>/dev/null |
        grep -cE 'initialisation failed|does not answer' || true)"
    ask boot_desktop_fast "Le bureau s'est-il affiché rapidement (écrans allumés sans longue attente) ?" || true
    echo "Détails : $f"
    say "Terminé. Dis à l'agent : « résultats dans outputs »."
    if [[ "$(grep -c '^boot_type' "$summary")" -lt 2 ]]; then
        echo "Si ce n'est pas encore fait, refais le test avec l'autre type de relance"
        echo "(redémarrer / arrêter puis rallumer), puis relance :"
        echo "  scripts/sleep-boot-test.sh --after-reboot"
    fi
}

if [[ "${1:-}" == "--after-reboot" ]]; then
    after_reboot
    exit 0
fi

: >"$summary"
record date "$(date -Iseconds)"

# 1. The dongle must enumerate: a stuck one only comes back after a power cut.
say "1. Dongle"
if ! dongle_present; then
    echo "Le dongle n'est pas reconnu par le système (bloqué)."
    pause "Débranche le dongle, attends 10 secondes, rebranche-le, puis appuie sur Entrée."
    sleep 5
fi
if dongle_present; then
    record dongle_present o
else
    record dongle_present n
    echo "Toujours absent. Essaie : arrêter le PC, débrancher sa prise 30 s, rallumer,"
    echo "puis relance ce script. (Sinon : dongle ou port USB défaillant ?)"
    echo "Dis à l'agent : « résultats dans outputs »."
    exit 1
fi

# 2. Build and install the package (same version: dpkg -i reinstalls).
say "2. Construction et installation du paquet (sudo demandé)"
scripts/build-deb.sh >"$OUT/build.txt" 2>&1 || { record build échec; tail -5 "$OUT/build.txt"; exit 1; }
deb="$(ls -t target/deb/xdongle_*_amd64.deb | head -1)"
sudo dpkg -i "$deb" >"$OUT/install.txt" 2>&1 || { record install échec; tail -5 "$OUT/install.txt"; exit 1; }
record install ok
# Apply the new udev rule (LPM off) and start the service.
sudo udevadm control --reload-rules
sudo udevadm trigger --action=add --subsystem-match=usb --attr-match=idVendor=045e --attr-match=idProduct=02e6
if wait_service 20; then record service_start ok; else record service_start échec; fi
sleep 3
record lpm "$(lpm_state)"
journalctl -u xdongled --no-pager -o short-monotonic --since "-2min" >"$OUT/init.txt" 2>&1 || true
record init_failed "$(grep -cE 'initialisation failed|does not answer' "$OUT/init.txt" || true)"

say "Manette (facultatif)"
echo "Allume une manette déjà appairée (bouton Guide) et attends 10 secondes."
choose pad_before "La manette est-elle connectée (logo fixe) ?" \
    "oui" "non" "pas de manette pour ce test"

# 3. Suspend/resume cycles through systemd (the sleep hook must run), woken
# up by the RTC alarm.
say "3. Veille / réveil × $CYCLES (automatique)"
echo "L'ordinateur va se mettre en veille puis se réveiller seul après ~${SLEEP_SECONDS} s."
echo "S'il ne se réveille pas seul : appuie sur une touche ou le bouton d'alimentation."
echo "Au réveil, regarde le temps que met le bureau à revenir."
pause "Prêt ?"
for ((c = 1; c <= CYCLES; c++)); do
    since="$(date '+%Y-%m-%d %H:%M:%S')"
    echo "Cycle $c/$CYCLES : mise en veille…"
    sudo rtcwake -m no -s "$SLEEP_SECONDS" >/dev/null
    systemctl suspend
    # Wait for the resume (kernel log), then for the end of the sleep job.
    for ((i = 0; i < 300; i++)); do
        journalctl -k --no-pager -o cat --since "$since" 2>/dev/null |
            grep -q 'PM: suspend exit' && break
        sleep 1
    done
    while systemctl is-active --quiet systemd-suspend.service; do sleep 1; done
    if wait_service 20; then active=o; else active=n; fi
    f="$OUT/sleep-$c.txt"
    {
        echo "== xdongled"
        journalctl -u xdongled --no-pager -o short-monotonic --since "$since" 2>/dev/null
        echo "== kernel usb"
        journalctl -k --no-pager -o short-monotonic --since "$since" 2>/dev/null |
            grep -E 'usb 1-|PM: suspend|descriptor|not accepting' | head -40 || true
    } >"$f" 2>&1
    record "sleep${c}_usb_errors" "$(usb_errors "$since")"
    record "sleep${c}_service_after" "$active"
    record "sleep${c}_hook_stop" "$(grep -c 'dongle stopped' "$f" || true)"
    record "sleep${c}_init_failed" "$(grep -cE 'initialisation failed|does not answer' "$f" || true)"
    ask "sleep${c}_desktop_fast" "Cycle $c : le bureau est-il revenu en moins de 5 secondes ?" || true
done

if ! grep -q 'pad_before: pas de manette' "$summary"; then
    echo "Appuie sur le bouton Guide de la manette et attends 10 secondes."
    ask pad_after "La manette s'est-elle reconnectée ?" || true
fi

say "4. Redémarrages"
echo "Étape suivante (deux fois) :"
echo "  a) Redémarre l'ordinateur (Redémarrer), puis lance :"
echo "       scripts/sleep-boot-test.sh --after-reboot"
echo "  b) Arrête l'ordinateur, rallume-le, puis relance la même commande."
echo "Résultats de cette première partie : $summary"
