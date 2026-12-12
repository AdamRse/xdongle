# État — passation

Dernière mise à jour : 2026-12-12. 07 validée (ROADMAP). **08 (vibrations) codée, validation matérielle en attente** : `scripts/rumble-test.sh` → `outputs/summary.txt` (+ `rumble-journal.log`, `rumble-fftest.log`).
Archives : `HISTORY.md` (`grep -n` uniquement).

## Ouvert
- 08 : valider sur matériel (fftest fort/léger, arrêt seul après 5 s, entrées intactes, jeu facultatif). Si OK : ROADMAP 08 ✅, supprimer ou garder le script.
- (06) warn « did not answer every command… mt76x2u » trompeur après reset à chaud ; cause 1ʳᵉ init KO non établie (PROTOCOL §2 « Reset »).

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, `client` public, `testing::FakeChip`), `wlan` (`rx`, `clients`, `dongle`), `gip` :
  - `header` (varint, en-tête pair, itérateur `Packets`), `packet` (`OutPacket` taille fixe `Copy`, `Sequence`), `report` (Announce, Status/Battery, Identify, InputReport, Guide, `Buttons`), `receiver` (chunks, ACK → `Notice`), `host` (`Host` : handshake, minuteries, power off).
- `xdongle-core::gip::rumble` (`Mixer`, `FfEvent`) ; `Host` : `HostEvent::Ff`, coalescence 10 ms.
- `xdongled` : `ff` (thread `xdongle-ff`, `Waker`), `cli`, `stats` (latence), `alloc_count` (tests), `service` (boucle d'événements + `Host`, boucle de ré-init, `Unavailable` → code 69), `control` (socket `/run/xdongle/control`), `resume` (`SuspendWatch`), `readers` (threads EP → `controllers`), `controllers` (réception GIP par client, logs, manettes virtuelles), `gamepad` (uinput : `Backend`/`Pad`, `Uinput`, `Gamepad`, `testing::FakeBackend`), `pair`, `capture`, `probe`.
- Tests : 169 (core 121, xdongled 48) + 2 ignorés (uinput réel, `-- --ignored`, OK sur ce poste).
- `dist/` : règle udev + unité systemd ; `scripts/install.sh`, `uninstall.sh`, `service-test.sh`, `perf-test.sh`, `rumble-test.sh`.

## Décisions
- Appairage : `xdongled --pair` → socket (0666, seul `pair` accepté, `Msg::Pair`) ; repli SIGUSR1. Bouton du dongle. Rotation de canal comme xone.
- Service (06) : root bridé (pas de capacités, pas de réseau), lancé par udev `SYSTEMD_WANTS`, pas de `BindsTo` (ré-énumération au boot firmware). Sortie 0 au débranchement, 69 sans dongle/firmware, 1 sinon (relancé). Installation `/usr/local` + `/etc`, garde `mt76x2u` d'office.
- Veille (06) : `SuspendWatch` (BOOTTIME − MONOTONIC, toutes les 2 s) → `End::Resumed` ; `End::Unplugged` → `wait_dongle` 10 s (vide la file : messages des anciens lecteurs) → ré-init complète ; sinon fin.
- GIP (04) : réception dans les lecteurs (`Controllers` sous Mutex) ; handshake xone + repli xow 2 s.
- uinput (05) : créée à l'ANNOUNCE, retirée par `Controllers::retain` (assoc ids lus **avant** le verrou).
- GIP envoi : uniquement depuis la boucle d'événements (`Msg::Gip { wcid, assoc_id, HostEvent }` → `Host` → `Dongle::send_client_data`). ACK inclus (via la file). Séquence unique côté hôte.
- Arrêt : POWER off aux manettes, 100 ms, `Dongle::shutdown`.
- LED dongle : clignote = appairage, fixe = manette, sinon éteinte.
- Vibrations (08, SPECS) : gâchettes non pilotées ; `--no-rumble` ; minutage côté hôte.

## Pièges
- `mt76x2u` doit être écarté (garde installée par `install.sh`) sinon aucune émission.
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- File d'événements 64 : ACK perdus si pleine (warn). Les entrées n'y passent pas.
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; `evdev::process_ff_upload` panique si mauvais code (filtré par `UInputCode`) ; `/dev/bus/usb` root (service root, pas de règle de droits).
- FF : un dup de fd garde le périphérique uinput vivant → `Waker` réveille `xdongle-ff` à chaque suppression (sinon manette fantôme). `with_ff_effects_max` obligatoire (0 = uploads refusés). L'effacement d'un effet est précédé d'un stop par le noyau.
- evdev 0.13 : pas de `Drop` explicite, la fermeture du fd détruit le périphérique ; `emit` ajoute SYN_REPORT (2 `write`) ; `build()` panique si nom ≥ 80 o ; `BTN_X`/`BTN_Y` = `BTN_NORTH`/`BTN_WEST`.
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.
- Partage/DLI : `Identify::has_interface(GUID_SHARE/GUID_DLI)` (étape 09) ; PAIR_REQ d'une manette neuve non testé.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes de l'utilisateur horodatées : `journalctl --since … _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré) ; méthode `next` hors `Iterator` refusée.
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

