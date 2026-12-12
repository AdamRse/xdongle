#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Test report for any supported dongle (045e:02e6, 02fe, 02f9, 091e), meant
# for people trying an untested model. Fully scripted:
#   1. detect the dongle, collect system and USB information;
#   2. install the current build (scripts/install.sh) and run --probe;
#   3. restart the service in verbose mode (runtime drop-in, removed at exit)
#      and check the dongle init (firmware, chip id, radio);
#   4. optional: pair and connect a controller, check buttons;
#   5. write one file to attach to a bug report: outputs/dongle-report.txt
#      (MAC addresses and serial numbers partly masked).
# Instructions are shown in French; the user answers closed questions.
#
# Run it as a normal user; sudo is asked when needed.
set -euo pipefail

cd "$(dirname "$0")/.."
[[ $EUID -ne 0 ]] || { echo "Lance ce script sans sudo (il le demandera)."; exit 1; }

readonly VENDOR="045e"
readonly PIDS=(02e6 02fe 02f9 091e)
OUT="outputs"
mkdir -p "$OUT"
summary="$OUT/summary.txt"
system="$OUT/report-system.txt"
report="$OUT/dongle-report.txt"
: >"$summary"
: >"$system"
t0="$(date +%s)"
DROPIN_DIR="/run/systemd/system/xdongled.service.d"
DROPIN="$DROPIN_DIR/report.conf"
pid=""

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

