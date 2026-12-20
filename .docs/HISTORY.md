# Historique — archives de STATE.md

Ne pas lire par défaut. Consulter par `grep -n` si une piste de `STATE.md` y renvoie.
Ajouts : en tête, sections datées, contenu retiré de `STATE.md` tel quel.

## 2026-12-20 — B02 — Mise à jour du paquet et publication des versions

- Constat : `apt install ./x.deb` de même version qu'installée → « déjà la dernière version », rien ne se passe (builds locaux successifs tous en 0.1.0). Version différente : dpkg fait déjà la mise à jour (prerm `upgrade` arrête le service, postinst `configure <ancienne>` : firmware valide conservé par `fetch-firmware` (SHA-256), udev trigger relance le service).
- Choix utilisateur : suffixe `+dev` pour les builds locaux ; branche `release/X.Y.Z` ; vérifs fmt/clippy/tests dans le script avant push.
- `+dev.<date>` : > X.Y.Z (release dont on part), < X.Y.(Z+1) (release suivante). Cas limite ignoré : build local sur la branche `release/X.Y.Z` > release X.Y.Z.
- `update.sh` testé sur clone avec origine nue locale : saisies invalides refusées, branche existante refusée, annulation, push OK (Cargo.toml + Cargo.lock seuls modifiés). Workflow GitHub non testable en local.
- Release v0.1.0 (tag manuel, ancien `release.yml`) : publiée avec `xdongle_0.1.0_amd64.deb`.

## 2026-12-20 — B01 — Dongle 02e6 bloqué : boot +65 s, sortie de veille +65 s

### Constat (diagnostic initial du backlog, résumé)
- Boot : 1 min 12 « kernel », écrans noirs ; `usb 1-7: device descriptor read/64, error -110` 4,5 → 47 s, puis `not accepting address` jusqu'à 70 s. Énumération sérialisée sur le hub racine : `1-6.1` attend jusqu'à 47,5 s. Noyau : « attempt power cycle » du port sans effet.
- Veille S3 : mêmes tentatives, bureau ~65 s après `suspend exit`. Dongle débranché → normal.
- Boot -4 (15/12) : `firmware already running: resetting it` → après load IVB, erreur USB → « dropped off the bus » → **aucune ré-énumération au journal noyau** (même adresse) → toutes les lectures en timeout → 3 essais × 6 relances systemd → `start-limit-hit`. Depuis : dongle plus énuméré.
- Boots -9 à -5 : chemin reset + ré-upload OK à chaque boot/reprise (sans décrochage).

### Analyse
- Cause probable : puce plantée au démarrage du firmware sur reset à chaud, puis martelée. xone : un trou de ~500 ms après load IVB (LPM USB 2.0) fait décrocher une puce « à chaud », en boucle ; xone lit en continu (keepalive) et vide les EP (quiesce) avant le reset. Xdongle faisait un `sleep(500 ms)`.
- Aucun projet (xone, xow, mainline) ne réinitialise MCU/USB à l'arrêt : firmware résident = normal.
- Noyau : `early_stop` (par port) limite à 2 essais mais `ignore_event` persiste : rebranchement ignoré tant que `early_stop` ≠ 0 → refusé par l'utilisateur. `usbcore.initial_descriptor_timeout` (5000 ms) non touché.

### Fait
- `mt76::boot` : quiesce avant reset, keepalive pendant le démarrage, `Mt76Error::Unresponsive` (1ʳᵉ lecture ou lecture après réouverture en timeout).
- `service` : 2 tentatives, timeouts/Unresponsive → sortie 69 + consigne « unplug the dongle for 10 s ».
- udev : `power/usb2_hardware_lpm` = 0. Hook systemd-sleep (stop/start).
- Test : `scripts/sleep-boot-test.sh` (+ `--after-reboot`).

