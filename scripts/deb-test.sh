#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Hardware check of step 11 (Debian package), fully scripted:
#   1. build the package (scripts/build-deb.sh);
#   2. install it with apt: previous scripts/install.sh installation replaced,
#      firmware of the 4 models downloaded, service started with the dongle;
#   3. controller paired / connected through the packaged service;
#   4. apt remove: files and service gone, firmware kept;
#   5. apt purge: firmware gone;
#   6. final state chosen by the user (package, scripts/install.sh, nothing).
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
FW="/usr/lib/firmware/xdongle"
PKG_FILES=(/usr/bin/xdongled /usr/sbin/xdongle-fetch-firmware
    /usr/lib/udev/rules.d/70-xdongle.rules /usr/lib/systemd/system/xdongled.service
    /usr/lib/modprobe.d/xdongle-mt76x2u.conf)
OLD_FILES=(/usr/local/bin/xdongled /etc/udev/rules.d/70-xdongle.rules
    /etc/systemd/system/xdongled.service /etc/modprobe.d/xdongle-mt76x2u.conf
    /usr/local/lib/firmware/xdongle)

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
            REPLY="$a"
            return
        fi
    done
}

# check <key> <command...>: automatic check, stored as ok/FAIL.
check() {
    local key="$1"
    shift
    if "$@"; then record "$key" ok; else record "$key" FAIL; fi
}

all_exist() { local f; for f in "$@"; do [[ -e "$f" ]] || return 1; done; }
none_exist() { local f; for f in "$@"; do [[ ! -e "$f" ]] || return 1; done; }
fw_count() { find "$FW" -name 'xdongle_*.bin' 2>/dev/null | wc -l; }
fw_all() { [[ "$(fw_count)" -eq 4 ]]; }
fw_none() { [[ ! -e "$FW" ]]; }
service_active() { systemctl is-active --quiet xdongled.service; }
service_inactive() { ! service_active; }
dongle_plugged() {
    local d
    for d in /sys/bus/usb/devices/*; do
        [[ "$(cat "$d/idVendor" 2>/dev/null)" == 045e ]] || continue
        case "$(cat "$d/idProduct" 2>/dev/null)" in 02e6 | 02fe | 02f9 | 091e) return 0 ;; esac
    done
    return 1
}
pkg_installed() { dpkg-query -W -f='${Status}' xdongle 2>/dev/null | grep -q 'install ok installed'; }
pkg_absent() { ! dpkg-query -W -f='${Status}' xdongle 2>/dev/null | grep -q 'installed\|config-files'; }

# wait_until <seconds> <command...>: poll every 0.5 s.
wait_until() {
    local end=$(($(date +%s) + $1))
    shift
    while ! "$@"; do
        [[ $(date +%s) -lt $end ]] || return 1
        sleep 0.5
    done
}

say "Test du paquet .deb (étape 11) — environ 5 minutes."
echo "Le script installe le paquet, le teste, le désinstalle, puis te laisse choisir l'état final."
pause "Branche le dongle (manette éteinte), puis appuie sur Entrée."
dongle_plugged && record dongle_plugged o || record dongle_plugged n

# 1. Build.
say "1/6 Construction du paquet"
deb="$(scripts/build-deb.sh 2>"$OUT/deb-build.log")" || { echo "Échec : voir $OUT/deb-build.log"; exit 1; }
record deb "$(basename "$deb")"
dpkg-deb --info "$deb" >"$OUT/deb-info.txt"

# 2. Install.
say "2/6 Installation (sudo apt install) — le firmware est téléchargé"
old=n
for f in "${OLD_FILES[@]}"; do [[ -e "$f" ]] && old=o; done
record old_install_before "$old"
sudo apt-get install -y "$deb" 2>&1 | tee "$OUT/deb-install.log" | grep '^xdongle:' || true
check install_pkg pkg_installed
check install_files all_exist "${PKG_FILES[@]}"
check install_old_removed none_exist "${OLD_FILES[@]}"
check install_firmware_4 fw_all
check install_service_running wait_until 15 service_active
xdongled --probe >"$OUT/deb-probe.txt" 2>&1 || true
check probe_package grep -q 'Service installed (Debian package' "$OUT/deb-probe.txt"
grep -E '^\[(FAIL|WARN)\]' "$OUT/deb-probe.txt" | tee -a "$summary" || true

# 3. Controller.
say "3/6 Manette"
echo "Allume la manette (déjà appairée : elle se connecte seule ; sinon lance"
echo "« xdongled --pair » dans un autre terminal et appuie sur le bouton d'appairage de la manette)."
ask controller_connects "Le logo Xbox de la manette reste-t-il allumé fixe (connectée) ?" || true
ask controller_works "Les boutons répondent-ils (ex. evtest ou un jeu) ?" || true
pause "Éteins la manette (Guide appuyé 6 s), puis appuie sur Entrée."

# 4. Remove.
say "4/6 Désinstallation (sudo apt remove)"
sudo apt-get remove -y xdongle >"$OUT/deb-remove.log" 2>&1 || record remove_rc FAIL
check remove_files none_exist "${PKG_FILES[@]}"
check remove_service_stopped service_inactive
check remove_firmware_kept fw_all

# 5. Purge.
say "5/6 Purge (sudo apt purge)"
sudo apt-get purge -y xdongle >"$OUT/deb-purge.log" 2>&1 || record purge_rc FAIL
check purge_pkg pkg_absent
check purge_firmware_gone fw_none
ask dongle_led_on "Le voyant du dongle est-il allumé (pilote arrêté) ?" || true

# 6. Final state.
say "6/6 État final"
choose final "Que veux-tu garder sur cette machine ?" \
    "Le paquet .deb (réinstallé)" \
    "L'ancienne installation (scripts/install.sh)" \
    "Rien"
case "$REPLY" in
    1)
        sudo apt-get install -y "$deb" >"$OUT/deb-reinstall.log" 2>&1
        check final_service_running wait_until 15 service_active
        ;;
    2)
        scripts/install.sh --accept-license >"$OUT/deb-script-install.log" 2>&1
        check final_service_running wait_until 15 service_active
        ;;
esac

sudo journalctl -u xdongled.service --since "@$t0" --no-pager -o short-precise >"$OUT/deb-journal.log" 2>&1 || true
say "Terminé. Résultats : $summary (dis à l'agent : « résultats dans outputs »)."
