# État — passation

Dernière mise à jour : 2026-12-11. Étape 03 **validée** (manette connectée). Prochaine : étape 04 (GIP).
Détails des essais passés : `HISTORY.md` (archive 2026-12-11), à consulter par `grep -n` uniquement.

## Validation 03 — ✅ 2026-12-11 (commit `0568047`)
- Cause de l'échec : `mt76x2u` prenait le dongle au branchement → puce patchée par le noyau, RX OK mais **aucune émission** (beacon invisible). Remède : `mt76x2u-guard.sh install` + rebranchement (fait par `pairing-test.sh`).
- Essais a (rotation) et b (`--no-pair-scan`) : beacon vu par `iw scan`, `controller … connected` ~2-3 s après `--pair`, `is talking`, 53-54 trames de données, aucun WARN.
- Manette déjà appairée à ce dongle : reconnexion sans bouton d'appairage. Appairage d'une manette neuve (bouton) non testé.
- LED éteinte au démarrage sans client : OK (essai 3 étape 02 validé).
- Capture brute de l'essai 03 : non conservée (`outputs/` vidé en fin d'étape) ; faits utiles ci-dessus.
- Guard obligatoire → à intégrer à `install.sh` (étape 06).

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb` (trait `UsbTransport`, nusb, mock), `mt76` (regs, message, mcu, boot, radio, client, `testing::FakeChip`), `wlan` (`rx` parseur sans allocation, `clients` table 16 WCID, `dongle` logique xone : appairage 60 s, rotation 2 s, garde-fou 30 s, LED).
- `xdongled` : `cli`, `service` (boucle d'événements, file 64, signaux), `readers` (threads EP `0x84`/`0x85`), `pair` (SIGUSR1), `capture`, `probe`.
- Tests : 99 (core 84, xdongled 15). Gros modules de tests dans `<module>/tests.rs`.

## Décisions
- Appairage : `sudo xdongled --pair` (SIGUSR1) + bouton du dongle. Pas de socket. Rotation de canal comme xone.
- `--capture <fichier>` (texte hex) → tests de l'étape 04.
- Réponses MCU attendues aussi à l'exécution (xone). « GIP démarré » = première trame de données acceptée (à affiner étape 04).
- LED : clignote = appairage, fixe = manette, sinon éteinte (pas de clignotement au démarrage).

## Pièges
- Branche `dev/etape-02` (origin), commit `9ac9c91` : non fusionné, à ignorer.
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- `--pair` signale tous les `xdongled` service trouvés.
- Fichier de capture créé par root : à supprimer avec sudo.
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; rumble ≥ 10 ms ; `evdev::process_ff_upload` panique si mauvais code ; `/dev/bus/usb` root → sudo jusqu'à l'étape 06.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes de l'utilisateur horodatées : `journalctl --since … _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré).
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

## En suspens pour l'étape 04
- **D'abord** : analyser `outputs/` de `pairing-test.sh`. Si échec : analyser avant de coder (`never started talking` → données filtrées ou chiffrement exigé → étape 12 avancée).
- Brancher GIP sur `Rx::Data { wcid, payload }` (`xdongled::readers`) ; état GIP par client (buffer chunks préalloué) ; nettoyage à la dissociation.
- Envoi GIP (ACK/handshake) depuis le thread lecteur : `Event` « envoyer » ou émetteur partagé. Choix étape 04.
- Arrêt : POWER off GIP avant `Dongle::shutdown`.
- Tests : rejouer la capture réelle.
