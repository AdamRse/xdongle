#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
#
# Prepare a new Xdongle version: show the current version, ask for the new
# one (X.Y or X.Y.Z), set it in Cargo.toml/Cargo.lock, run the checks, commit
# and push the branch release/<version>. Merging the pull request of that
# branch into main publishes the GitHub release with the Debian package
# (.github/workflows/release.yml).
# Messages are in French (user-facing).
set -euo pipefail

readonly HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly REPO="$(dirname "$HERE")"
export PATH="$HOME/.cargo/bin:$PATH"

usage() {
    cat <<EOF
Usage : $(basename "$0") [version]

Prépare une nouvelle version : Cargo.toml, vérifications, commit, puis push
de la branche release/<version>. Fusionner la pull request de cette branche
dans main publie la release GitHub (avec le .deb).

  version      X.Y ou X.Y.Z (demandée si absente ; X.Y = X.Y.0)
  -h, --help   affiche cette aide
EOF
}

die() {
    echo "Erreur : $*" >&2
    exit 1
}

ask_yes() {
    local answer
    read -r -p "$1 [o/N] " answer
    [[ "$answer" =~ ^[oOyY]$ ]]
}

wanted=""
case "${1:-}" in
    -h | --help)
        usage
        exit 0
        ;;
    "") ;;
    *) wanted="$1" ;;
esac
[ $# -le 1 ] || die "trop d'arguments (voir --help)"

cd "$REPO"
command -v cargo >/dev/null || die "cargo introuvable (scripts/setup-dev.sh)"
[ -z "$(git status --porcelain)" ] ||
    die "modifications non commitées : commite-les ou mets-les de côté (git stash) d'abord"

echo "Mise à jour de main…"
git switch -q main
git pull -q --ff-only || die "impossible de mettre main à jour (git pull --ff-only)"
git fetch -q --tags origin

current="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[ -n "$current" ] || die "version introuvable dans Cargo.toml"
latest="$(git tag --list 'v*' --sort=-v:refname | head -n 1)"
echo
echo "Version actuelle (Cargo.toml) : $current"
echo "Dernière version publiée      : ${latest:-aucune}"
echo

while :; do
    if [ -z "$wanted" ]; then
        read -r -p "Nouvelle version (X.Y ou X.Y.Z) : " wanted
    fi
    if [[ "$wanted" =~ ^v?([0-9]+)\.([0-9]+)(\.([0-9]+))?$ ]]; then
        version="$((10#${BASH_REMATCH[1]})).$((10#${BASH_REMATCH[2]})).$((10#${BASH_REMATCH[4]:-0}))"
        if ! dpkg --compare-versions "$version" gt "$current"; then
            echo "  $version n'est pas plus récente que $current."
        elif git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
            echo "  Le tag v$version existe déjà."
        elif git ls-remote --exit-code --heads origin "release/$version" >/dev/null; then
            echo "  La branche release/$version existe déjà sur GitHub."
        else
            break
        fi
    else
        echo "  Format attendu : X.Y ou X.Y.Z (chiffres), par exemple 0.2 ou 0.2.1."
    fi
    wanted=""
done

branch="release/$version"
echo
echo "Version : $current → $version (branche $branch)"
ask_yes "Continuer ?" || die "annulé"

git rev-parse -q --verify "refs/heads/$branch" >/dev/null &&
    die "la branche locale $branch existe déjà (git branch -D $branch pour la supprimer)"

# From here on, undo everything if a step fails before the push.
pushed=0
cleanup() {
    [ "$pushed" -eq 0 ] || return 0
    echo "Échec : retour sur main, branche $branch supprimée." >&2
    git checkout -q -- . 2>/dev/null || true
    git switch -q main 2>/dev/null || true
    git branch -q -D "$branch" 2>/dev/null || true
}
trap cleanup EXIT

git switch -q -c "$branch"
# First "version = " line: [workspace.package] (shared by every crate).
sed -i "0,/^version = \".*\"\$/s//version = \"$version\"/" Cargo.toml
[ "$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)" = "$version" ] ||
    die "impossible de modifier la version dans Cargo.toml"
echo "Mise à jour de Cargo.lock…"
cargo update -q --workspace

echo "Vérifications (format, clippy, tests)…"
cargo fmt --all --check || die "format : lance « cargo fmt --all » sur main puis recommence"
cargo clippy -q --workspace --all-targets --locked -- -D warnings || die "clippy a échoué"
log="$(mktemp)"
if ! cargo test -q --workspace --locked >"$log" 2>&1; then
    grep -E 'FAILED|panicked|error' "$log" | head -20 >&2 || true
    rm -f "$log"
    die "des tests échouent"
fi
grep -E '^test result' "$log" || true
rm -f "$log"

git add Cargo.toml Cargo.lock
git commit -q -m "Release $version"
echo "Envoi de la branche $branch…"
git push -q -u origin "$branch"
pushed=1
git switch -q main

url="$(git remote get-url origin | sed -e 's|^git@github.com:|https://github.com/|' -e 's|\.git$||')"
cat <<EOF

Branche $branch envoyée sur GitHub.
Étapes suivantes :
  1. Ouvrir la pull request : $url/compare/main...$branch?expand=1
  2. La fusionner (« Merge pull request ») une fois les vérifications vertes.
     GitHub publie alors la release v$version avec xdongle_${version}_amd64.deb
     (onglet Actions pour suivre, puis $url/releases).
  3. En local, ensuite : git pull
EOF
