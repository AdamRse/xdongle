# Roadmap

> **Archive** : roadmap terminée le 2026-12-20. Travail suivant : `.docs/BACKLOG.md`. L'étape 12 (optionnelle) n'est pas planifiée ; la reprendre = l'ajouter au backlog.

Statuts : `🔲 à faire` · `🔄 en cours` · `✅ fait` · `⏸️ bloqué`
Ordre strict. Références protocole : `PROTOCOL.md` (§ indiqués).

## 00 — Recherche ✅
- Dongle utilisateur : `045e:02e6` ; conflit noyau `mt76x2u` constaté.
- xow / xone étudiés, licences vérifiées (GPL-2.0-or-later), firmware officiel vérifié (URL + SHA-256).
- `PROTOCOL.md` rédigé ; crates choisies (`SPECS.md`).

## 01 — Outillage, firmware, détection du dongle ✅
- Retirer `libusb-1.0-0-dev` de la CI, de `setup-dev.sh` et du README (nusb = 100 % Rust) ; ajouter `cabextract`.
- `scripts/fetch-firmware.sh` (PROTOCOL §2) : table PID → URL/fichier/SHA-256 ; avertissement licence + `--accept-license` ; extraction `cabextract` (repli `7z`/`bsdtar`) ; vérif SHA-256 ; installation `/usr/local/lib/firmware/xdongle/xdongle_<pid>.bin` ; dossier temporaire nettoyé.
- `xdongle-core` :
  - modèles de dongle (PID, nom, fichier firmware) ;
  - parsing + validation de l'en-tête firmware (tests sur en-tête synthétique) ;
  - trait `UsbTransport` (control in/out vendeur, bulk out, bulk in) + impl mock ;
  - impl nusb (ouverture par VID/PID, `detach_and_claim_interface`, endpoints `0x04`/`0x84`/`0x85`).
- `xdongled` : CLI (`lexopt`), logs (`env_logger`), `--probe` : dongle détecté (modèle, bus/port), pilote noyau lié (lecture sysfs), firmware trouvé (chemin + taille valide), droits d'accès USB. **Lecture seule** : pas de détachement.
- Validation : `xdongled --probe` sur le dongle réel. ✅ (sans root ; accès USB refusé attendu → udev étape 06)
- Fait en plus : `fetch-firmware.sh --dest` (tests), `list_dongles` sans ouverture.

## 02 — Initialisation du dongle (MT76) 🔄 (code fait, validation matérielle « essai 3 » en attente, faite avec celle de l'étape 03)
- Couche `mt76` sur `UsbTransport` : registres (MULTI/CFG), efuse, messages MCU (info/padding/trailer), attente des réponses EP `0x85` (séquence 1..15). ✅
- Upload firmware ; firmware déjà présent → reset IVB + ré-upload (méthode xow). ✅
- Init radio complète (PROTOCOL §3), LED, arrêt propre. ✅
- Déconnexion après load IVB → ré-énumération (même port) + réouverture (`mt76::bring_up`). ✅
- `xdongled` sans option = service : init, attente Ctrl+C/SIGTERM, arrêt propre. ✅
- Repli prêt : `scripts/mt76x2u-guard.sh install|remove|status` (alias modprobe ciblé 02e6/02fe, méthode xow). ✅
- Tests : séquences USB comparées à un faux chip (`mt76::testing::FakeChip`). ✅
- **Validation** : `sudo xdongled -v` → `dongle ready`, `wlx…` disparue ; Ctrl+C → `dongle stopped`. ⏳ utilisateur

