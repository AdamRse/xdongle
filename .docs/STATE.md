# État — passation

Dernière mise à jour : 2026-12-20 (B01). Roadmap terminée. Travail piloté par `BACKLOG.md` (une tâche = un agent).
Archives : `HISTORY.md` (`grep -n`).

## Ouvert
- B01 validé (2026-12-20). Non-régression veille/boot : `scripts/sleep-boot-test.sh` (+ `--after-reboot`). `service-test.sh` (veille) écrit avant le hook de veille : attendus à revoir si relancé.
- B02 : publication par PR `release/*` jamais essayée (1ʳᵉ à surveiller : onglet Actions). v0.1.0 (tag) publiée OK. Poste de dev : `.deb` 0.1.0 (build B01).
- Jamais vus sur matériel : 02fe/02f9/091e (retour `dongle-report.sh` ; sinon PROTOCOL §2, §6), Partage/palettes (`--capture` vs PROTOCOL §5), vibrations en jeu (`rumble-test.sh`).

## Code (vue d'ensemble, détails : `grep -n 'pub fn' <fichier>`)
- `xdongle-core` : `usb`, `mt76` (regs, message, mcu, boot, radio, client, `testing::FakeChip`), `wlan` (rx, clients, dongle), `gip` (header, packet, report, receiver, host, profile).
- `xdongled` : `service` (boucle d'événements + `Host`), `readers` → `controllers` (GIP par client, manettes virtuelles), `gamepad` (uinput), `ff`, `control`, `resume`, `pair`, `capture`, `probe`, `stats`.
- Tests : 191 (core 138, xdongled 53) + 3 ignorés (uinput réel, `-- --ignored`).
- Paquet (11) : `scripts/build-deb.sh` → `target/deb/` (un seul `.deb`, anciens supprimés) ; `packaging/deb/`. Fichiers `/usr/…` ; firmware `/usr/lib/firmware/xdongle`. `--probe` : `probe::LAYOUTS`.
- `dist/` : règle udev (+ LPM off), unité systemd, hook de veille `xdongle-sleep` → `/usr/lib/systemd/system-sleep/xdongle` (install.sh et paquet). Scripts de test : README « Structure ».

## Décisions
- Paquet (11) : licence Microsoft acceptée par l'installation (choix utilisateur, texte au postinst) ; firmware des 4 modèles, échec réseau non bloquant ; preinst retire l'install script (`/usr/local`, `/etc`) et garde son firmware ; `purge` supprime le firmware. Versions (B02) : build local `X.Y.Z+dev.<date>.g<commit>`, `--release` = exacte (CI). Version changée seulement par `scripts/update.sh` → PR `release/X.Y.Z` fusionnée → `release.yml` : tag + release Latest (tag `GITHUB_TOKEN` : ne déclenche rien d'autre, tout dans un job). Tag manuel `v*` en secours.
- Appairage : `xdongled --pair` → socket (0666, seul `pair` accepté, `Msg::Pair`) ; repli SIGUSR1. Bouton du dongle. Rotation de canal comme xone.
- Service (06) : root bridé, lancé par udev `SYSTEMD_WANTS`, pas de `BindsTo`. Sortie 0 au débranchement, 69 sans dongle/firmware **ou dongle qui ne répond pas** (timeouts, `Unresponsive` : B01, pas de relance), 1 sinon (relancé). 2 tentatives d'init max.
- Veille (B01) : hook systemd-sleep : `stop` avant (arrêt propre), `start` 2 s après réveil (`systemd-run`, asynchrone). Détection de reprise interne conservée en repli.
- Firmware déjà résident (B01) : quiesce xone avant reset, lectures keepalive (15 ms) au lieu de 500 ms muets. Jamais de reset USB (xone : puce perdue). Pas de garde-fou `early_stop` (rebranchement ignoré ensuite : refusé).
- uinput (05, 09) : créée à l'IDENTIFY (repli 1ʳᵉ entrée/Guide ; `announce` oublié à l'extinction pour ne pas recréer), touches selon `Profile`, retirée par `Controllers::retain` (assoc ids lus **avant** le verrou).
- GIP envoi : uniquement depuis la boucle d'événements (`Msg::Gip { wcid, assoc_id, HostEvent }` → `Host` → `Dongle::send_client_data`). ACK inclus (via la file). Séquence unique côté hôte.
- Vibrations (08, SPECS) : gâchettes non pilotées ; `--no-rumble` ; minutage côté hôte.

## Pièges
- `mt76x2u` doit être écarté (garde installée par `install.sh`) sinon aucune émission.
- Ordre au démarrage : `Dongle::new` → `Readers::start` → ensuite seulement des commandes.
- Jamais `Shared::clients` verrouillé pendant une commande MCU (interblocage).
- Un seul lecteur par EP IN : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- File d'événements 64 : ACK perdus si pleine (warn). Les entrées n'y passent pas.
- Dongle bloqué (B01) : absent de `lsusb`, boot/veille +65 s ; seul un débranchement physique le récupère (ports alimentés PC éteint). Journaux noyau : `journalctl -b -k -o json` + `_SOURCE_MONOTONIC_TIMESTAMP`.
- Arrêt du service (`apt remove`, `systemctl stop`) : LED du dongle éteinte = normal (dongle éteint proprement).
- FF : un dup de fd garde le périphérique uinput vivant → `Waker` réveille `xdongle-ff` à chaque suppression (sinon manette fantôme). `with_ff_effects_max` obligatoire (0 = uploads refusés). L'effacement d'un effet est précédé d'un stop par le noyau.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Commandes sudo de l'utilisateur : `journalctl _COMM=sudo`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré) ; méthode `next` hors `Iterator` refusée.
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

