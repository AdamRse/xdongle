# État — passation

Dernière mise à jour : fin de l'étape 00 (recherche). Prochaine : **étape 01**.

## Fait
- Structure : `CLAUDE.md`, `.docs/*`, `README.md`, `LICENSE` (GPL-2.0).
- Workspace Cargo : `xdongle-core` (lib vide), `xdongled` (bin affichant la version). Aucun code applicatif encore.
- `rust-toolchain.toml` : Rust 1.100.1 + rustfmt + clippy. `scripts/setup-dev.sh`. CI GitHub Actions (fmt, clippy, test).
- Étape 00 :
  - dongle identifié : `045e:02e6` (détails `SPECS.md` « Matériel ») ;
  - `PROTOCOL.md` complet (USB, firmware, init MT76, Wi-Fi, GIP, modèles, sources) ;
  - `SPECS.md` : conflit noyau, crates, firmware, exposition uinput ;
  - `ROADMAP.md` affinée (+ étape 12 optionnelle chiffrement).

## Décisions (étape 00)
- Conflit `mt76x2u` : **détachement au démarrage** du seul dongle (pas de blacklist globale). Repli possible : alias modprobe ciblé (méthode xow), à proposer à l'utilisateur seulement si nécessaire.
- USB : **nusb** (100 % Rust) → plus de dépendance libusb.
- Authentification/chiffrement GIP : **reporté** (étape 12 optionnelle).
- Référence d'implémentation : xone (dlundqvist) pour MT76/GIP (plus robuste : attente des réponses MCU, effacement des clés, idle time, RF patch) ; xow pour l'organisation userspace (threads, signaux).
- Threads bloquants, pas de runtime async.
- uinput : crate `evdev`, identité VID/PID réelle de la manette.
- Firmware : `/usr/local/lib/firmware/xdongle/xdongle_<pid>.bin` ; réutilise aussi les fichiers xone/xow s'ils existent.

## Pièges
- **`mt76x2u` capture le dongle** (noyau ≥ 6.x, ici 7.0) : interface `wlx6245b4f28dfc`, firmware MediaTek générique chargé dans la puce. Le reset firmware de xone ne ré-uploade pas → insuffisant ici. Tester la méthode xow (reset IVB `0x01` + ré-upload) à l'étape 02.
- Le chip se **déconnecte brièvement de l'USB** ~après le load IVB : attendre 500 ms avant de poller (xone). Avec nusb, le handle peut devenir invalide → prévoir réouverture.
- SRAM des clés WCID non initialisée → effacer à l'init, sinon manette associée mais muette.
- RF patch (`0x0130` bit 19) obligatoire aussi au démarrage à froid, sinon pas de beacon.
- MCU sans contrôle de flux : pendant l'init, attendre chaque réponse (séquence) sinon blocage jusqu'au débranchement.
- Rumble : ≥ 10 ms entre paquets.
- `evdev::process_ff_upload` panique si mauvais code d'événement.
- Droits actuels : `/dev/bus/usb/001/xxx` = `root:root 664` → l'utilisateur ne peut pas ouvrir le dongle sans sudo (règle udev étape 06). `/dev/uinput` a une ACL (`+`).
- Shell non interactif de l'agent : `cargo` absent du `PATH` → `export PATH=$HOME/.cargo/bin:$PATH`.
- Machine de dev : `cabextract`/`bsdtar` absents, `7z` présent.
- Machine de dev initiale : pas de compilateur C au départ → `build-essential` requis (linker `cc`).

## En suspens pour l'étape 01
- Retirer libusb de CI/`setup-dev.sh`/README, ajouter `cabextract`.
- `fetch-firmware.sh` + `--probe` (détails `ROADMAP.md`).
- `--probe` doit fonctionner sans root si possible (énumération sysfs/nusb sans ouverture) ; ouverture du dongle = étape 02.
- Ajouter dépendances : `nusb 0.2`, `thiserror 2`, `log 0.4` (core) ; `anyhow 1`, `env_logger 0.11`, `lexopt 0.3` (xdongled). `evdev`/`signal-hook` plus tard.

## Notes pour l'étape 03 (retour utilisateur)
- Bouton du dongle : l'utilisateur l'appuie ~2 s « pour l'allumer » → en réalité appairage (EVT `0x04`), pas d'interrupteur radio. Vérifier : appui court suffit-il ? EVT émis à l'appui ou après 2 s ?
- Préférence utilisateur : **appairage sans bouton** (commande CLI / `SIGUSR1`) = voie principale. Bouton = raccourci secondaire. Si l'appairage logiciel s'avère impossible → repli bouton, le signaler.
