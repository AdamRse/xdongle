#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware check of the system service (step 06), fully scripted:
#   1. install (scripts/install.sh) and start with the dongle plugged in;
#   2. stop on unplug, start again on replug (udev -> systemd);
#   3. pairing request without root (control socket);
#   4. controller connected, gamepad visible;
#   5. suspend / resume: dongle brought up again, controller reconnects;
#   6. restart after a crash (SIGKILL), stale socket replaced;
#   7. clean stop (controllers turned off).
# Instructions are shown in French; the user answers closed questions.
# Logs and answers go to outputs/ (summary in outputs/summary.txt).
#
# --warm: shorter run (install, controller, suspend, crash, stop) to check
# the init after the reset of a running firmware.
#
# Run it as a normal user; sudo is asked when needed.
set -euo pipefail

cd "$(dirname "$0")/.."
[[ $EUID -ne 0 ]] || { echo "Lance ce script sans sudo (il le demandera)."; exit 1; }
warm=0
[[ "${1:-}" != "--warm" ]] || warm=1

OUT="outputs"
mkdir -p "$OUT"
summary="$OUT/summary.txt"
: >"$summary"
t0="$(date +%s)"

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
active() { systemctl is-active --quiet xdongled.service; }

# wait_until <seconds> <command...>: poll every 0.5 s.
wait_until() {
    local end=$(($(date +%s) + $1))
    shift
    while ! "$@"; do
        [[ $(date +%s) -lt $end ]] || return 1
        sleep 0.5
    done
}

# check <key> <seconds> <command...>: automatic check, stored as ok/ko.
check() {
    local key="$1" secs="$2"
    shift 2
    if wait_until "$secs" "$@"; then record "$key" ok; else record "$key" ko; fi
}

log_has() { journal | grep -q -- "$1"; }
pad_visible() { grep -q 'Name="Microsoft' /proc/bus/input/devices; }
not_active() { ! active; }

finish() {
    journal >"$OUT/service-journal.log" 2>&1 || true
    record init_retries "$(grep -c 'trying again' "$OUT/service-journal.log" || true)"
    record service_failures "$(grep -c 'status=1/FAILURE' "$OUT/service-journal.log" || true)"
    /usr/local/bin/xdongled --probe >"$OUT/service-probe.log" 2>&1 || true
    systemd-analyze security xdongled.service >"$OUT/service-security.log" 2>&1 || true
    echo
    echo "Résultats dans $OUT/ (résumé : $summary)."
}
trap finish EXIT

say "Test du service Xdongle (étape 06)"
echo "Il faut : le dongle, une manette déjà appairée (ou à appairer), ~10 minutes."
echo "Le mot de passe sudo sera demandé."
sudo -v
if pgrep -x xdongled >/dev/null && ! active; then
    echo "Un xdongled lancé à la main tourne encore : arrête-le (Ctrl+C dans son terminal)."
    pause "Une fois arrêté,"
fi

# 1. Install.
say "1/7 Installation"
pause "Branche le dongle s'il ne l'est pas, puis"
if ./scripts/install.sh --accept-license 2>&1 | tee "$OUT/service-install.log"; then
    record install ok
else
    record install ko
    exit 1
fi
check started 20 log_has "dongle ready"

if [[ $warm -eq 0 ]]; then
# 2. Unplug / replug.
say "2/7 Débranchement / rebranchement"
pause "Débranche le dongle, puis"
check stop_on_unplug 20 not_active
t_replug="$(date +%s)"
pause "Rebranche le dongle, puis"
check start_on_replug 30 active
replug_ready() { sudo journalctl -u xdongled.service --since "@$t_replug" --no-pager -o cat | grep -q "dongle ready"; }
check ready_after_replug 30 replug_ready

# 3. Pairing without root.
say "3/7 Appairage sans sudo"
if /usr/local/bin/xdongled --pair >"$OUT/service-pair.log" 2>&1; then
    record pair_command ok
else
    record pair_command ko
fi
ask pair_led_blinks "La LED du dongle clignote-t-elle ?" || true
fi

# 4. Controller.
say "4/7 Manette"
echo "Allume la manette (bouton Xbox). Si elle n'a jamais été appairée avec Xdongle :"
echo "maintiens son petit bouton d'appairage jusqu'à ce que le logo clignote vite."
check controller_connected 60 log_has "connected (client"
check gamepad_visible 15 pad_visible
ask controller_logo_steady "Le logo Xbox de la manette est-il fixe (connectée) ?" || true

# 5. Suspend / resume.
say "5/7 Mise en veille"
echo "Le PC va se mettre en veille dans 5 s. Réveille-le ensuite (touche, souris ou"
echo "bouton d'alimentation), reviens ici, puis appuie sur le bouton Xbox de la manette."
sleep 5
t_sleep="$(date +%s)"
systemctl suspend || sudo systemctl suspend
sleep 5
pause "PC réveillé et manette rallumée ?"
resumed() {
    sudo journalctl -u xdongled.service --since "@$t_sleep" --no-pager -o cat |
        grep -q "system resumed\|dongle lost"
}
ready_after_resume() {
    sudo journalctl -u xdongled.service --since "@$t_sleep" --no-pager -o cat | grep -q "dongle ready"
}
connected_after_resume() {
    sudo journalctl -u xdongled.service --since "@$t_sleep" --no-pager -o cat | grep -q "connected (client"
}
check resume_detected 15 resumed
check ready_after_resume 30 ready_after_resume
check connected_after_resume 60 connected_after_resume
ask resume_controller_works "La manette fonctionne-t-elle (logo fixe) après la veille ?" || true

# 6. Crash.
say "6/7 Redémarrage après plantage (simulé)"
t_kill="$(date +%s)"
sudo systemctl kill -s KILL xdongled.service
sleep 1
check restart_after_kill 15 active
killed_ready() { sudo journalctl -u xdongled.service --since "@$t_kill" --no-pager -o cat | grep -q "dongle ready"; }
check ready_after_kill 30 killed_ready
if /usr/local/bin/xdongled --pair >>"$OUT/service-pair.log" 2>&1; then
    record pair_after_kill ok
else
    record pair_after_kill ko
fi

# 7. Clean stop.
say "7/7 Arrêt propre"
echo "Rallume la manette si elle est éteinte et attends que son logo soit fixe."
check controller_before_stop 60 pad_visible
sudo systemctl stop xdongled.service
ask stop_controller_off "La manette s'est-elle éteinte à l'arrêt du service ?" || true
echo "Redémarrage du service..."
sudo systemctl start xdongled.service
check started_again 30 active
say "Terminé."
