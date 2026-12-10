# Spécifications

## Objectif
- Driver Linux userspace : dongle USB sans fil Xbox One + manettes Xbox One (puis Series X|S, Elite).
- Manette exposée comme manette standard (uinput). Pas d'UI, pas de personnalisation.

## Périmètre
- Inclus : boutons/sticks/gâchettes, plusieurs manettes (jusqu'à 8), vibrations, Series X|S / Elite.
- Exclu : casque audio, manettes filaires USB, interface graphique, remapping.

## Matériel
- Dongle : puce Wi-Fi MediaTek MT76xx, protocole GIP propriétaire.
- Modèle prioritaire : **[À COMPLÉTER étape 00 : `lsusb | grep 045e`]**.
- IDs connus (à confirmer étape 00) : `045e:02e6` (2015), `045e:02fe` (2017), `045e:02f9`, `045e:091e`.

## Architecture
- 100 % espace utilisateur : libusb (dongle) + uinput (manettes virtuelles). Aucun module kernel.
- Un seul processus, démarré à la demande (udev → systemd) au branchement du dongle.
- Workspace Cargo :
  - `crates/xdongle-core` (lib) : USB, MT76, Wi-Fi, GIP, abstraction manette. Réutilisable. Pas de `main`, pas de logique systemd.
  - `crates/xdongled` (bin) : service, CLI, logs, intégration uinput/systemd.
- Accès matériel derrière des traits → tests avec mocks / trames simulées.
- Couches (à confirmer étape 00) : `usb` → `mt76` → `wlan` → `gip` → `input` (uinput).

## Firmware
- Propriétaire Microsoft. **Jamais dans le dépôt** (`.gitignore` : `/firmware/`).
- Récupéré par script depuis la source officielle (détails : étape 00 / `PROTOCOL.md`).

## Choix techniques
- Licence : **GPL-2.0-or-later** (compatible xow GPL-2.0-or-later ; xone GPL-2.0 → reprise possible en GPL-2.0).
- Rust : version figée dans `rust-toolchain.toml` (rustup).
- Crates : à choisir étape 00 (libusb : `rusb` probable ; uinput ; logs ; erreurs : `thiserror` côté lib).
- Dépendances système : `build-essential`, `pkg-config`, `libusb-1.0-0-dev`.
- Distribution : scripts `install.sh`/`uninstall.sh` (étape 06), puis paquet `.deb` (étape 11).
- Cible : Debian/Ubuntu/Mint en priorité.

## Performance
- Aucune allocation dans la boucle de lecture des entrées (buffers préalloués, tailles fixes).
- Latence ajoutée < 1 ms.
- CPU au repos (manette connectée, inactive) ~0 % : I/O bloquantes ou événementielles, pas de polling actif.
- Viser les vieilles machines.

## Conventions
- `cargo fmt`, `cargo clippy -D warnings`, `cargo test` verts avant chaque commit.
- `unwrap`/`expect` interdits hors tests (lints workspace dans `Cargo.toml`, `clippy.toml`).
- Erreurs explicites : `Result` + types d'erreur dédiés dans la lib.
- Code inspiré de xow/xone : commentaire citant fichier source + licence.
- Code, commentaires, commits : anglais. `.docs/` : français télégraphique. `README.md` : français.
- Branches : `dev/etape-XX`, fusionnée dans `main` puis push (précautions : `WORKFLOW.md` §10).
