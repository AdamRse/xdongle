# État — passation

Dernière mise à jour : 2026-12-12. Étape 06 validée ; étape 07 (performance) **validée**. Prochaine : 08 (vibrations).
Archives : `HISTORY.md` (`grep -n` uniquement).

## Validation 07 — ✅ 2026-12-12 (i5-7300HQ, 4 threads)
- Latence ajoutée : 8012 trames, moyenne 13,9 µs, 99,8 % < 50 µs ; max 1,47 ms (1 trame, sans doute l'ANNOUNCE : création uinput).
- CPU repos 0,07 % (22 réveils/s, manette connectée) ; usage 0,9 % (270 réveils/s). Aucune optimisation nécessaire.
- 0 allocation chemin d'entrée (test) ; `emit` evdev 2 `write`, fusion refusée (choix utilisateur).
- Ouvert (06) : warn « did not answer every command… mt76x2u » trompeur après reset à chaud ; cause 1ʳᵉ init KO non établie (PROTOCOL §2 « Reset »).

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, `client` public, `testing::FakeChip`), `wlan` (`rx`, `clients`, `dongle`), `gip` :
  - `header` (varint, en-tête pair, itérateur `Packets`), `packet` (`OutPacket` taille fixe `Copy`, `Sequence`), `report` (Announce, Status/Battery, Identify, InputReport, Guide, `Buttons`), `receiver` (chunks, ACK → `Notice`), `host` (`Host` : handshake, minuteries, power off).
- `xdongled` : `cli`, `stats` (latence), `alloc_count` (tests), `service` (boucle d'événements + `Host`, boucle de ré-init, `Unavailable` → code 69), `control` (socket `/run/xdongle/control`), `resume` (`SuspendWatch`), `readers` (threads EP → `controllers`), `controllers` (réception GIP par client, logs, manettes virtuelles), `gamepad` (uinput : `Backend`/`Pad`, `Uinput`, `Gamepad`, `testing::FakeBackend`), `pair`, `capture`, `probe`.
- Tests : 158 (core 111, xdongled 47).
- `dist/` : règle udev + unité systemd ; `scripts/install.sh`, `uninstall.sh`, `service-test.sh`, `perf-test.sh`.

## Décisions
- Appairage : `xdongled --pair` → socket (0666, seul `pair` accepté, `Msg::Pair`) ; repli SIGUSR1. Bouton du dongle. Rotation de canal comme xone.
- Service (06) : root bridé (pas de capacités, pas de réseau), lancé par udev `SYSTEMD_WANTS`, pas de `BindsTo` (ré-énumération au boot firmware). Sortie 0 au débranchement, 69 sans dongle/firmware, 1 sinon (relancé). Installation `/usr/local` + `/etc`, garde `mt76x2u` d'office.
- Veille (06) : `SuspendWatch` (BOOTTIME − MONOTONIC, toutes les 2 s) → `End::Resumed` ; `End::Unplugged` → `wait_dongle` 10 s (vide la file : messages des anciens lecteurs) → ré-init complète ; sinon fin.
- GIP (04, détails archivés HISTORY 2026-12-11 « 06 codée ») : réception dans les threads lecteurs (`Controllers` sous Mutex, sans allocation) ; handshake xone + repli xow 2 s.
- uinput (05) : manette créée à l'ANNOUNCE (thread lecteur), retirée via `Controllers::retain` (boucle ; assoc ids lus **avant** le verrou : jamais deux verrous).
- GIP envoi : uniquement depuis la boucle d'événements (`Msg::Gip { wcid, assoc_id, HostEvent }` → `Host` → `Dongle::send_client_data`). ACK inclus (via la file). Séquence unique côté hôte.
- Arrêt : POWER off à toutes les manettes annoncées, 100 ms, puis `Dongle::shutdown` (choix utilisateur : manettes éteintes).
- LED dongle : clignote = appairage, fixe = manette, sinon éteinte.

## Pièges
- `mt76x2u` doit être écarté (garde installée par `install.sh`) sinon aucune émission.
- Scripts d'essai 04/05 lancent `xdongled` à la main : arrêter le service installé avant (Busy).
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- File d'événements 64 : ACK perdus si pleine (warn). Les entrées n'y passent pas.
- `--pair` (repli signal) signale tous les `xdongled` service trouvés. Fichier de capture créé par root.
- Socket : sans `/run` inscriptible (lancement à la main non root) → warn, signaux seulement. Fichier périmé (SIGKILL) remplacé si personne n'écoute.
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; rumble ≥ 10 ms ; `evdev::process_ff_upload` panique si mauvais code ; `/dev/bus/usb` root (service root, pas de règle de droits).
- evdev 0.13 : pas de `Drop` explicite, la fermeture du fd détruit le périphérique ; `emit` ajoute SYN_REPORT (2 `write`) ; `build()` panique si nom ≥ 80 o ; `BTN_X`/`BTN_Y` = `BTN_NORTH`/`BTN_WEST`.
- Entrées en triple : `Gamepad::input` n'écrit que les changements (rien pour les répétitions).
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.
- Partage/DLI : `Identify::has_interface(GUID_SHARE/GUID_DLI)` (étape 09) ; PAIR_REQ d'une manette neuve non testé.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes de l'utilisateur horodatées : `journalctl --since … _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré) ; méthode `next` hors `Iterator` refusée.
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

