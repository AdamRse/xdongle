# État — passation

Dernière mise à jour : 2026-12-11. Étape 04 (GIP) **codée**, 1er essai matériel raté (corrigé), 2e essai en attente (`scripts/gip-test.sh`). Ensuite : étape 05 (uinput).
Détails des essais passés : `HISTORY.md`, à consulter par `grep -n` uniquement.

## Validation 04 — essai 1 ❌ (2026-12-11), correctif fait, essai 2 ⏳
- Essai 1 (commit `c867838`) : association OK, ANNOUNCE reçu en boucle, jamais traité → garde-fou 30 s. Cause : données manette = `EVT 0x0c` sur l'EP **événements** (`0x85`), réception GIP branchée sur le seul thread WLAN. Correctif : `Controllers` partagé (Mutex) par les deux lecteurs + test de rejeu de l'ANNOUNCE réel (`readers::tests`).
- Test 2 (appairage) de l'essai 1 : association pendant la rotation, ANNOUNCE sans réponse, cmd client `0x06`, départ ; même cause probable.
- Manette : Xbox One S `045e:02ea`, fw 3.1.1221.0, MAC `7e:ed:80:b6:98:12`.
- Script : `./scripts/gip-test.sh` (compile, sudo, consignes FR, o/n) → `outputs/` (`summary.txt`, `gip-{1,2}.log`, `gip-{1,2}-capture.txt`).
- **Au retour** : analyser `outputs/` ; si OK, ajouter au test de rejeu quelques trames réelles (IDENTIFY chunké, INPUT, STATUS) ; faits → `PROTOCOL.md` ; vider `outputs/` ; ROADMAP 04 → ✅.
- Si pas de handshake : ANNOUNCE traité ? (`client N: Xbox…`) ; IDENTIFY ? (`identified`) ; repli (`no IDENTIFY`) ; envois en `-vv` (`client N <- OutPacket`).

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, `client` public, `testing::FakeChip`), `wlan` (`rx`, `clients`, `dongle`), `gip` :
  - `header` (varint, en-tête pair, itérateur `Packets`), `packet` (`OutPacket` taille fixe `Copy`, `Sequence`), `report` (Announce, Status/Battery, Identify, InputReport, Guide, `Buttons`), `receiver` (chunks, ACK → `Notice`), `host` (`Host` : handshake, minuteries, power off).
- `xdongled` : `cli`, `service` (boucle d'événements + `Host`), `readers` (threads EP → `controllers`), `controllers` (réception GIP par client, logs), `pair`, `capture`, `probe`.
- Tests : 131 (core 111, xdongled 20).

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
