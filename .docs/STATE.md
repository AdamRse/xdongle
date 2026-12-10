# État — passation

Dernière mise à jour : création de la structure (avant étape 00).

## Fait
- Structure : `CLAUDE.md`, `.docs/*`, `README.md`, `LICENSE` (GPL-2.0, texte officiel).
- Workspace Cargo : `xdongle-core` (lib vide), `xdongled` (bin affichant la version).
- `rust-toolchain.toml` : Rust 1.100.1 + rustfmt + clippy.
- `scripts/setup-dev.sh` : préparation d'une machine de dev (apt + rustup + gh).
- CI GitHub Actions : fmt, clippy, test.
- Dépôt GitHub : `git@github.com:AdamRse/xdongle.git`, branche `main`.

## Décisions
- Licence GPL-2.0-or-later.
- Workspace 2 crates.
- Périmètre : Xbox One, multi-manettes, vibrations, Series X|S / Elite. Pas d'audio.
- Distribution : scripts puis `.deb`.
- Livraison : fusion + push direct sur `main` autorisés (précautions dans `WORKFLOW.md` §10), plus de PR.
- Portabilité : `rust-toolchain.toml` + `scripts/setup-dev.sh` + section README « Reprendre le développement ».

## Pièges
- Machine de dev initiale : pas de compilateur C au départ → `build-essential` requis (linker `cc`), sinon `cargo build` échoue (`cargo check` passe).
- `gh` absent au départ : installé par `setup-dev.sh`, puis `gh auth login`.

## En suspens pour l'étape 00
- Modèle de dongle inconnu : demander à l'utilisateur de le brancher et de fournir `lsusb | grep 045e`.
- Choix des crates (USB, uinput, logs).
- Affiner `ROADMAP.md` après la recherche.