### Validation matérielle (2026-12-20)
- Dongle récupéré par débranchement 10 s. LPM : `disabled`.
- 3 × veille (réveil RTC) : 0 erreur USB, hook `dongle stopped` puis relance OK, bureau < 5 s, manette reconnectée.
- Redémarrage à chaud et arrêt complet : noyau 6,35 / 6,38 s (avant : 72 s), 0 erreur USB ; arrêt propre au boot précédent ; firmware résident même après arrêt complet → reset + ré-upload OK du 1ᵉʳ coup (`firmware running` 0,65 s, prêt 1,8 s).
- Script de test : abandon sous `set -e`/`pipefail` quand `grep` ne trouve rien (corrigé).

## 2026-12-12 — étape 11 (retiré de STATE)
- (06) warn « did not answer… » trompeur après reset à chaud : HISTORY étape 10.
- Veille (06) : `SuspendWatch` (BOOTTIME − MONOTONIC, toutes les 2 s) → `End::Resumed` ; `End::Unplugged` → `wait_dongle` 10 s (vide la file : messages des anciens lecteurs) → ré-init complète ; sinon fin.
- GIP (04) : réception dans les lecteurs (`Controllers` sous Mutex) ; handshake xone + repli xow 2 s.
- PAIR_REQ d'une manette neuve non testé.
- Hérités nusb/evdev (copie bulk_in, allocations init, panique `process_ff_upload`) : HISTORY étape 10.
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.
- `xdongle-core::model` : `DongleModel::firmware_build` (build attendu) ; `FirmwareHeader::is_published_for` → warn service/`--probe` si autre build (pas de refus). Chip id loggé en info.
- `xdongle-core::gip::rumble` (`Mixer`, `FfEvent`) ; `Host` : `HostEvent::Ff`, coalescence 10 ms.
- evdev 0.13 : pas de `Drop` explicite, la fermeture du fd détruit le périphérique ; `emit` ajoute SYN_REPORT (2 `write`) ; `build()` panique si nom ≥ 80 o ; `BTN_X`/`BTN_Y` = `BTN_NORTH`/`BTN_WEST`.

## Archive STATE 2026-12-12 (étape 10)
- Arrêt : POWER off aux manettes, 100 ms, `Dongle::shutdown`.
- LED dongle : clignote = appairage, fixe = manette, sinon éteinte.
- (06) warn « did not answer every command… mt76x2u » trompeur après reset à chaud ; cause 1ʳᵉ init KO non établie (PROTOCOL §2 « Reset »).
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; `evdev::process_ff_upload` panique si mauvais code (filtré par `UInputCode`) ; `/dev/bus/usb` root (service root, pas de règle de droits).

## Archive STATE 2026-12-12 (étape 09)
  - `header` (varint, en-tête pair, itérateur `Packets`), `packet` (`OutPacket` taille fixe `Copy`, `Sequence`), `report` (Announce, Status/Battery, Identify, InputReport, Guide, `Buttons`), `receiver` (chunks, ACK → `Notice`), `host` (`Host` : handshake, minuteries, power off).
