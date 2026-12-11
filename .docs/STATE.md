# État — passation

Dernière mise à jour : 2026-12-11. Étape 04 (GIP) **validée** (`scripts/gip-test.sh`). Ensuite : étape 05 (uinput).
Détails des essais passés : `HISTORY.md`, à consulter par `grep -n` uniquement.

## Validation 04 — ✅ 2026-12-11 (commit `1cf03e9`)
- Manette Xbox One S `045e:02ea` fw 3.1.1221.0 : handshake complet, LED manette fixe, boutons, Guide, batterie, extinction à l'arrêt ; reconnexion pendant l'appairage OK.
- 1er essai raté : données manette = `EVT 0x0c` sur l'EP événements → `Controllers` partagé par les deux lecteurs.
- **Point ouvert** : RB signalé enfoncé en permanence (`0x2000` dans tous les rapports) ; l'utilisateur pense l'avoir décoincé → revérifier avec `evtest` à l'étape 05.
- Non testé : PAIR_REQ d'une manette jamais appairée (la sienne se reconnecte sans).
- Faits matériels : `PROTOCOL.md` §5 « Constaté sur matériel ». Trames réelles : tests `controllers::tests::replays_the_real_capture`, `readers::tests`.
- Diagnostic : `./scripts/gip-test.sh` conservé (README).

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, `client` public, `testing::FakeChip`), `wlan` (`rx`, `clients`, `dongle`), `gip` :
  - `header` (varint, en-tête pair, itérateur `Packets`), `packet` (`OutPacket` taille fixe `Copy`, `Sequence`), `report` (Announce, Status/Battery, Identify, InputReport, Guide, `Buttons`), `receiver` (chunks, ACK → `Notice`), `host` (`Host` : handshake, minuteries, power off).
- `xdongled` : `cli`, `service` (boucle d'événements + `Host`), `readers` (threads EP → `controllers`), `controllers` (réception GIP par client, logs), `pair`, `capture`, `probe`.
- Tests : 132 (core 111, xdongled 21).

## Décisions
- Appairage : `sudo xdongled --pair` (SIGUSR1) + bouton du dongle. Rotation de canal comme xone.
- GIP réception : threads lecteurs, `controllers::Controllers` partagé (Mutex ; 16 `Receiver`, 4 Kio préalloués chacun). Entrées : décodées et loguées (`-v` boutons, `-vv` tout), sans allocation ni passage par la file.
- GIP envoi : uniquement depuis la boucle d'événements (`Msg::Gip { wcid, assoc_id, HostEvent }` → `Host` → `Dongle::send_client_data`). ACK inclus (via la file). Séquence unique côté hôte.
- Handshake xone : ANNOUNCE → IDENTIFY ; IDENTIFY → 700 ms → POWER on, LED, rumble stop. Repli xow : pas d'IDENTIFY en 2 s → init quand même. Pas d'AUTHENTICATE ni de numéro de série.
- `gip_started` (garde-fou 30 s) : premier paquet GIP valide (`RxHandler::gip_started`), plus « données reçues ».
- Événements GIP d'un client parti (assoc_id ≠) ignorés ; `Host::retain` purge à chaque tour.
- STATUS non connecté : log + oubli du handshake ; le client Wi-Fi reste (la manette se dissocie seule).
- Arrêt : POWER off à toutes les manettes annoncées, 100 ms, puis `Dongle::shutdown` (choix utilisateur : manettes éteintes).
- Accessoires (client id > 0) : ACK des paquets simples, rien d'autre.
- LED dongle : clignote = appairage, fixe = manette, sinon éteinte.

## Pièges
- Branche `dev/etape-02` (origin), commit `9ac9c91` : non fusionné, à ignorer.
- `mt76x2u` doit être écarté (`mt76x2u-guard.sh install` + rebranchement) sinon aucune émission ; à intégrer à `install.sh` (étape 06).
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- File d'événements 64 : ACK perdus si pleine (warn). Les entrées n'y passent pas.
- `--pair` signale tous les `xdongled` service trouvés. Fichier de capture créé par root.
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; rumble ≥ 10 ms ; `evdev::process_ff_upload` panique si mauvais code ; `/dev/bus/usb` root → sudo jusqu'à l'étape 06.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes de l'utilisateur horodatées : `journalctl --since … _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré) ; méthode `next` hors `Iterator` refusée.
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

## Pour l'étape 05
- Brancher uinput dans `controllers` (threads lecteurs) : `Notice::Input` / `Guide` → `VirtualDevice` du client ; création à `Announce` (VID/PID/version), suppression au départ / STATUS éteint.
- Partage/DLI : `Identify::has_interface(GUID_SHARE/GUID_DLI)` (étape 09).
- Entrées en triple (même état, séquences différentes) : sans effet sur uinput (état identique), ne pas les dédoublonner par séquence.
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.
