# État — passation

Dernière mise à jour : 2026-12-12. 07, 08 validées ; 09, 10 faites, non testées faute de matériel ; 11 (.deb) validée sur matériel (02e6). Prochaine : 12 (optionnelle).
Archives : `HISTORY.md` (`grep -n` uniquement).

## Ouvert
- 11 : `release.yml` jamais déclenché (1ᵉʳ tag `v0.1.0` à surveiller). Poste de dev : plus rien d'installé après `deb-test.sh` (choix « rien ») → réinstaller (`install.sh` ou `.deb`) avant tout test matériel.
- 10 : 02fe/02f9/091e jamais vus sur matériel ; retour attendu via `scripts/dongle-report.sh` (`outputs/dongle-report.txt`). Si échec : comparer à PROTOCOL §2 (tailles/build) et §6.
- 09 : Partage/palettes jamais vus sur matériel ; si retour d'utilisateur : comparer trames (`--capture`) à PROTOCOL §5 INPUT. Elite 2 Core (`0b22`) sans palettes (comme xone).
- 08 : test en jeu non fait (seulement `fftest`) ; si plainte : `scripts/rumble-test.sh`.

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, `client` public, `testing::FakeChip`), `wlan` (`rx`, `clients`, `dongle`), `gip` (`header`, `packet`, `report`, `receiver`, `host` ; détail : HISTORY étape 09) :
- `xdongle-core::gip::profile` (`Profile`, `Paddles`) : Partage/palettes → `InputReport::extra` (bits `report::extra`) ; `Notice::Input { report, data }`, `Notice::Firmware` ; `Host` envoie `0x4d` (Elite 2 fw ≥ 5.11).
- `xdongled` : `service` (boucle d'événements + `Host`), `readers` → `controllers` (GIP par client, manettes virtuelles), `gamepad` (uinput), `ff`, `control`, `resume`, `pair`, `capture`, `probe`, `stats` (liste complète : HISTORY 2026-12-12 étape 09).
- Tests : 185 (core 133, xdongled 52) + 3 ignorés (uinput réel, `-- --ignored`, OK sur ce poste).
- Paquet (11) : `scripts/build-deb.sh` (dpkg-deb seul) → `target/deb/` ; `packaging/deb/` (maintainer scripts, `control.in`). Fichiers dans `/usr/…` ; `xdongle-fetch-firmware` (dest `/usr/lib/firmware/xdongle`) ; postinst : `mt76x2u-guard.sh release`. `--probe` : `probe::LAYOUTS`.
- `dist/` : règle udev + unité systemd (aussi source du paquet) ; `scripts/install.sh`, `uninstall.sh`, `service-test.sh`, `perf-test.sh`, `rumble-test.sh`, `model-test.sh` (non-régression One S), `dongle-report.sh` (rapport testeurs, masque MAC/série ; aussi non-régression 02e6).

## Décisions
- Paquet (11) : licence Microsoft acceptée par l'installation (choix utilisateur, texte au postinst) ; firmware des 4 modèles, échec réseau non bloquant ; preinst retire l'install script (`/usr/local`, `/etc`) et garde son firmware ; `purge` supprime le firmware. Publication : tag `v<version>`.
- Appairage : `xdongled --pair` → socket (0666, seul `pair` accepté, `Msg::Pair`) ; repli SIGUSR1. Bouton du dongle. Rotation de canal comme xone.
- Service (06) : root bridé (pas de capacités, pas de réseau), lancé par udev `SYSTEMD_WANTS`, pas de `BindsTo` (ré-énumération au boot firmware). Sortie 0 au débranchement, 69 sans dongle/firmware, 1 sinon (relancé). Installation `/usr/local` + `/etc`, garde `mt76x2u` d'office.
- uinput (05, 09) : créée à l'IDENTIFY (repli 1ʳᵉ entrée/Guide ; `announce` oublié à l'extinction pour ne pas recréer), touches selon `Profile`, retirée par `Controllers::retain` (assoc ids lus **avant** le verrou).
- GIP envoi : uniquement depuis la boucle d'événements (`Msg::Gip { wcid, assoc_id, HostEvent }` → `Host` → `Dongle::send_client_data`). ACK inclus (via la file). Séquence unique côté hôte.
- Vibrations (08, SPECS) : gâchettes non pilotées ; `--no-rumble` ; minutage côté hôte.

## Pièges
- `mt76x2u` doit être écarté (garde installée par `install.sh`) sinon aucune émission.
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- File d'événements 64 : ACK perdus si pleine (warn). Les entrées n'y passent pas.
- `fetch-firmware.sh` saute un fichier déjà présent au bon SHA-256 (postinst idempotent). cabextract : « possible N extra bytes at end of file » sur 02fe/02f9/091e = sans gravité (SHA-256 OK).
- Arrêt du service (`apt remove`, `systemctl stop`) : LED du dongle éteinte = normal (dongle éteint proprement).
- Hérités nusb/evdev (copie bulk_in, allocations init, panique `process_ff_upload`) : HISTORY étape 10.
- FF : un dup de fd garde le périphérique uinput vivant → `Waker` réveille `xdongle-ff` à chaque suppression (sinon manette fantôme). `with_ff_effects_max` obligatoire (0 = uploads refusés). L'effacement d'un effet est précédé d'un stop par le noyau.
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes de l'utilisateur horodatées : `journalctl --since … _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré) ; méthode `next` hors `Iterator` refusée.
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

