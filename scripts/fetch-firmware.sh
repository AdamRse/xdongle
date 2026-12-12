#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Download, verify and install the Microsoft firmware of the Xbox One
# wireless dongle. The firmware is proprietary and is never shipped with
# Xdongle: it is fetched from Windows Update on the user's machine.
#
# URLs and checksums come from xone (install/firmware.sh, GPL-2.0-or-later,
# https://github.com/dlundqvist/xone), see .docs/PROTOCOL.md §2.
#
# Only the final copy into the system directory uses sudo.
set -euo pipefail

readonly VENDOR_ID="045e"
readonly DEFAULT_DEST="/usr/local/lib/firmware/xdongle"
readonly LICENSE_URL="https://www.microsoft.com/en-us/legal/terms-of-use"

# PID -> "cab URL|file inside the cab|SHA-256 of the extracted file"
declare -A FIRMWARE=(
    [02e6]="https://catalog.s.download.windowsupdate.com/d/msdownload/update/driver/drvs/2017/03/2ea9591b-f751-442c-80ce-8f4692cdc67b_6b555a3a288153cf04aec6e03cba360afe2fce34.cab|FW_ACC_00U.bin|080ce4091e53a4ef3e5fe29939f51fd91f46d6a88be6d67eb6e99a5723b3a223"
    [02fe]="https://catalog.s.download.windowsupdate.com/c/msdownload/update/driver/drvs/2017/07/1cd6a87c-623f-4407-a52d-c31be49e925c_e19f60808bdcbfbd3c3df6be3e71ffc52e43261e.cab|FW_ACC_00U.bin|48084d9fa53b9bb04358f3bb127b7495dc8f7bb0b3ca1437bd24ef2b6eabdf66"
    [02f9]="https://catalog.s.download.windowsupdate.com/c/msdownload/update/driver/drvs/2017/06/1dbd7cb4-53bc-4857-a5b0-5955c8acaf71_9081931e7d664429a93ffda0db41b7545b7ac257.cab|FW_ACC_CL.bin|0023a7bae02974834500c665a281e25b1ba52c9226c84989f9084fa5ce591d9b"
    [091e]="https://catalog.s.download.windowsupdate.com/d/msdownload/update/driver/drvs/2017/08/aeff215c-3bc4-4d36-a3ea-e14bfa8fa9d2_e58550c4f74a27e51e5cb6868b10ff633fa77164.cab|FW_ACC_BR.bin|e2710daf81e7b36d35985348f68a81d18bc537a2b0c508ffdfde6ac3eae1bad7"
)

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Download the Microsoft firmware of the plugged-in Xbox wireless dongle,
verify its SHA-256 and install it as <dest>/xdongle_<pid>.bin.

Options:
  --accept-license   accept the Microsoft terms of use without prompting
  --pid <pid>        dongle product id (02e6, 02fe, 02f9, 091e); repeatable.
                     Default: detect the dongles currently plugged in.
  --all              all dongle models (no detection)
  --dest <dir>       install directory (default: $DEFAULT_DEST).
                     sudo is only used if <dir> is not writable.
  -h, --help         show this help
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

accept=0
dest="$DEFAULT_DEST"
pids=()

while [ $# -gt 0 ]; do
    case "$1" in
        --accept-license) accept=1 ;;
        --all) pids=(02e6 02fe 02f9 091e) ;;
        --pid)
            [ $# -ge 2 ] || die "--pid needs a value"
            pids+=("${2,,}")
            shift
            ;;
        --dest)
            [ $# -ge 2 ] || die "--dest needs a value"
            dest="$2"
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
done

# Detect plugged-in dongles through sysfs (no root needed).
if [ ${#pids[@]} -eq 0 ]; then
    for dev in /sys/bus/usb/devices/*; do
        [ -r "$dev/idVendor" ] && [ -r "$dev/idProduct" ] || continue
        [ "$(cat "$dev/idVendor")" = "$VENDOR_ID" ] || continue
        pid="$(cat "$dev/idProduct")"
        if [ -n "${FIRMWARE[$pid]+set}" ]; then
            case " ${pids[*]} " in
                *" $pid "*) ;;
                *) pids+=("$pid") ;;
            esac
        fi
    done
    [ ${#pids[@]} -gt 0 ] ||
        die "no supported dongle plugged in; plug it in or use --pid (02e6, 02fe, 02f9, 091e)"
    echo "==> Detected dongle(s): ${pids[*]}"
fi

for pid in "${pids[@]}"; do
    [ -n "${FIRMWARE[$pid]+set}" ] || die "unsupported dongle pid '$pid' (known: 02e6, 02fe, 02f9, 091e)"
done

# Licence.
cat <<EOF
==> The dongle firmware is proprietary software owned by Microsoft.
    It is downloaded from Windows Update and is subject to the Microsoft
    terms of use: $LICENSE_URL
EOF
if [ "$accept" -ne 1 ]; then
    if [ -t 0 ]; then
        read -r -p "    Do you accept these terms? [y/N] " answer
        case "$answer" in
            y | Y | yes | YES) ;;
            *) die "licence not accepted" ;;
        esac
    else
        die "licence not accepted (use --accept-license)"
    fi
fi

# Tools.
command -v curl >/dev/null || die "curl is missing (sudo apt install curl)"
command -v sha256sum >/dev/null || die "sha256sum is missing (coreutils)"
extractor=""
for tool in cabextract 7z bsdtar; do
    if command -v "$tool" >/dev/null; then
        extractor="$tool"
        break
    fi
done
[ -n "$extractor" ] || die "no cab extractor found (sudo apt install cabextract)"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

extract() { # <cab> <file> <outdir>
    case "$extractor" in
        cabextract) cabextract -q -d "$3" -F "$2" "$1" >/dev/null ;;
        7z) 7z e -y -o"$3" "$1" "$2" >/dev/null ;;
        bsdtar) bsdtar -xf "$1" -C "$3" "$2" ;;
    esac
}

for pid in "${pids[@]}"; do
    IFS='|' read -r url file sha <<<"${FIRMWARE[$pid]}"
    target="$dest/xdongle_$pid.bin"
    if [ -f "$target" ] && [ "$(sha256sum "$target" | cut -d ' ' -f 1)" = "$sha" ]; then
        echo "==> [$pid] Already installed: $target"
        continue
    fi
    work="$tmp/$pid"
    mkdir -p "$work/out"

    echo "==> [$pid] Downloading $file"
    curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$work/fw.cab" "$url" ||
        die "[$pid] download failed"

    echo "==> [$pid] Extracting with $extractor"
    extract "$work/fw.cab" "$file" "$work/out" || die "[$pid] extraction failed"
    bin="$(find "$work/out" -type f -iname "$file" | head -n 1)"
    [ -n "$bin" ] || die "[$pid] $file not found in the cab"

    echo "==> [$pid] Verifying SHA-256"
    actual="$(sha256sum "$bin" | cut -d ' ' -f 1)"
    [ "$actual" = "$sha" ] || die "[$pid] checksum mismatch: expected $sha, got $actual"

    echo "==> [$pid] Installing $target"
    if mkdir -p "$dest" 2>/dev/null && [ -w "$dest" ]; then
        install -m 0644 "$bin" "$target"
    else
        sudo install -d -m 0755 "$dest"
        sudo install -m 0644 "$bin" "$target"
    fi
done

echo "==> Done"
