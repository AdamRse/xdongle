# Roadmap

Statuts : `⬜ à faire` · `🔄 en cours` · `✅ fait` · `⏸️ bloqué`
Ordre strict. Étapes 01+ à affiner à la fin de l'étape 00.

## 00 — Recherche ⬜
Pas de code applicatif.
- Identifier le dongle de l'utilisateur (`lsusb | grep 045e`) → compléter `SPECS.md`.
- Étudier xow (userspace, archivé) : architecture, init MT76, gestion firmware, GIP.
- Étudier xone (module kernel) : GIP, différences Series X|S / Elite, vibrations.
- Licences exactes (xow, xone, firmware Microsoft) → conséquences pour Xdongle.
- Procédure firmware : URL officielle (Windows Update / catalogue), format (cab), extraction, fichier par modèle de dongle, checksum.
- Rédiger `PROTOCOL.md` : USB (endpoints, transferts), init MT76 (registres, MCU, firmware), Wi-Fi (canaux, beacon, appairage, association), GIP (en-tête, commandes, séquences, rapports d'entrée, rumble).
- Choisir les crates (libusb : `rusb`… ; uinput : `evdev`/`input-linux`/ioctl direct ; logs ; erreurs) → `SPECS.md`.
- Affiner les étapes 01+ de cette roadmap.

## 01 — Outillage, firmware, détection du dongle ⬜
- CI GitHub Actions opérationnelle (fmt, clippy, test).
- `scripts/fetch-firmware.sh` : téléchargement, vérification checksum, extraction, installation (`/usr/local/lib/firmware/xdongle/` ou à définir).
- Couche USB dans `xdongle-core` derrière un trait (mockable) : ouverture du dongle par VID/PID, endpoints.
- `xdongled --probe` : détecte le dongle, affiche modèle et présence du firmware.

## 02 — Initialisation du dongle (MT76) ⬜
- Upload du firmware vers le MCU.
- Init MAC/radio, adresse MAC, sélection du canal.
- Gestion de la LED du dongle.
- Tests sur séquences USB simulées.
- Validation : LED allumée, logs d'init sans erreur.

## 03 — Appairage et association Wi-Fi ⬜
- Mode appairage (bouton du dongle + option CLI).
- Beacon, réponse aux demandes d'association.
- Table de clients (8 slots, prévue multi-manettes dès ici).
- Détection déconnexion / timeout.
- Validation : la manette s'appaire, sa LED reste fixe.

## 04 — Protocole GIP ⬜
- Parsing / sérialisation des trames GIP (zéro allocation, buffers fixes).
- Handshake : annonce, identification, mise sous tension, keep-alive, extinction.
- Rapports d'entrée Xbox One (boutons, sticks, gâchettes, bouton Guide).
- Tests unitaires sur trames capturées.

## 05 — Manette virtuelle uinput ⬜
- Création d'un périphérique uinput par manette (mapping type « Xbox One » standard, reconnu par SDL/Steam).
- Création/suppression à la connexion/déconnexion.
- Plusieurs manettes simultanées.
- Validation : `evtest`, test en jeu.

## 06 — Service système ⬜
- Règles udev (droits sans root, déclenchement au branchement).
- Unité systemd démarrée à la demande, arrêtée au débranchement.
- Débranchement/rebranchement, mise en veille/reprise, arrêt propre (signaux).
- `scripts/install.sh` / `scripts/uninstall.sh`.

## 07 — Performance ⬜
- Audit zéro allocation dans la boucle d'entrée (test avec allocateur instrumenté).
- Mesure latence ajoutée (< 1 ms) et CPU au repos (~0 %).
- Optimisations éventuelles ; résultats consignés dans `STATE.md`.

## 08 — Vibrations ⬜
- Force feedback uinput (`FF_RUMBLE`) → commandes GIP rumble (moteurs + gâchettes si possible).
- Validation : test vibration (`fftest`), en jeu.

## 09 — Manettes Series X|S et Elite ⬜
- Détection du modèle de manette.
- Bouton Partage (Series), palettes (Elite).
- Validation sur manette réelle si disponible.

## 10 — Autres modèles de dongle ⬜
- Support des dongles non prioritaires identifiés à l'étape 00 (firmware et init spécifiques).

## 11 — Paquet .deb ⬜
- Paquet Debian (binaire, udev, systemd, postinst qui récupère le firmware).
- Désinstallation propre (`apt remove/purge`).
- README mis à jour.
