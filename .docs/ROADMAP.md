# Roadmap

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

## 02 — Initialisation du dongle (MT76) ✅
- Couche `mt76` sur `UsbTransport` : registres (MULTI/CFG), efuse, messages MCU (info/padding/trailer), attente des réponses EP `0x85` (séquence 1..15). ✅
- Upload firmware ; firmware déjà présent → reset IVB + ré-upload (méthode xow), délai 20 ms après reset. ✅
- Init radio complète (PROTOCOL §3), LED, arrêt propre. ✅
- Déconnexion après load IVB → ré-énumération (même port) + réouverture (`mt76::bring_up`). ✅ code ; non observée sur matériel (pas de déconnexion avec le 02e6).
- `xdongled` sans option = service : init, LED clignote 3 s puis éteinte, attente Ctrl+C/SIGTERM, arrêt propre. ✅
- Lecture continue EP `0x84`/`0x85` après l'init (`xdongled::drain`) : sinon MCU bloqué (LED/arrêt ignorés). ✅
- Repli prêt : `scripts/mt76x2u-guard.sh install|remove|status` (alias modprobe ciblé 02e6/02fe, méthode xow). ✅
- Tests : séquences USB comparées à un faux chip (`mt76::testing::FakeChip`). ✅
- **Validation** : `sudo xdongled -v` → `dongle ready`, LED clignote 3 s puis s'éteint, `wlx…` disparue ; Ctrl+C → `dongle stopped`. ✅ (essai 3, 2026-12-10)

## 03 — Appairage et association Wi-Fi 🔲
- Threads de lecture EP `0x84`/`0x85`, buffers préalloués, plusieurs transferts en vol.
- Décodage RX (FCE info, RXWI, 802.11, L2PAD) (PROTOCOL §4).
- Appairage : **par commande en priorité** (CLI / `SIGUSR1`, préférence utilisateur), bouton du dongle en secondaire ; timeout 60 s ; réponse PAIR_REQ. Rotation de canal pendant l'appairage : à évaluer.
- Table de clients (16 WCID ; 8 manettes exposées max), association, retrait (disassoc, EVT client perdu), garde-fou 30 s sans GIP.
- Envoi `PACKET_TX` vers un client.
- Transformer les lecteurs `xdongled::drain` (jettent tout) en décodeurs ; réutiliser `message::RxInfo`.
- Validation : la manette s'appaire, sa LED reste fixe.

## 04 — Protocole GIP 🔲
- En-tête varint, chunks (buffer préalloué par client), ACK, plusieurs paquets par trame (PROTOCOL §5).
- Handshake : ANNOUNCE → IDENTIFY → POWER on → LED → rumble stop ; keep-alive/STATUS ; POWER off à l'arrêt.
- Rapports d'entrée Xbox One, bouton Guide (VIRTUAL_KEY).
- Pas d'authentification (étape 12).
- Tests unitaires sur trames simulées (dont trames tirées de xow/xone et captures de l'étape 03).

## 05 — Manette virtuelle uinput 🔲
- `evdev::VirtualDevice` par manette (identité VID/PID réelle, mapping SPECS « Exposition uinput »).
- Création/suppression à la connexion/déconnexion ; plusieurs manettes simultanées.
- Validation : `evtest`, test en jeu (Steam/SDL).

## 06 — Service système 🔲
- Règle udev : droits sur le dongle (`uaccess` ou groupe dédié) + `/dev/uinput` ; `SYSTEMD_WANTS` au branchement.
- Unité systemd à la demande, arrêtée au débranchement ; arrêt propre (signaux) ; hotplug (`nusb::watch_devices`) si besoin.
- Veille/reprise : à minima ré-init complète à la reprise (WoW xone : optionnel).
- `scripts/install.sh` / `scripts/uninstall.sh` (+ appel `fetch-firmware.sh`) ; alias modprobe (`mt76x2u-guard.sh`) : non requis (détachement au démarrage suffit), à proposer en option.

## 07 — Performance 🔲
- Audit zéro allocation dans la boucle d'entrée (allocateur instrumenté en test).
- Mesure latence ajoutée (< 1 ms) et CPU au repos (~0 %).
- Optimisations éventuelles ; résultats dans `STATE.md`.

## 08 — Vibrations 🔲
- `FF_RUMBLE` uinput → GIP RUMBLE (moteurs + gâchettes), coalescence ≥ 10 ms (PROTOCOL §5).
- Validation : `fftest`, en jeu.

## 09 — Manettes Series X|S et Elite 🔲
- Détection modèle (PID ANNOUNCE + interfaces IDENTIFY).
- Bouton Partage (`KEY_RECORD`), palettes Elite / Elite 2 selon firmware, paquet `0x4d`.
- Validation sur manette réelle si disponible.

## 10 — Autres modèles de dongle 🔲
- `02fe`, `02f9`, `091e` : firmware déjà dans la table (étape 01) ; vérifier init, tests par retours utilisateurs.

## 11 — Paquet .deb 🔲
- Paquet Debian (binaire, udev, systemd, postinst qui récupère le firmware après acceptation de la licence).
- Désinstallation propre (`apt remove/purge`).
- README mis à jour.

## 12 — Authentification et chiffrement radio (optionnel) 🔲
- Décision étape 00 : reporté. À avancer si une manette refuse de fonctionner sans.
- Handshake AUTHENTICATE (xone `auth/` : RSA, ECDH, SHA-256/HMAC) → clé → `set_client_key` (AES-CCMP, WCID KEY/IV/ATTR) ; commande client `0x10` ENABLE_ENCRYPTION ; bit `PROTECTED` en émission.
