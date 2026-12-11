#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware check of the uinput gamepad (step 05), fully scripted:
#   1. gamepad created when the controller connects (identity, rights);
#   2. RB released at rest (step 04 open point);
#   3. buttons, Guide, sticks (Y direction), triggers, D-pad seen by evtest;
#   4. optional game test (Steam/SDL);
#   5. gamepad removed when the controller turns off and at service stop.
# Instructions are shown in French; the user answers closed questions.
# Logs and answers go to the output directory (default outputs/).
#
# Run it as a normal user: it builds the release binary, then restarts
# itself with sudo (the service needs root until step 06).
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ $EUID -ne 0 ]]; then
    if ! command -v evtest >/dev/null; then
        echo "evtest (outil de test des manettes) n'est pas installé."
        read -r -p "Lancer « sudo apt install evtest » ? [o/n] : " a
        [[ "$a" == [oO] ]] || { echo "evtest est nécessaire, arrêt."; exit 1; }
        sudo apt install -y evtest
    fi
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
command -v evtest >/dev/null || { echo "error: evtest not installed" >&2; exit 1; }
mkdir -p "$OUT"
summary="$OUT/summary.txt"
owner="${SUDO_USER:-}"
pid=""
evpid=""
log="$OUT/uinput-service.log"
evlog="$OUT/uinput-evtest.log"

stop_evtest() {
    if [[ -n "$evpid" ]]; then
        kill "$evpid" 2>/dev/null || true
        wait "$evpid" 2>/dev/null || true
        evpid=""
    fi
}

cleanup() {
    stop_evtest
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

lines() { wc -l <"$1"; }

# Wait until a file (from line $start) matches a pattern; 0 if found.
wait_file() {
    local file="$1" start="$2" pattern="$3" timeout="$4" i
    for ((i = 0; i < timeout; i++)); do
        tail -n "+$start" "$file" | grep -qE "$pattern" && return 0
        kill -0 "$pid" 2>/dev/null || return 1
        sleep 1
    done
    return 1
}

# Event node of the virtual gamepad (empty if none).
gamepad_node() {
    awk '/^N: Name="Microsoft Xbox/ { found = 1 }
         found && /^H: Handlers=/ { sub(/^Handlers=/, "", $2); for (i = 2; i <= NF; i++) if ($i ~ /^event/) print "/dev/input/" $i; exit }
         /^$/ { found = 0 }' /proc/bus/input/devices
}

# Ask for a key and look for its press in the evtest log.
check_key() {
    local name="$1" label="$2" code="$3" start
    start=$(($(lines "$evlog") + 1))
    echo "    Appuie sur $label puis relâche-le."
    if wait_file "$evlog" "$start" "type 1 \\(EV_KEY\\), code $code \\(.*\\), value 1" 20; then
        echo "    ✔ $label détecté"
        note "touche $name: ok"
    else
        echo "    ✘ $label non détecté"
        note "touche $name: absent"
    fi
}

# Ask for an axis move; ok when axis $code reaches a value $op $limit.
check_abs() {
    local name="$1" label="$2" code="$3" op="$4" limit="$5" start i
    start=$(($(lines "$evlog") + 1))
    echo "    $label, puis relâche."
    for ((i = 0; i < 20; i++)); do
        if tail -n "+$start" "$evlog" | awk -v c="$code" -v op="$op" -v lim="$limit" '
            $0 ~ "type 3 \\(EV_ABS\\), code " c " " {
                v = $NF + 0
                if ((op == "<=" && v <= lim) || (op == ">=" && v >= lim)) f = 1
            }
            END { exit !f }'; then
            echo "    ✔ détecté"
            note "axe $name: ok"
            return 0
        fi
        sleep 1
    done
    echo "    ✘ non détecté"
    note "axe $name: absent"
    tail -n "+$start" "$evlog" | grep -E "code $code " | tail -3 >>"$summary" || true
}

start_service() {
    "$BIN" -v >"$log" 2>&1 &
    pid=$!
    if ! wait_file "$log" 1 "dongle ready" 40; then
        note "service: pas prêt (voir $log)"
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

{
    echo "date: $(date -Iseconds)"
    echo "kernel: $(uname -r)"
    echo "binary: $("$BIN" --version 2>&1)"
    echo "commit: $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
    echo "evtest: $(command -v evtest)"
} >"$summary"

# The kernel Wi-Fi driver must not touch the chip (step 03).
guard=$(scripts/mt76x2u-guard.sh status 2>&1 || true)
if grep -q 'rule: *not installed' <<<"$guard" ||
    grep -qE 'dongle interfaces bound: [1-9]' <<<"$guard"; then
    scripts/mt76x2u-guard.sh install >/dev/null
    say "Débranche le dongle, attends 3 s, rebranche-le."
    pause
    sleep 3
fi

echo
echo "=== 1. Création de la manette virtuelle ==="
say "Éteins la manette : maintiens le bouton Xbox ~6 s jusqu'à ce qu'il s'éteigne."
pause
start_service
start=$(($(lines "$log") + 1))
say "Allume la manette (appui court sur le bouton Xbox)."
if ! wait_file "$log" "$start" "gamepad \".*\" created" 45; then
    echo "    ✘ Pas de manette virtuelle créée dans les 45 s."
    note "creation: echec"
    grep -E "gamepad|controller|WARN" "$log" | tail -5 | tee -a "$summary" || true
    exit 1
fi
note "creation: ok"
grep -oE 'gamepad ".*" created' "$log" | head -1 >>"$summary"
wait_file "$log" "$start" "controller ready" 10 || note "handshake: pas de « controller ready »"
sleep 1
node=$(gamepad_node)
if [[ -z "$node" ]]; then
    note "noeud: introuvable dans /proc/bus/input/devices"
    exit 1
fi
note "noeud: $node"
grep -B1 -A9 'Name="Microsoft Xbox' /proc/bus/input/devices >>"$summary" || true
ls -l "$node" >>"$summary" 2>&1 || true
getfacl -p "$node" 2>/dev/null | grep -E '^user:' >>"$summary" || true
udevadm info -q property -n "$node" 2>/dev/null | grep -E 'ID_INPUT|ID_VENDOR_ID|ID_MODEL_ID' >>"$summary" || true

echo
echo "=== 2. RB au repos ==="
say "Pose la manette et ne touche à rien."
pause
set +e
evtest --query "$node" EV_KEY BTN_TR
rb=$?
set -e
case "$rb" in
    0) echo "    ✔ RB relâché"; note "rb repos: relache" ;;
    10) echo "    ✘ RB signalé enfoncé sans y toucher"; note "rb repos: enfonce" ;;
    *) note "rb repos: erreur evtest ($rb)" ;;
