# État — passation

Dernière mise à jour : 2026-12-11. Étape 03 codée, **appairage manette en échec**. Essai scripté `./scripts/pairing-test.sh` (sans sudo) en attente (résultats dans `outputs/`). Étape 04 seulement après un appairage réussi.
Détails des essais passés : `HISTORY.md` (archive 2026-12-11), à consulter par `grep -n` uniquement.

## Validation 03 — en cours
- Ubuntu 26.04 : init OK, `--pair` OK (LED clignote). **Aucune trame manette vue** (3 essais), seulement la rotation de canal puis `no controller paired within 60 s`.
- Hypothèses, dans l'ordre :
  1. Rotation de canal (xone `78a5bbf`, expérimentale ; xow : canal fixe, octet canal du beacon = 0). Corrigé : beacon réécrit à chaque rotation ; `--no-pair-scan` = canal fixe.
  2. Beacon non émis → `iw scan` depuis `wlp2s0` (fait par le script).
  3. xow `writeBeacon` : lit-modifie `BEACON_TIME_CFG` + `CALIBRATION_OP RXDCOC 0` après écriture ; xone non. Piste si 1-2 négatifs.
- Essai 2026-12-11 (commit `465d32c`) : a et b négatifs ; **beacon jamais vu par `iw scan`** (ch 36, carte OK en 5 GHz) ; RX OK (probe req/resp voisins) ; LED éteinte au démarrage (attendu : pas de client). `mt76x2u` avait pris le dongle au branchement (« ROM patch already applied », sondes après chaque arrêt). Séquence beacon/init comparée à xone/xow (ref-reader) : identique.
  4. **Piste en cours** : puce patchée par le noyau. xone et xow écartent `mt76x2u` (blacklist / alias). Le script lance désormais `mt76x2u-guard.sh install` + rebranchement à froid. Si encore négatif : hypothèse 3, puis écarts xone (`clear_keys`, `set_idle_time`, 1 s + WOW avant beacon).
- `scripts/pairing-test.sh` (root) : essais `a` (rotation) puis `b` (`--no-pair-scan`) → `outputs/{summary,log-X,iw-X,capture-X}.txt`.
- Diagnostics `-v` en appairage : trames de gestion (hors beacons), données d'inconnus, demandes d'association, PAIR_REQ, commandes client.
- Debian 13 (autre machine) : sans `firmware-misc-nonfree`, `mt76x2u` peut bloquer la FCE → `timed out waiting for firmware chunk DMA`. Remède : `./scripts/mt76x2u-guard.sh install` + rebrancher. Décision guard dans `install.sh` : étape 06.
- Non vérifié sur matériel : LED éteinte après lecture continue (essai 3 de l'étape 02), capture.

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
