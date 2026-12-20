#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Build the Debian package of Xdongle (target/deb/xdongle_<version>_<arch>.deb)
# with dpkg-deb only (no debhelper). The Microsoft firmware is not packaged:
# the postinst downloads it (packaging/deb/postinst).
# Local builds get a "+dev" version so that each new build upgrades the
# installed package; --release keeps the plain Cargo version (GitHub releases).
# Install or upgrade: sudo apt install ./target/deb/xdongle_*.deb
set -euo pipefail
umask 022

readonly HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly REPO="$(dirname "$HERE")"
readonly PKG="$REPO/packaging/deb"

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Build the Debian package of Xdongle in target/deb/ and print its path.

Options:
  --no-build   package the binary already built (target/release/xdongled)
  --release    plain Cargo version (X.Y.Z) instead of X.Y.Z+dev.<date>.<commit>
  -h, --help   show this help
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

build=1
release=0
while [ $# -gt 0 ]; do
    case "$1" in
        --no-build) build=0 ;;
        --release) release=1 ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
done

command -v dpkg-deb >/dev/null || die "dpkg-deb is missing (Debian/Ubuntu only)"
command -v objdump >/dev/null || die "objdump is missing (sudo apt install binutils)"

if [ "$build" -eq 1 ]; then
    export PATH="$HOME/.cargo/bin:$PATH"
    (cd "$REPO" && cargo build --release --locked -p xdongled) >&2
fi
readonly BIN="$REPO/target/release/xdongled"
[ -x "$BIN" ] || die "$BIN is missing: build it first"

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$REPO/Cargo.toml" | head -n 1)"
[ -n "$version" ] || die "version not found in Cargo.toml"
if [ "$release" -eq 0 ]; then
    # Sorts after X.Y.Z (and after the previous local builds), before the
    # next release: dpkg/apt then treat each build as an upgrade.
    version="$version+dev.$(date -u +%Y%m%d.%H%M%S)"
    commit="$(git -C "$REPO" rev-parse --short HEAD 2>/dev/null || true)"
    [ -z "$commit" ] || version="$version.g$commit"
fi
arch="$(dpkg --print-architecture)"
# Highest glibc symbol version the binary needs.
glibc="$(objdump -T "$BIN" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n 1)"
[ -n "$glibc" ] || die "cannot find the glibc version needed by $BIN"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
root="$stage/xdongle"
readonly OWNED="# Installed by the Xdongle package (xdongle)."

# Program, firmware downloader (firmware in /usr/lib/firmware/xdongle),
# mt76x2u helper (postinst).
install -D -m 0755 "$BIN" "$root/usr/bin/xdongled"
install -d -m 0755 "$root/usr/sbin"
sed 's|^readonly DEFAULT_DEST=.*|readonly DEFAULT_DEST="/usr/lib/firmware/xdongle"|' \
    "$REPO/scripts/fetch-firmware.sh" >"$root/usr/sbin/xdongle-fetch-firmware"
chmod 0755 "$root/usr/sbin/xdongle-fetch-firmware"
grep -q '^readonly DEFAULT_DEST="/usr/lib/firmware/xdongle"$' "$root/usr/sbin/xdongle-fetch-firmware" ||
    die "cannot set the firmware directory of xdongle-fetch-firmware"
install -D -m 0755 "$REPO/scripts/mt76x2u-guard.sh" "$root/usr/lib/xdongle/mt76x2u-guard.sh"

# mt76x2u rule, udev rule, systemd unit: system locations of a package.
"$REPO/scripts/mt76x2u-guard.sh" install --no-unload --dir "$root/usr/lib/modprobe.d" >/dev/null
sed -i -e "s|^# Written by Xdongle (scripts/mt76x2u-guard.sh). Remove with:$|$OWNED|" \
    -e '/^#   scripts\/mt76x2u-guard.sh remove$/d' \
    "$root/usr/lib/modprobe.d/xdongle-mt76x2u.conf"
chmod 0644 "$root/usr/lib/modprobe.d/xdongle-mt76x2u.conf"
install -d -m 0755 "$root/usr/lib/udev/rules.d" "$root/usr/lib/systemd/system"
sed "s|^# Installed by scripts/install.sh, removed by scripts/uninstall.sh.$|$OWNED|" \
    "$REPO/dist/70-xdongle.rules" >"$root/usr/lib/udev/rules.d/70-xdongle.rules"
sed -e "s|^# Installed by scripts/install.sh, removed by scripts/uninstall.sh.$|$OWNED|" \
    -e 's|^ExecStart=/usr/local/bin/xdongled$|ExecStart=/usr/bin/xdongled|' \
    "$REPO/dist/xdongled.service" >"$root/usr/lib/systemd/system/xdongled.service"
chmod 0644 "$root/usr/lib/udev/rules.d/70-xdongle.rules" "$root/usr/lib/systemd/system/xdongled.service"
grep -q '^ExecStart=/usr/bin/xdongled$' "$root/usr/lib/systemd/system/xdongled.service" ||
    die "cannot set ExecStart in the systemd unit"
grep -q "^$OWNED$" "$root/usr/lib/udev/rules.d/70-xdongle.rules" ||
    die "cannot update the header of the udev rule"
install -d -m 0755 "$root/usr/lib/systemd/system-sleep"
sed "s|^# Installed by scripts/install.sh, removed by scripts/uninstall.sh.$|$OWNED|" \
    "$REPO/dist/xdongle-sleep" >"$root/usr/lib/systemd/system-sleep/xdongle"
chmod 0755 "$root/usr/lib/systemd/system-sleep/xdongle"
grep -q "^$OWNED$" "$root/usr/lib/systemd/system-sleep/xdongle" ||
    die "cannot update the header of the sleep hook"

# Documentation.
install -D -m 0644 "$PKG/copyright" "$root/usr/share/doc/xdongle/copyright"
install -m 0644 "$REPO/README.md" "$root/usr/share/doc/xdongle/README.md"

# Metadata.
install -d -m 0755 "$root/DEBIAN"
for script in preinst postinst prerm postrm; do
    install -m 0755 "$PKG/$script" "$root/DEBIAN/$script"
done
size="$(du -sk --exclude=DEBIAN "$root" | cut -f 1)"
sed -e "s|@VERSION@|$version|" -e "s|@ARCH@|$arch|" -e "s|@SIZE@|$size|" -e "s|@GLIBC@|$glibc|" \
    "$PKG/control.in" >"$root/DEBIAN/control"
(cd "$root" && find . -path ./DEBIAN -prune -o -type f -printf '%P\0' | sort -z |
    xargs -0 md5sum >DEBIAN/md5sums)
chmod 0644 "$root/DEBIAN/control" "$root/DEBIAN/md5sums"

out="$REPO/target/deb"
mkdir -p "$out"
# Keep only this build: "apt install ./target/deb/xdongle_*.deb" stays unambiguous.
rm -f "$out"/xdongle_*.deb
deb="$out/xdongle_${version}_${arch}.deb"
dpkg-deb --root-owner-group -Zxz --build "$root" "$deb" >/dev/null
echo "$deb"