## 03 — Appairage et association Wi-Fi ✅
- Threads de lecture EP `0x84`/`0x85` (`xdongled::readers`), buffer unique par thread, décodage via `wlan::RxHandler`. ✅ (1 transfert en vol par EP : suffisant ? à voir étape 07)
- Décodage RX (FCE info, RXWI, 802.11, L2PAD) : `wlan::rx`. ✅
- Réponses MCU après l'init : attente via `ResponseSignal` alimenté par le lecteur (comme xone). ✅
- Appairage : `sudo xdongled --pair` (SIGUSR1) + bouton du dongle ; timeout 60 s ; réponse PAIR_REQ ; rotation de canal toutes les 2 s si rien entendu (xone). ✅
- Table de clients (16 WCID, quarantaine 1 s), association, retrait (disassoc, EVT client perdu), garde-fou 30 s sans données, ré-association d'un client muet. ✅
- Envoi `PACKET_TX` vers un client (`Dongle::send_client_data`, utilisé étape 04). ✅ code
- `--capture <fichier>` : trames reçues des manettes (texte hex) pour les tests de l'étape 04. ✅
- Essai Ubuntu 2026-12-11 : échec tant que `mt76x2u` touchait la puce (pas d'émission) ; OK après `mt76x2u-guard.sh` + rebranchement. ✅
- `mt76x2u-guard.sh` obligatoire → à intégrer à `install.sh` (étape 06).
- Appairage d'une manette jamais appairée (bouton) : non testé (manette déjà connue) → à revérifier étape 04.
- **Validation** : essai 3 de l'étape 02 (LED) + `sudo xdongled --pair` → `controller … connected`, `… is talking` ; capture fournie. ✅ 2026-12-11

## 04 — Protocole GIP ✅
- En-tête varint, chunks (buffer préalloué par client), ACK, plusieurs paquets par trame (PROTOCOL §5) : `gip::{header, receiver}`. ✅
- Handshake : ANNOUNCE → IDENTIFY → (700 ms) POWER on → LED → rumble stop ; repli sans IDENTIFY (xow) ; POWER off à l'arrêt : `gip::host`. ✅
- Rapports d'entrée Xbox One, bouton Guide (VIRTUAL_KEY), batterie (STATUS) : `gip::report`, logs dans `xdongled::controllers`. ✅
- Pas d'authentification (étape 12).
- Réception dans le thread WLAN (`Rx::Data { wcid, assoc_id, payload }`) ; envois par la boucle d'événements (`Msg::Gip` → `Host` → `Dongle::send_client_data`). `gip_started` = premier paquet GIP valide. ✅
- Tests unitaires sur trames construites d'après xone/xow + rejeu de trames réelles (IDENTIFY chunké, INPUT, STATUS, Guide). ✅
- Essai 1 raté : données des manettes sur l'EP événements (`EVT 0x0c`), corrigé.
- **Validation** : `./scripts/gip-test.sh` → handshake, LED manette fixe, boutons, Guide, batterie, extinction, reconnexion en appairage. ✅ 2026-12-11
- RB « enfoncé en permanence » : non reproduit à l'étape 05 (relâché au repos). Ouvert : PAIR_REQ d'une manette neuve non testé.

## 05 — Manette virtuelle uinput ✅
- `xdongled::gamepad` : `VirtualDevice` evdev par manette, VID/PID réels, version = fw majeur.mineur, nom `Microsoft <modèle>`, `BUS_USB`, mapping/plages xpad-xone, seules les valeurs changées écrites (tableau fixe, pas d'allocation). ✅
- `controllers` : création à l'ANNOUNCE (une seule fois), entrées + Guide ; suppression au STATUS éteint, au changement d'assoc_id, au départ Wi-Fi (`Controllers::retain` depuis la boucle) et à l'arrêt. Trait `Backend` (faux en test). ✅
- Zone morte : laissée aux jeux (choix utilisateur), `flat 128` déclaré comme xpad.
- **Validation** : `./scripts/uinput-test.sh` → création, RB au repos (cf. 04), boutons/axes/croix sous `evtest`, test en jeu facultatif, suppression extinction/arrêt. ✅ 2026-12-11 (test en jeu non fait)
- Essai 1 raté : script ne trouvait pas le nœud (`Handlers=eventN` en premier champ), corrigé.

## 06 — Service système ✅
- Règle udev `SYSTEMD_WANTS` (pas de changement de droits : service root bridé, choix utilisateur). ✅
- Unité systemd à la demande, sandbox sans capacité, relance sur erreur (sauf code 69) ; fin seule au débranchement. ✅
- Appairage sans sudo : socket `/run/xdongle/control` (choix utilisateur). ✅
- Veille/reprise : détection BOOTTIME/MONOTONIC + ré-init complète ; dongle perdu → attente 10 s → ré-init (choix utilisateur ; pas de logind). ✅
- `scripts/install.sh` / `uninstall.sh` (firmware, garde `mt76x2u` d'office, `/usr/local`). ✅
- `--probe` : installation + service. ✅
- **Validation** : `./scripts/service-test.sh` → install, débranchement/rebranchement, `--pair` sans sudo, veille, SIGKILL, arrêt propre. ✅ 2026-12-12 (essai 1).
- Init à chaud KO à la 1ʳᵉ tentative (relance systemd) → retry interne ×3 ; vérifié `service-test.sh --warm` (0 échec). ✅ 2026-12-12
- Si la sandbox bloque (EPERM sur usbfs/uinput) : retirer `CapabilityBoundingSet=` vide en premier.

## 07 — Performance ✅
- Audit zéro allocation dans la boucle d'entrée : allocateur de comptage (tests), 500 trames d'entrée simulées → 0 allocation. ✅
- Latence ajoutée mesurée en continu (fin lecture USB → fin écriture uinput) : résumé au journal à l'arrêt, toutes les 5 min en `-v`. ✅
- CPU au repos / en utilisation + réveils : `scripts/perf-test.sh`. ✅ 2026-12-12 : latence moyenne 13,9 µs (99,8 % < 50 µs), CPU repos 0,07 %, usage 0,9 %.
- Optimisations : écriture uinput fusionnée (1 syscall au lieu de 2) **refusée** (choix utilisateur) ; aucune autre nécessaire.

## 08 — Vibrations ✅
- `FF_RUMBLE` + `FF_GAIN` uinput → GIP RUMBLE (moteurs principaux ; gâchettes non pilotées, choix utilisateur), coalescence ≥ 10 ms (PROTOCOL §5). ✅
- Minutage/mélange côté hôte (sémantique ff-memless). ✅
- `--no-rumble`. ✅
- Validation : `scripts/rumble-test.sh` (`fftest`). ✅ 2026-12-12 : fort/léger ressentis, arrêt seul à 5,000 s, entrées intactes, 4 paquets, 0 warn. Test en jeu non fait.

## 09 — Manettes Series X|S et Elite ✅ (non testé sur Series/Elite)
- Détection modèle (PID ANNOUNCE + interfaces IDENTIFY) : `gip::profile`. ✅
- Bouton Partage (`KEY_RECORD`), palettes Elite / Elite 2 selon firmware (`BTN_GRIP*`), paquet `0x4d`, paquet FIRMWARE `0x0c`. ✅
- Manette virtuelle créée après IDENTIFY (repli : 1ʳᵉ entrée). ✅
- Validation : pas de manette Series/Elite (trames simulées seulement). Non-régression One S `scripts/model-test.sh` ✅ 2026-12-12 : IDENTIFY à ~65 ms, création, boutons, extinction/rallumage OK, 0 Partage/palette, 0 warn.

## 10 — Autres modèles de dongle ✅ (non testé sur 02fe/02f9/091e)
- Init : aucune différence par modèle (xone, xow), seul le firmware change. ✅
- Firmwares 02fe/02f9/091e téléchargés et vérifiés hors ligne (SHA-256, en-tête) ; build attendu par modèle, warn si autre. ✅
- Chip id journalisé (info). ✅
- `scripts/dongle-report.sh` : rapport pour testeurs (masque MAC/série). Essai 02e6 ✅ 2026-12-12 : init, firmware reconnu, manette, boutons, 0 warn.
- Reste : retours d'utilisateurs avec ces dongles.

## 11 — Paquet .deb ✅ (validé sur matériel : install, remplacement de l'install script, manette, remove, purge ; release GitHub non encore déclenchée)
- Paquet Debian (binaire, udev, systemd, postinst qui récupère le firmware ; licence acceptée par l'installation).
- Désinstallation propre (`apt remove` garde le firmware, `apt purge` le retire).
- Remplace une installation faite par `scripts/install.sh`.
- Construction : `scripts/build-deb.sh` ; publication GitHub sur tag `v*` (`.github/workflows/release.yml`).
- README mis à jour.

## 12 — Authentification et chiffrement radio (optionnel) 🔲
- Décision étape 00 : reporté. À avancer si une manette refuse de fonctionner sans.
- Handshake AUTHENTICATE (xone `auth/` : RSA, ECDH, SHA-256/HMAC) → clé → `set_client_key` (AES-CCMP, WCID KEY/IV/ATTR) ; commande client `0x10` ENABLE_ENCRYPTION ; bit `PROTECTED` en émission.