esac

echo
echo "=== 3. Boutons et axes (evtest) ==="
stdbuf -oL evtest "$node" >"$evlog" 2>&1 &
evpid=$!
sleep 1
check_key A "A" 304
check_key B "B" 305
check_key X "X" 307
check_key Y "Y" 308
check_key LB "LB (gâchette haute gauche)" 310
check_key RB "RB (gâchette haute droite)" 311
check_key View "View (⧉, à gauche du bouton Xbox)" 314
check_key Menu "Menu (☰, à droite du bouton Xbox)" 315
check_key Guide "le bouton Xbox (appui court)" 316
check_key L3 "le stick gauche (clic en l'enfonçant)" 317
check_key R3 "le stick droit (clic en l'enfonçant)" 318
check_abs stick_g_haut "Pousse le stick gauche à fond vers le HAUT" 1 "<=" -20000
check_abs stick_g_droite "Pousse le stick gauche à fond vers la DROITE" 0 ">=" 20000
check_abs stick_d_haut "Pousse le stick droit à fond vers le HAUT" 4 "<=" -20000
check_abs stick_d_gauche "Pousse le stick droit à fond vers la GAUCHE" 3 "<=" -20000
check_abs gachette_g "Enfonce à fond la gâchette gauche (LT)" 2 ">=" 900
check_abs gachette_d "Enfonce à fond la gâchette droite (RT)" 5 ">=" 900
check_abs croix_haut "Appuie sur la croix vers le HAUT" 17 "<=" -1
check_abs croix_droite "Appuie sur la croix vers la DROITE" 16 ">=" 1
stop_evtest
# Rest values reached after the stick checks (dead zone information).
for c in 0 1 3 4; do
    grep -E "type 3 \\(EV_ABS\\), code $c " "$evlog" | tail -1 | sed "s/^/repos code $c: /" >>"$summary" || true
done

echo
echo "=== 4. Test en jeu (facultatif) ==="
if ask "jeu teste" "Veux-tu tester dans Steam ou un jeu maintenant (le service reste actif) ?"; then
    say "Lance Steam (Paramètres > Manette) ou un jeu, essaie la manette, puis reviens ici."
    pause
    ask "jeu reconnue" "La manette est-elle reconnue comme manette Xbox ?" || true
    ask "jeu boutons" "Les boutons et les sticks répondent-ils correctement (bon sens, bons boutons) ?" || true
    ask "jeu derive" "Le personnage ou le curseur dérive-t-il tout seul, sticks relâchés ?" || true
    say "Ferme le jeu (et Steam si possible) avant de continuer."
    pause
fi

echo
echo "=== 5. Suppression de la manette virtuelle ==="
start=$(($(lines "$log") + 1))
say "Éteins la manette : maintiens le bouton Xbox ~6 s."
if wait_file "$log" "$start" "gamepad removed" 30; then
    sleep 1
    if [[ -z "$(gamepad_node)" ]]; then note "suppression extinction: ok"; else note "suppression extinction: noeud encore present"; fi
else
    note "suppression extinction: absente"
fi
start=$(($(lines "$log") + 1))
say "Rallume la manette (appui court sur le bouton Xbox)."
if wait_file "$log" "$start" "gamepad \".*\" created" 45; then
    note "recreation: ok"
    sleep 2
    stop_service
    sleep 1
    if [[ -z "$(gamepad_node)" ]]; then note "suppression arret: ok"; else note "suppression arret: noeud encore present"; fi
else
    note "recreation: absente"
    stop_service
fi
grep -cE "WARN|ERROR" "$log" | sed 's/^/avertissements service: /' >>"$summary" || true

echo
echo "Terminé. Résultats dans $OUT/ (résumé : $summary)."