- `xdongled` : `ff` (thread `xdongle-ff`, `Waker`), `cli`, `stats` (latence), `alloc_count` (tests), `service` (boucle d'événements + `Host`, boucle de ré-init, `Unavailable` → code 69), `control` (socket `/run/xdongle/control`), `resume` (`SuspendWatch`), `readers` (threads EP → `controllers`), `controllers` (réception GIP par client, logs, manettes virtuelles), `gamepad` (uinput : `Backend`/`Pad`, `Uinput`, `Gamepad`, `testing::FakeBackend`), `pair`, `capture`, `probe`.

## Archive STATE 2026-12-12 (étape 08 codée)
- Scripts d'essai 04/05 lancent `xdongled` à la main : arrêter le service installé avant (Busy).
- `--pair` (repli signal) signale tous les `xdongled` service trouvés. Fichier de capture créé par root.
- Socket : sans `/run` inscriptible (lancement à la main non root) → warn, signaux seulement. Fichier périmé (SIGKILL) remplacé si personne n'écoute.
- Entrées en triple : `Gamepad::input` n'écrit que les changements (rien pour les répétitions).
- Validation 07 (i5-7300HQ, 4 threads) : 8012 trames, latence moyenne 13,9 µs, 99,8 % < 50 µs ; max 1,47 ms (1 trame, sans doute l'ANNOUNCE : création uinput). CPU repos 0,07 % (22 réveils/s), usage 0,9 % (270 réveils/s). Aucune optimisation nécessaire.

## Archive STATE 2026-12-12 (étape 07 validée)
- Fait : 0 allocation sur le chemin d'entrée (test) ; latence mesurée en continu (`stats`, SPECS « Performance »).
- `evdev` `emit` : 0 allocation, 2 `write` ; fusion refusée (choix utilisateur).
- À faire : `perf-test.sh` → reporter CPU, réveils/s, latence ; clore 07.
- Ouvert (06) : warn « did not answer every command… mt76x2u » trompeur après reset à chaud ; cause 1ʳᵉ init KO non établie (PROTOCOL §2 « Reset »).

## Archive STATE 2026-12-12 (étape 07 codée)
- Validation 06 ✅ 2026-12-12 — essai 1 : install, (dé)branchement, `--pair` sans sudo, manette, veille → ré-init, SIGKILL, arrêt propre OK ; sandbox sans capacité OK (security 2.9).
- Essai 2 `--warm` : 0 échec service ; 1 retry interne (après SIGKILL). POWER_SAVING_OP (20) à chaud : jamais de réponse, sans effet.

## Archive STATE 2026-12-12 (étape 06 validée)
### Validation 06 — 🔄 essai 1 OK (2026-12-12), essai 2 `--warm` en attente
- Essai 1 : install, (dé)branchement, `--pair` sans sudo, manette, veille → ré-init, SIGKILL, arrêt propre : **OK**. Sandbox sans capacité OK (security 2.9).
- Défaut : init à chaud (firmware résident) KO à la 1ʳᵉ tentative, systemd relançait (PROTOCOL §2 « Reset ») → retry interne ×3.
- Essai 2 : `./scripts/service-test.sh --warm` → attendu `service_failures: 0`, `init_retries` ≥ 0.


## Archive STATE 2026-12-12 (étape 06 essai 1)
### Validation 06 — ⏳
- `./scripts/service-test.sh` (utilisateur, sudo demandé) → `outputs/summary.txt` (ok/ko auto, o/n utilisateur) + `service-journal.log`, `service-probe.log`, `service-security.log`, `service-install.log`, `service-pair.log`.
- Points à risque : sandbox sans capacité (EPERM usbfs/uinput ?), ré-init après veille (chemin « firmware déjà chargé » de l'étape 02 : reset), `udevadm trigger` au premier démarrage, socket après SIGKILL.


## Archive STATE 2026-12-11 (étape 06 codée)
### Décisions retirées (toujours en vigueur, détail)
- GIP réception : threads lecteurs, `controllers::Controllers` partagé (Mutex ; 16 `Receiver`, 4 Kio préalloués chacun). Entrées : décodées et loguées (`-v` boutons, `-vv` tout), sans allocation ni passage par la file.
- Handshake xone : ANNOUNCE → IDENTIFY ; IDENTIFY → 700 ms → POWER on, LED, rumble stop. Repli xow : pas d'IDENTIFY en 2 s → init quand même. Pas d'AUTHENTICATE ni de numéro de série.
- `gip_started` (garde-fou 30 s) : premier paquet GIP valide (`RxHandler::gip_started`), plus « données reçues ».
- Événements GIP d'un client parti (assoc_id ≠) ignorés ; `Host::retain` purge à chaque tour.
- STATUS non connecté : log + oubli du handshake ; le client Wi-Fi reste (la manette se dissocie seule).
- Accessoires (client id > 0) : ACK des paquets simples, rien d'autre.
- uinput (05) : `Controllers<B: Backend>` partagé lecteurs + boucle (`service` le crée, `Readers::start` le reçoit). Manette créée à l'ANNOUNCE dans le thread lecteur (une fois par assoc_id) ; échec de création → warn, réception continue. Écriture en erreur → manette retirée. Boucle : `retain` après `host.retain` (assoc ids lus **avant** le verrou : jamais deux verrous). Mapping/plages xpad, sticks bruts (zone morte aux jeux), nom `Microsoft <modèle>`, `BUS_USB`.

### Validation 05 — ✅ 2026-12-11
- `uinput-test.sh` : nœud `event16` + `js0`, `ID_INPUT_JOYSTICK`, ACL `uaccess` pour l'utilisateur ; RB relâché au repos (anomalie 04 non reproduite) ; 11 boutons, sticks, gâchettes, croix OK ; suppression extinction/arrêt + recréation OK ; 0 warn.
- Non testé : jeu réel. Si un jeu/Steam refuse la manette : essayer `BUS_VIRTUAL` (xone).


## Archive STATE 2026-12-11 (étape 05 validée)
### Validation 05 — ⏳
- Lancer `./scripts/uinput-test.sh` → `outputs/summary.txt` (+ `uinput-service.log`, `uinput-evtest.log`).
- À vérifier : création, droits du nœud (`uaccess`/`ID_INPUT_JOYSTICK`), **RB au repos** (`evtest --query`, ouvert depuis 04), sens Y (haut = négatif), gâchettes, croix, Guide, valeurs au repos, test en jeu, suppression à l'extinction et à l'arrêt.
- Si un jeu/Steam refuse la manette : essayer `BUS_VIRTUAL` (xone) au lieu de `BUS_USB`.

## Archive STATE 2026-12-11 (étape 05 codée)

- Piège retiré : branche `dev/etape-02` (origin), commit `9ac9c91` : non fusionné, à ignorer.

## Validation 04 — ✅ 2026-12-11 (commit `1cf03e9`)
- Manette Xbox One S `045e:02ea` fw 3.1.1221.0 : handshake complet, LED manette fixe, boutons, Guide, batterie, extinction à l'arrêt ; reconnexion pendant l'appairage OK.
- 1er essai raté : données manette = `EVT 0x0c` sur l'EP événements → `Controllers` partagé par les deux lecteurs.
- **Point ouvert** : RB signalé enfoncé en permanence (`0x2000` dans tous les rapports) ; l'utilisateur pense l'avoir décoincé → revérifier avec `evtest` à l'étape 05.
- Non testé : PAIR_REQ d'une manette jamais appairée (la sienne se reconnecte sans).
- Faits matériels : `PROTOCOL.md` §5 « Constaté sur matériel ». Trames réelles : tests `controllers::tests::replays_the_real_capture`, `readers::tests`.
- Diagnostic : `./scripts/gip-test.sh` conservé (README).

## Pour l'étape 05
- Brancher uinput dans `controllers` (threads lecteurs) : `Notice::Input` / `Guide` → `VirtualDevice` du client ; création à `Announce` (VID/PID/version), suppression au départ / STATUS éteint.
- Partage/DLI : `Identify::has_interface(GUID_SHARE/GUID_DLI)` (étape 09).
- Entrées en triple (même état, séquences différentes) : sans effet sur uinput (état identique), ne pas les dédoublonner par séquence.
- Mode appairage reste actif après une reconnexion (jusqu'au timeout 60 s) : à revoir si gênant.

## Archive STATE 2026-12-11 (validation étape 04)

## Validation 04 — essai 1 ❌ (2026-12-11), correctif fait, essai 2 ⏳
- Essai 1 (commit `c867838`) : association OK, ANNOUNCE reçu en boucle, jamais traité → garde-fou 30 s. Cause : données manette = `EVT 0x0c` sur l'EP **événements** (`0x85`), réception GIP branchée sur le seul thread WLAN. Correctif : `Controllers` partagé (Mutex) par les deux lecteurs + test de rejeu de l'ANNOUNCE réel (`readers::tests`).
- Test 2 (appairage) de l'essai 1 : association pendant la rotation, ANNOUNCE sans réponse, cmd client `0x06`, départ ; même cause probable.
- Manette : Xbox One S `045e:02ea`, fw 3.1.1221.0, MAC `7e:ed:80:b6:98:12`.
- Script : `./scripts/gip-test.sh` (compile, sudo, consignes FR, o/n) → `outputs/` (`summary.txt`, `gip-{1,2}.log`, `gip-{1,2}-capture.txt`).
- **Au retour** : analyser `outputs/` ; si OK, ajouter au test de rejeu quelques trames réelles (IDENTIFY chunké, INPUT, STATUS) ; faits → `PROTOCOL.md` ; vider `outputs/` ; ROADMAP 04 → ✅.
- Si pas de handshake : ANNOUNCE traité ? (`client N: Xbox…`) ; IDENTIFY ? (`identified`) ; repli (`no IDENTIFY`) ; envois en `-vv` (`client N <- OutPacket`).

- Essai 2 (commit `1cf03e9`) : handshake OK (test 1 et 2), LED manette fixe, Guide, batterie, extinction OK. Boutons décodés mais RB signalé enfoncé en permanence (`00 20` dans les rapports) → script « absent » car il cherchait `buttons A$` (corrigé). Test 2 : manette déjà appairée → reconnexion pendant l'appairage, pas de PAIR_REQ.

## Archive STATE 2026-12-11 (fin de codage étape 04)

## Validation 03 — ✅ 2026-12-11 (commit `0568047`)
- Cause de l'échec : `mt76x2u` prenait le dongle au branchement → puce patchée par le noyau, RX OK mais **aucune émission** (beacon invisible). Remède : `mt76x2u-guard.sh install` + rebranchement (fait par `pairing-test.sh`).
- Essais a (rotation) et b (`--no-pair-scan`) : beacon vu par `iw scan`, `controller … connected` ~2-3 s après `--pair`, `is talking`, 53-54 trames de données, aucun WARN.
- Manette déjà appairée à ce dongle : reconnexion sans bouton d'appairage. Appairage d'une manette neuve (bouton) non testé.
- LED éteinte au démarrage sans client : OK (essai 3 étape 02 validé).
- Capture brute de l'essai 03 : non conservée (`outputs/` vidé en fin d'étape) ; faits utiles ci-dessus.
- Guard obligatoire → à intégrer à `install.sh` (étape 06).

## En suspens pour l'étape 04
- **D'abord** : analyser `outputs/` de `pairing-test.sh`. Si échec : analyser avant de coder (`never started talking` → données filtrées ou chiffrement exigé → étape 12 avancée).
- Brancher GIP sur `Rx::Data { wcid, payload }` (`xdongled::readers`) ; état GIP par client (buffer chunks préalloué) ; nettoyage à la dissociation.
- Envoi GIP (ACK/handshake) depuis le thread lecteur : `Event` « envoyer » ou émetteur partagé. Choix étape 04.
- Arrêt : POWER off GIP avant `Dongle::shutdown`.
- Tests : rejouer la capture réelle.


## 2026-12-11 — Validation 03 (avant succès)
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

## Archive 2026-12-11 (fin étape 03, avant allègement)


Dernière mise à jour : 2026-12-11, étape 03 codée, **appairage manette en échec** (voir « Validation 03 — Ubuntu »). Diagnostics ajoutés ; essai 2 inexploitable (`--pair` pas envoyé) → nouvel essai scripté `sudo ./scripts/pairing-test.sh` en attente (résultats dans `outputs/`). Prochaine : **étape 04** seulement après un appairage réussi.

### Validation 03 — Ubuntu 26.04 (2026-12-11)
- Init OK, `--pair` OK (LED clignote, `pairing for 60 s`). **Aucune trame de la manette vue** en 3 essais (manette allumée avant/après, bouton d'appairage manette maintenu → clignotement rapide) : seuls des `pairing scan: channel X -> Y` toutes les 2 s, puis `no controller paired within 60 s`.
- Log fourni commence à `channel 6 -> 11` (canal de départ inconnu : init avait choisi 36 sur Debian) ; demander les lignes de démarrage.
- Rien n'était loggé des trames reçues (sauf manette connue) → aveugle.
- Hypothèses :
  1. Rotation de canal (xone `78a5bbf`, 2026-02, « petit dongle », expérimentale ; xow et xone d'avant : canal fixe, octet canal du beacon = 0) : la balise gardait le canal de départ alors que le dongle écoutait ailleurs → manette envoyée sur le mauvais canal, ou manette et dongle qui tournent chacun de leur côté.
  2. Balise non émise (TX radio muet) → vérif `iw scan` depuis la carte interne `wlp2s0` (ath10k, 5 GHz OK).
  3. Différence xow : `writeBeacon` lit-modifie `BEACON_TIME_CFG` (garde l'intervalle) et refait `CALIBRATION_OP RXDCOC 0` après chaque écriture de beacon ; xone non. Piste suivante si 1-2 négatifs.
- Essai 2 (09:28-09:33) **inexploitable** : `journalctl _COMM=sudo` montre `--pair` envoyé une seule fois (1er lancement, log écrasé par un relancement `tee` sur le même fichier), essai B sans `--pair` ; résultats `iw` non conservés. Fichiers `outputs/` = init seule. Leçon : procédure à 2 terminaux trop fragile → `scripts/pairing-test.sh`.
- `scripts/pairing-test.sh` (root) : essais `a` (rotation) puis `b` (`--no-pair-scan`) ; par essai : service en arrière-plan → `dongle ready` → SIGUSR1 → `iw dev <carte> scan` filtré sur la MAC du dongle (`iw-X.txt`, scan complet supprimé : réseaux voisins) → attente `connected`/timeout → SIGINT. Sorties `outputs/{summary,log-X,iw-X,capture-X}.txt`, rendues à `$SUDO_USER`. Testé avec faux service (sans root, `iw` refusé → « scan failed »).
- Astuce agent : `journalctl --since … _COMM=sudo` liste les commandes réellement lancées par l'utilisateur (horodatées).
- Correctifs/diagnostics (commit `903d943`) :
  - `Frame::Management` (trames de gestion non gérées) ; en appairage, `-v` logge toute trame de gestion sauf beacons (`pairing: management frame …`), données d'inconnus, demandes d'association (acceptées/ignorées), PAIR_REQ, autres commandes client.
  - `Mt76::write_beacon` public ; rotation → beacon réécrit avec le nouveau canal.
  - `--no-pair-scan` (`Dongle::set_channel_scan(false)`) : appairage sur canal fixe.
  - Log `pairing for 60 s on channel N`.


### Validation 03 — essais du 2026-12-10 (nouvelle machine : Debian 13, noyau 6.12)
- Machine : **Debian 13 trixie** (pas Ubuntu), `firmware-misc-nonfree` **absent** → pas de `mediatek/mt7662u*.bin`. `mt76x2u` chargé mais son probe échoue (« kernel driver: none bound »).
- Essai A : `timed out waiting for firmware chunk DMA` au 1er chunk (`FCE_DMA_ADDR` = 0 → chemin « upload à froid », jamais testé avant). Hypothèse : probe raté de `mt76x2u` (`usb_reset_device`, `power_on`, puis `mcu_set_radio_state(false)` envoyé sans firmware) laisse la FCE bloquée. Code noyau lu : `mt76x2/usb.c`, `usb_init.c`, `usb_mcu.c` (v6.12).
- Conseil donné : `./scripts/mt76x2u-guard.sh install` + rebrancher. **L'utilisateur ne l'a pas fait** (statut à vérifier : `./scripts/mt76x2u-guard.sh status`).
- Essai B (relance simple, peut-être après rebranchement : inconnu) : ✅ upload à froid OK, `firmware running`, chip `7612`, MAC `62:45:b4:f2:8d:fc`, canal 36 (puissance 42), `dongle ready`, Ctrl+C → `dongle stopped`. Aucun warning « no response » → attente des réponses MCU via le lecteur OK. Lecteurs : 5 messages EP `0x85`, 1305 EP `0x84` en quelques secondes (trames radio ambiantes, toutes jetées sans erreur).
- Non rapporté : comportement de la LED (essai 3 de l'étape 02). Non fait : `--pair`, manette, capture (fichier vide hormis en-tête).
- À faire si l'essai A se reproduit : soit guard (`install` puis rebrancher), soit `firmware-misc-nonfree` ; puis ajouter des logs de diagnostic sur timeout DMA (`FCE_DMA_LEN`, `FCE_DMA_ADDR`, CFG `0x80` WLAN_FUN_CTRL, CFG `0x148`) et envisager un reset (DEV_MODE `0x01` ou WLAN reset) avant l'upload à froid. Décider à l'étape 06 si `install.sh` pose le guard sur Debian.

### Fait
- Étapes 00-01 : recherche, outillage, firmware, détection. Détails : historique git.
- Étape 02 (init MT76) : `mt76::{regs, message, mcu, boot, radio, testing}`, `bring_up`, service. Essai 2 : init OK sur matériel, LED restait clignotante → correctif « lire les EP IN en continu » (essai 3 non fait).
- Étape 03 :
  - `xdongle-core::wlan::rx` : `parse_message` → `Message::{CommandResponse, Button, ClientLost, Frame, Event, Ignored}` ; `Frame::{Data, AssociationRequest, Disassociation, ClientCommand, Management, Other}` ; RXWI, L2PAD, `MPDU_LEN`, en-têtes 802.11. Emprunte le buffer (zéro allocation).
  - `mt76::client` : `send_wlan`, `pair_client`, `associate_client`, `remove_client`, `send_client_data` (PACKET_TX, max `MAX_CLIENT_DATA` = 1556 o), `set_channel(idx)`, `channel_index`, `channels`.
  - `mt76::ResponseSignal` + `Mt76::attach_responses` : après l'init, les commandes attendent leur réponse via le lecteur EP `0x85` (xone). Réactivé seulement si aucune réponse manquée pendant l'init.
  - `wlan::clients::ClientTable` : 16 slots, `assoc_id`, quarantaine 1 s, `accept_data` (→ premier message ?).
  - `wlan::dongle` : `RxHandler` (threads lecteurs : réponses → signal, données → `Rx::Data`, reste → `Event`) ; `Dongle` (boucle : `handle(Event, now)`, `tick(now)`, `next_deadline()`, `set_pairing`, `start_ready_blink`, `send_client_data`, `shutdown`). Logique xone : appairage 60 s, rotation canal 2 s, garde-fou 30 s, ré-association d'un client muet, LED.
  - `xdongled` : `readers` (remplace `drain`) ; `service` (file bornée 64, thread signaux SIGINT/SIGTERM/SIGUSR1, boucle d'événements, arrêt propre ou « dongle unplugged ») ; `pair` (`--pair` : `/proc/*/comm` = `xdongled`, hors `--pair`/`--probe`, `rustix::kill_process` SIGUSR1, EPERM → indice sudo) ; `capture` (`--capture <fichier>` : `<s> rx <wcid> <hex>` + lignes `#` de contexte, flush par ligne).
  - Vérifié sans matériel : `--pair` sur faux processus `xdongled` (signal reçu) ; service sans root → arrêt propre « permission denied ». **Rien envoyé au dongle par l'agent.**
- Tests : 99 (core 84, xdongled 15).

### Décisions (formulaire étape 03, 2026-12-10)
- Essai 3 (étape 02) fait par l'utilisateur **avec** la validation 03 (pas d'attente).
- Appairage : `sudo xdongled --pair` (SIGUSR1) en voie principale ; bouton du dongle aussi actif. Pas de socket.
- Rotation de canal pendant l'appairage : oui, comme xone.
- Captures : option `--capture <fichier>` (texte) → tests de l'étape 04.
- Agent : attente des réponses MCU aussi à l'exécution (xone) ; « GIP démarré » = première trame de données acceptée (à affiner étape 04).
- 2026-12-11 (formulaire refait, mêmes réponses + LED) : **plus de clignotement « prêt »** au démarrage. `Dongle::start` met la LED à l'état repos (éteinte). LED : clignote = appairage, fixe = manette, sinon éteinte.

### Pièges
- Branche `dev/etape-02` (origin) : dernier commit `9ac9c91` = docs écrites depuis une copie locale périmée, **non fusionné**, à ignorer. Toujours `git pull` sur `main` avant de lire `STATE.md`.
- **Non vérifié sur matériel** : tout l'étape 03 + essai 3 (LED off après lecture continue). Si la LED ne s'éteint toujours pas : le MCU ignore les commandes après l'init → à creuser avant tout (logs `-vv`).
- Ordre au démarrage : `Dongle::new` (attache le signal) → `Readers::start` → **ensuite seulement** des commandes. Sinon 1 s d'attente puis plus d'attente pour toute la session.
- Ne jamais garder `Shared::clients` verrouillé pendant une commande MCU (réponse livrée par un lecteur qui peut vouloir le verrou → interblocage).
- Un seul lecteur par EP IN (contrat `UsbTransport`) : `Mt76::wait_response` ne lit plus l'EP après `attach_responses`.
- `--pair` signale **tous** les `xdongled` service trouvés ; un `xdongled` lancé avec d'autres options one-shot (`-h`, `-V`) recevrait SIGUSR1 et mourrait (fenêtre minuscule).
- Fichier de capture créé par root (sudo) : lisible par tous (umask), à supprimer avec sudo.
- Mock : `bulk_in` rend `Timeout` immédiatement → lecteurs en boucle active dans les tests (courts, sans impact).
- Hérités : `bulk_in` nusb copie le buffer ; control transfers nusb allouent (init) ; rumble ≥ 10 ms ; `evdev::process_ff_upload` panique si mauvais code ; `/dev/bus/usb` root → sudo jusqu'à l'étape 06 ; `/dev/uinput` OK.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. Nouvelle machine (2026-12-10) : `cabextract`, `7z`, `shellcheck`, `evtest` présents. Sources xone/xow : cloner dans `/tmp` si besoin (pas dans le dépôt).
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (`unreachable!` toléré).
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

### En suspens pour l'étape 04
- **D'abord** : finir la validation 03 (LED, `--pair`, manette, capture) ; demander à l'utilisateur la LED de l'essai B et si le dongle avait été rebranché. Si échec : analyser avant de coder.
  - Rien après `pairing for 60 s` : manette sur un autre canal malgré la rotation ? bouton d'appairage de la manette tenu jusqu'au clignotement rapide ? Logs `-vv` (trames `Other`).
  - `connected` puis `never started talking` : données filtrées (vérifier `addr2`/WCID dans `-vv`) ou chiffrement exigé (log `asks for encryption`) → étape 12 avancée.
- Brancher le parseur GIP sur `Rx::Data { wcid, payload }` (`xdongled::readers`) ; état GIP par client (buffer chunks préalloué) ; nettoyage à la dissociation (événement `Disassociate` → étape 04 doit aussi notifier la couche GIP).
- Envoi GIP depuis la boucle d'événements (`Dongle::send_client_data`) : les ACK/handshake GIP partent du thread lecteur → prévoir un `Event` « envoyer » ou un émetteur partagé (buffer + mutex). Choix à faire étape 04.
- Arrêt : POWER off GIP avant `Dongle::shutdown`.
- Tests : rejouer le fichier de capture réel.
- Bouton du dongle : vérifier dans les logs si un appui court suffit (`dongle button pressed`).