# choose <key> <question> <choice...>: numbered choice, stored as its number
# and its text; the number is also left in $choice.
choose() {
    local key="$1" q="$2" a i
    shift 2
    echo "$q"
    for ((i = 1; i <= $#; i++)); do echo "  $i) ${!i}"; done
    while true; do
        read -r -p "Choix : " a
        if [[ "$a" =~ ^[0-9]+$ ]] && ((a >= 1 && a <= $#)); then
            record "$key" "$a (${!a})"
            choice="$a"
            return
        fi
    done
}

# section <title> <command...>: append the command output to the system file.
section() {
    local title="$1"
    shift
    { echo "== $title"; "$@" 2>&1 || true; echo; } >>"$system"
}

# Mask the last three bytes of MAC addresses and the end of serial numbers.
redact() {
    sed -E \
        -e 's/\b(([0-9a-fA-F]{2}:){2}[0-9a-fA-F]{2}):([0-9a-fA-F]{2}:){2}[0-9a-fA-F]{2}\b/\1:xx:xx:xx/g' \
        -e 's/(iSerial +[0-9]+ +)[^ ]*/\1(masqué)/' \
        -e 's/(serial )[^ ,)]+/\1(masqué)/'
}

# Supported dongle plugged in: print its pid and sysfs dir.
find_dongle() {
    local dev p
    for dev in /sys/bus/usb/devices/*; do
        [[ -r "$dev/idVendor" && -r "$dev/idProduct" ]] || continue
        [[ "$(cat "$dev/idVendor")" == "$VENDOR" ]] || continue
        p="$(cat "$dev/idProduct")"
        for known in "${PIDS[@]}"; do
            [[ "$p" == "$known" ]] && { echo "$p $dev"; return 0; }
        done
    done
    return 1
}

journal() { sudo journalctl -u xdongled.service --since "@$t0" --no-pager -o short-precise; }
log_has() { journal | grep -q -- "$1"; }

# wait_until <seconds> <command...>: poll every 0.5 s.
wait_until() {
    local end=$(($(date +%s) + $1))
    shift
    while ! "$@"; do
        [[ $(date +%s) -lt $end ]] || return 1
        sleep 0.5
    done
}

# check <key> <seconds> <command...>: record ok/ko, return the result.
check() {
    local key="$1" secs="$2"
    shift 2
    if wait_until "$secs" "$@"; then record "$key" ok; else record "$key" ko; return 1; fi
}

finish() {
    local j="$OUT/report-journal.log"
    journal >"$j" 2>&1 || true
    record warnings "$(grep -ciE 'warn' "$j" || true)"
    record errors "$(grep -ciE 'error|failed' "$j" || true)"
    if [[ -f "$DROPIN" ]]; then
        echo "Retour du service en mode normal."
        sudo rm -f "$DROPIN"
        sudo systemctl daemon-reload
        sudo systemctl restart xdongled.service || true
    fi
    {
        echo "# Rapport Xdongle — dongle ${pid:-inconnu} — $(date -u +%Y-%m-%dT%H:%MZ)"
        echo "# Version : $(git describe --always --dirty 2>/dev/null || echo inconnue)"
        echo
        echo "## Résumé"
        cat "$summary"
        echo
        echo "## Système"
        cat "$system"
        echo "## Journal du service (sans les lignes d'entrées)"
        grep -vE 'buttons|axes|triggers' "$j" | tail -n 600 || true
    } | redact >"$report"
    echo
    echo "Résultats dans $OUT/ (résumé : $summary)."
    echo "Fichier à joindre au rapport de bug : $report"
}
trap finish EXIT

say "Rapport de test Xdongle (dongle non testé ou problème d'initialisation)"
echo "Il faut : le dongle ; une manette si possible ; ~5 minutes."
echo "Le mot de passe sudo sera demandé."
sudo -v

say "1/5 Détection du dongle"
until found="$(find_dongle)"; do
    pause "Aucun dongle Xbox détecté. Branche-le, puis"
done
pid="${found%% *}"
dev="${found#* }"
record dongle "$VENDOR:$pid"
section "Système" uname -srm
section "Distribution" sh -c '. /etc/os-release && echo "$PRETTY_NAME"'
section "Port USB" sh -c "echo ${dev##*/}; cat $dev/speed $dev/version $dev/bcdDevice $dev/product 2>/dev/null"
section "Pilote noyau (interface 0)" sh -c "basename \"\$(readlink ${dev}/${dev##*/}:1.0/driver)\" 2>/dev/null || echo aucun"
section "Descripteurs USB" sudo lsusb -v -d "$VENDOR:$pid"
section "Pilotes noyau concurrents chargés" sh -c 'lsmod | grep -E "^(mt76x2u|xone|xone_dongle|xone_wired) " || echo aucun'
section "Garde mt76x2u" ./scripts/mt76x2u-guard.sh status

say "2/5 Installation de la version en cours"
echo "Si le firmware manque, ses conditions d'utilisation seront affichées : réponds y pour les accepter."
if ./scripts/install.sh 2>&1 | tee "$OUT/report-install.log"; then
    record install ok
else
    record install ko
    exit 1
fi
section "xdongled --probe" /usr/local/bin/xdongled --probe

say "3/5 Initialisation du dongle"
echo "Le service redémarre en mode détaillé (jusqu'à 30 s)."
sudo mkdir -p "$DROPIN_DIR"
printf '[Service]\nExecStart=\nExecStart=/usr/local/bin/xdongled -v\n' |
    sudo tee "$DROPIN" >/dev/null
sudo systemctl daemon-reload
sudo systemctl restart xdongled.service
check firmware_running 30 log_has "firmware running" || true
check chip_id 30 log_has "chip id" || true
if ! check dongle_ready 30 log_has "dongle ready"; then
    echo "Le dongle ne s'est pas initialisé : inutile d'aller plus loin."
    exit 1
fi
record firmware_warning "$(journal | grep -c 'not the firmware published' || true)"

say "4/5 Manette"
choose controller "As-tu une manette à essayer avec ce dongle ?" \
    "oui, déjà appairée à ce dongle" \
    "oui, à appairer maintenant" \
    "non"
case "$choice" in
    3)
        echo "Pas de manette : le rapport porte seulement sur l'initialisation."
        exit 0
        ;;
    2)
        echo "Éteins la manette si elle est allumée."
        /usr/local/bin/xdongled --pair || record pair_command ko
        echo "Appuie ~3 s sur le petit bouton d'appairage de la manette (sur le dessus),"
        echo "jusqu'à ce que son logo clignote vite."
        check paired 60 log_has "paired" || true
        ;;
    1)
        echo "Allume la manette (bouton Xbox)."
        ;;
esac
echo "Attends que le logo de la manette soit fixe (jusqu'à 60 s)."
check connected 60 log_has "controller .* connected" || true
check controller_ready 30 log_has "controller ready" || true
check gamepad_created 15 log_has 'gamepad ".*" created' || true
choose controller_model "Quel modèle de manette ?" \
    "Xbox One (première version)" \
    "Xbox One S / One X (avec prise jack)" \
    "Xbox Series X|S (avec bouton Partage)" \
    "Elite (série 1 ou 2)" \
    "autre / je ne sais pas"

say "5/5 Boutons"
echo "Appuie une fois sur A, puis brièvement sur le bouton Xbox."
check button_a 30 log_has "buttons \([^ ]*+\)\?A[+ ]" || true
check guide 30 log_has "Guide pressed" || true
echo "Bouge les deux sticks et appuie sur les deux gâchettes."
ask input_ok "La manette marche-t-elle normalement (rien de bloqué, aucune coupure) ?" || true
ask led_ok "Le logo de la manette est-il resté fixe (pas de clignotement) ?" || true
