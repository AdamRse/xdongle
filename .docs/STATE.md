# État — passation

Dernière mise à jour : 2026-12-11. Étape 05 (uinput) **codée, validation matérielle en attente** (`./scripts/uinput-test.sh`, branche `dev/etape-05` fusionnée). Étape 04 validée.
Détails des essais passés : `HISTORY.md`, à consulter par `grep -n` uniquement.

## Validation 05 — ⏳
- Lancer `./scripts/uinput-test.sh` → `outputs/summary.txt` (+ `uinput-service.log`, `uinput-evtest.log`).
- À vérifier : création, droits du nœud (`uaccess`/`ID_INPUT_JOYSTICK`), **RB au repos** (`evtest --query`, ouvert depuis 04), sens Y (haut = négatif), gâchettes, croix, Guide, valeurs au repos, test en jeu, suppression à l'extinction et à l'arrêt.
- Si un jeu/Steam refuse la manette : essayer `BUS_VIRTUAL` (xone) au lieu de `BUS_USB`.

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, `client` public, `testing::FakeChip`), `wlan` (`rx`, `clients`, `dongle`), `gip` :
  - `header` (varint, en-tête pair, itérateur `Packets`), `packet` (`OutPacket` taille fixe `Copy`, `Sequence`), `report` (Announce, Status/Battery, Identify, InputReport, Guide, `Buttons`), `receiver` (chunks, ACK → `Notice`), `host` (`Host` : handshake, minuteries, power off).
- `xdongled` : `cli`, `service` (boucle d'événements + `Host`), `readers` (threads EP → `controllers`), `controllers` (réception GIP par client, logs, manettes virtuelles), `gamepad` (uinput : `Backend`/`Pad`, `Uinput`, `Gamepad`, `testing::FakeBackend`), `pair`, `capture`, `probe`.
- Tests : 143 (core 111, xdongled 32).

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
- uinput (05) : `Controllers<B: Backend>` partagé lecteurs + boucle (`service` le crée, `Readers::start` le reçoit). Manette créée à l'ANNOUNCE dans le thread lecteur (une fois par assoc_id) ; échec de création → warn, réception continue. Écriture en erreur → manette retirée. Boucle : `retain` après `host.retain` (assoc ids lus **avant** le verrou : jamais deux verrous). Mapping/plages xpad, sticks bruts (zone morte aux jeux), nom `Microsoft <modèle>`, `BUS_USB`.

## Pièges
- `mt76x2u` doit être écarté (`mt76x2u-guard.sh install` + rebranchement) sinon aucune émission ; à intégrer à `install.sh` (étape 06).
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- File d'événements 64 : ACK perdus si pleine (warn). Les entrées n'y passent pas.
- `--pair` signale tous les `xdongled` service trouvés. Fichier de capture créé par root.
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; rumble ≥ 10 ms ; `evdev::process_ff_upload` panique si mauvais code ; `/dev/bus/usb` root → sudo jusqu'à l'étape 06.
- evdev 0.13 : pas de `Drop` explicite, la fermeture du fd détruit le périphérique ; `emit` ajoute SYN_REPORT (2 `write`) ; `build()` panique si nom ≥ 80 o ; `BTN_X`/`BTN_Y` = `BTN_NORTH`/`BTN_WEST`.
- Entrées en triple : `Gamepad::input` n'écrit que les changements (rien pour les répétitions).
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.
- Partage/DLI : `Identify::has_interface(GUID_SHARE/GUID_DLI)` (étape 09) ; PAIR_REQ d'une manette neuve non testé.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes de l'utilisateur horodatées : `journalctl --since … _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré) ; méthode `next` hors `Iterator` refusée.
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

