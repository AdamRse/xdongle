#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware non-regression check of step 09 (models) with an Xbox One /
# One S controller, fully scripted:
#   1. install the current build (scripts/install.sh), dongle plugged in,
#      service restarted in verbose mode (runtime drop-in, removed at exit);
#   2. controller on: gamepad created after IDENTIFY, without Share nor
#      paddles, no IDENTIFY timeout;
#   3. buttons, Guide, sticks still reach the gamepad;
#   4. controller off then on: gamepad removed and created again;
#   5. journal kept, service back to normal.
# Instructions are shown in French; the user answers closed questions.
# Results go to outputs/ (summary in outputs/summary.txt).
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
DROPIN_DIR="/run/systemd/system/xdongled.service.d"
DROPIN="$DROPIN_DIR/model-test.conf"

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

# choose <key> <question> <choice...>: numbered choice, stored as its number.
choose() {
    local key="$1" q="$2" a i
    shift 2
    echo "$q"
    for ((i = 1; i <= $#; i++)); do echo "  $i) ${!i}"; done
    while true; do
        read -r -p "Choix : " a
        if [[ "$a" =~ ^[0-9]+$ ]] && ((a >= 1 && a <= $#)); then
            record "$key" "$a"
            return
        fi
    done
}

journal() { sudo journalctl -u xdongled.service --since "@$t0" --no-pager -o short-precise; }
log_has() { journal | grep -q -- "$1"; }

# Event node of the virtual gamepad (eventN), empty if none.
pad_node() {
    awk '/^I:/ { pad = 0 }
         /^N: Name="Microsoft/ { pad = 1 }
         pad && /^H: Handlers=/ {
             sub(/^H: Handlers=/, "")
             for (i = 1; i <= NF; i++) if ($i ~ /^event[0-9]+$/) { print $i; exit }
         }' /proc/bus/input/devices
}
pad_visible() { [[ -n "$(pad_node)" ]]; }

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

count_log() { journal | grep -c -- "$1" || true; }
created_count() { count_log 'gamepad ".*" created'; }
created_twice() { [[ $(created_count) -ge 2 ]]; }

finish() {
    journal >"$OUT/model-journal.log" 2>&1 || true
    local j="$OUT/model-journal.log"
    record created_lines "$(grep -c 'gamepad ".*" created' "$j" || true)"
    record share_or_paddles "$(grep -cE 'created.*(Share|paddles)' "$j" || true)"
    record identify_timeouts "$(grep -c 'no IDENTIFY within' "$j" || true)"
    record warnings "$(grep -ciE 'warn' "$j" || true)"
    grep -E 'gamepad ".*" created|controller ready|turned off|removed' "$j" >"$OUT/model-events.txt" || true
    if [[ -f "$DROPIN" ]]; then
        echo "Retour du service en mode normal."
        sudo rm -f "$DROPIN"
        sudo systemctl daemon-reload
        sudo systemctl restart xdongled.service || true
    fi
    echo
    echo "Résultats dans $OUT/ (résumé : $summary)."
}
trap finish EXIT

say "Test de non-régression Xdongle (étape 09, manette One S)"
echo "Il faut : le dongle, ta manette déjà appairée, ~3 minutes."
echo "Le mot de passe sudo sera demandé."
sudo -v

say "1/4 Installation de la version en cours"
echo "Éteins la manette si elle est allumée (bouton Xbox appuyé ~6 s)."
pause "Branche le dongle s'il ne l'est pas, puis"
if ./scripts/install.sh --accept-license >"$OUT/model-install.log" 2>&1; then
    record install ok
else
    record install ko
    tail -5 "$OUT/model-install.log"
    exit 1
fi
# Verbose logs (buttons) for this test only.
sudo mkdir -p "$DROPIN_DIR"
printf '[Service]\nExecStart=\nExecStart=/usr/local/bin/xdongled -v\n' |
    sudo tee "$DROPIN" >/dev/null
sudo systemctl daemon-reload
sudo systemctl restart xdongled.service
check started 30 log_has "dongle ready"

say "2/4 Connexion"
echo "Allume la manette (bouton Xbox) et attends que son logo soit fixe."
check controller_ready 60 log_has "controller ready"
check gamepad_created 15 log_has 'gamepad ".*" created'
check gamepad_visible 15 pad_visible
pad_visible || { echo "Manette virtuelle introuvable dans /proc/bus/input/devices."; exit 1; }
record node "/dev/input/$(pad_node)"

say "3/4 Boutons"
echo "Appuie une fois sur A, puis sur le bouton Xbox (brièvement)."
check button_a 30 log_has "buttons \([^ ]*+\)\?A[+ ]"
check guide 30 log_has "Guide pressed"
echo "Bouge les deux sticks et appuie sur les deux gâchettes."
ask input_ok "La manette marche-t-elle normalement (rien de bloqué, aucune coupure) ?" || true

say "4/4 Extinction puis rallumage"
echo "Éteins la manette : bouton Xbox appuyé ~6 s, jusqu'à extinction du logo."
check gamepad_removed 30 log_has "gamepad removed"
echo "Rallume-la (bouton Xbox) et attends que son logo soit fixe."
check gamepad_recreated 60 created_twice
ask reconnect_ok "La manette marche-t-elle de nouveau (appuie sur quelques boutons) ?" || true

if ask game_test "Tester rapidement dans un jeu ou Steam (facultatif) ?"; then
    echo "Lance le jeu, joue un peu, puis reviens ici."
    pause "Fini ?"
    choose game_result "Résultat :" \
        "manette reconnue, tout marche" \
        "manette non reconnue" \
        "boutons mal attribués ou bouton fantôme"
fi
