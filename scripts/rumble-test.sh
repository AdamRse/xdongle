#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware rumble check (step 08), fully scripted:
#   1. install the current build (scripts/install.sh), dongle plugged in,
#      service restarted in verbose mode (runtime drop-in, removed at exit);
#   2. controller connected, its gamepad found in /proc/bus/input/devices;
#   3. fftest (package "joystick"): strong rumble 5 s, then weak rumble 5 s;
#   4. optional: a game (Steam / SDL);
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
DROPIN="$DROPIN_DIR/rumble-test.conf"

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

finish() {
    journal >"$OUT/rumble-journal.log" 2>&1 || true
    record rumble_packets "$(grep -c ': rumble [0-9]*/[0-9]*' "$OUT/rumble-journal.log" || true)"
    record warnings "$(grep -ciE 'warn|rumble request lost' "$OUT/rumble-journal.log" || true)"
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

say "Test des vibrations Xdongle (étape 08)"
echo "Il faut : le dongle, une manette déjà appairée, ~3 minutes."
echo "Le mot de passe sudo sera demandé."
sudo -v

if ! command -v fftest >/dev/null; then
    echo "L'outil de test « fftest » (paquet joystick) est absent."
    if ask fftest_install "L'installer maintenant (sudo apt-get install joystick) ?"; then
        sudo apt-get install -y joystick >"$OUT/rumble-apt.log" 2>&1
    fi
    command -v fftest >/dev/null || { record fftest absent; exit 1; }
fi

say "1/4 Installation de la version en cours"
pause "Branche le dongle s'il ne l'est pas, puis"
if ./scripts/install.sh --accept-license >"$OUT/rumble-install.log" 2>&1; then
    record install ok
else
    record install ko
    tail -5 "$OUT/rumble-install.log"
    exit 1
fi
# Verbose logs (one line per rumble packet) for this test only.
sudo mkdir -p "$DROPIN_DIR"
printf '[Service]\nExecStart=\nExecStart=/usr/local/bin/xdongled -v\n' |
    sudo tee "$DROPIN" >/dev/null
sudo systemctl daemon-reload
sudo systemctl restart xdongled.service
check started 30 log_has "dongle ready"

say "2/4 Manette"
echo "Allume la manette (bouton Xbox) et attends que son logo soit fixe."
check controller_ready 60 log_has "controller ready"
check gamepad_visible 15 pad_visible
pad_visible || { echo "Manette virtuelle introuvable dans /proc/bus/input/devices."; exit 1; }
node="/dev/input/$(pad_node)"
record node "$node"

say "3/4 Vibrations (fftest)"
echo "Tiens la manette en main. Dans l'ordre :"
echo "  - après 2 à 3 s : vibration FORTE (côté gauche) pendant ~5 s ;"
echo "  - puis une pause ;"
echo "  - puis vibration LÉGÈRE (côté droit) pendant ~5 s."
echo "Les messages d'erreur de fftest sur d'autres effets (Sine, Spring…) sont normaux."
pause "Manette en main ?"
{ sleep 2; echo 4; sleep 9; echo 5; sleep 8; echo -1; } |
    sudo fftest "$node" >"$OUT/rumble-fftest.log" 2>&1 || true
ask strong_felt "La vibration FORTE a-t-elle eu lieu ?" || true
ask strong_stopped "S'est-elle arrêtée seule après ~5 s ?" || true
ask weak_felt "La vibration LÉGÈRE a-t-elle eu lieu ?" || true
ask weak_stopped "S'est-elle arrêtée seule après ~5 s ?" || true
ask input_ok "Les boutons et sticks marchent-ils toujours (aucune coupure) ?" || true

say "4/4 En jeu (facultatif)"
if ask game_test "Tester dans un jeu qui fait vibrer (Steam, émulateur…) ?"; then
    echo "Lance le jeu, provoque des vibrations (tir, choc…), puis reviens ici."
    pause "Fini ?"
    choose game_result "Résultat en jeu :" \
        "vibrations correctes" \
        "aucune vibration" \
        "vibrations qui ne s'arrêtent pas" \
        "vibrations saccadées ou en retard"
fi
