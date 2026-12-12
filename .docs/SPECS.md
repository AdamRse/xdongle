# Spécifications

## Objectif
- Driver Linux userspace : dongle USB sans fil Xbox One + manettes Xbox One (puis Series X|S, Elite).
- Manette exposée comme manette standard (uinput). Pas d'UI, pas de personnalisation.

## Périmètre
- Inclus : boutons/sticks/gâchettes, plusieurs manettes (jusqu'à 8), vibrations, Series X|S / Elite.
- Exclu : casque audio, manettes filaires USB, interface graphique, remapping.
- Reporté (étape optionnelle) : authentification GIP + chiffrement radio (AES-CCMP). Manettes fonctionnelles sans (prouvé par xow).

## Matériel
- Dongle : puce Wi-Fi MediaTek MT7612U (ASIC `7632`), firmware Microsoft propriétaire, protocole GIP.
- **Modèle prioritaire : `045e:02e6`** (« Xbox Wireless Adapter for Windows », 2015, gros modèle).
  - Machine de l'utilisateur : bus 1 port 6, USB 2.0 High Speed, `bcdDevice 1.00`, produit `XBOX ACC`, série `112058`.
  - Adresse MAC efuse : `62:45:b4:f2:8d:fc` (préfixe `62:45` valide, pas la MAC contrefaite connue).
- Autres modèles (étape 10 : firmwares vérifiés hors ligne, init identique, non testés sur matériel ; rapport : `scripts/dongle-report.sh`) :

| PID | Modèle | Firmware (cab) |
|---|---|---|
| `02e6` | 2015, gros | `FW_ACC_00U.bin` |
| `02fe` | 2017, slim | `FW_ACC_00U.bin` (autre cab) |
| `02f9` | intégré (?) | `FW_ACC_CL.bin` |
| `091e` | Surface Book 2 intégré | `FW_ACC_BR.bin` |

## Conflit avec le noyau (constaté étape 00)
- Noyau ≥ 6.x : `mt76x2u` déclare `045e:02e6` et `045e:02fe` → le dongle devient une clé Wi-Fi (`wlx…`), firmware MediaTek générique (`mt7662.bin` + ROM patch) chargé dans la puce.
- Décision utilisateur : **pas de blacklist globale de `mt76x2u`**.
- Stratégie :
  1. Démarrage : `detach_and_claim_interface` (nusb) → retire `mt76x2u` pour ce seul dongle.
  2. Firmware déjà chargé (registre `FCE_DMA_ADDR` ≠ 0) → reset IVB + ré-upload du firmware Microsoft (méthode xow, codé étape 02, validation matérielle en attente).
  3. Repli si (2) échoue sur matériel : `scripts/mt76x2u-guard.sh install` (étape 02, optionnel, réversible) → alias modprobe ciblé (méthode xow) pour 02e6/02fe seulement, autres clés MT7612U non affectées. Intégration à `install.sh` (étape 06) selon résultat de la validation.

## Architecture
- 100 % espace utilisateur : usbfs via `nusb` (dongle) + uinput (manettes virtuelles). Aucun module kernel.
- Un seul processus, démarré à la demande (udev → systemd) au branchement du dongle.
- Workspace Cargo :
  - `crates/xdongle-core` (lib) : USB, MT76, Wi-Fi, GIP, abstraction manette. Réutilisable. Pas de `main`, pas de logique systemd, pas d'uinput.
  - `crates/xdongled` (bin) : service, CLI, logs, intégration uinput/systemd, signaux.
  - CLI : sans option = service ; `--pair` (datagramme `pair` sur `/run/xdongle/control`, sans root ; repli : SIGUSR1 au service trouvé dans `/proc`, `comm` = `xdongled`, hors `--pair`/`--probe`) ; `--probe` ; `--firmware` ; `--capture <fichier>` ; `-v`/`-vv`.
  - Codes de sortie : 0 arrêt ou dongle débranché ; 69 pas de dongle / pas de firmware (systemd ne relance pas) ; 1 autres erreurs (relance).
- Accès matériel derrière des traits → tests avec mocks / trames simulées.
- Couches :
  - `usb` : trait `UsbTransport` (control in/out vendeur, bulk out, bulk in avec buffers réutilisés). Impl réelle nusb ; impl mock pour tests.
  - `mt76` : registres, efuse, MCU (commandes + séquences), upload firmware, init radio, canaux, LED, beacon.
  - `wlan` : décodage RX (FCE info, RXWI, en-tête 802.11), table de clients (16 WCID, 8 manettes max exposées), appairage, association.
  - `gip` : en-tête varint, chunks, ack, handshake, décodage des rapports (zéro allocation).
  - `input` (dans `xdongled`) : uinput via `evdev`, FF_RUMBLE.
- Threads (pas d'async runtime) :
  - 1 thread lecture EP 5 IN (événements MCU / réponses commandes) et 1 thread lecture EP 4 IN (paquets WLAN) : `xdongled::readers`, décodage `wlan::RxHandler` (sans allocation). Réponses MCU → `mt76::ResponseSignal` ; événements → file bornée (`sync_channel` 64) ; données manettes → (étape 04) GIP.
  - 1 thread signaux (`signal-hook`) : `SIGINT`/`SIGTERM` = arrêt, `SIGUSR1` = appairage → même file.
  - Thread principal = boucle d'événements : possède `wlan::Dongle` (donc `Mt76`), exécute événements et minuteries (appairage 60 s, rotation canal 2 s, garde-fou 30 s) un par un (équivalent `event_wq` ordonné de xone).
  - (étape 05+) 1 thread par manette pour le retour de force uinput.
  - Écritures USB EP 4 OUT sérialisées (mutex dans `NusbTransport`).
  - Règle : ne jamais garder le verrou de la table de clients pendant une commande MCU (attente d'une réponse livrée par un lecteur).

## Firmware
- Propriétaire Microsoft. **Jamais dans le dépôt** (`.gitignore` : `/firmware/`). Non redistribuable (conditions d'utilisation Microsoft) → téléchargé sur la machine de l'utilisateur par script.
- Source : catalogue Windows Update (URLs + SHA-256 dans `PROTOCOL.md` §2). Vérifié étape 00 pour `02e6` : URL active, SHA-256 OK.
- Extraction : `cabextract` (paquet apt), repli `7z` ou `bsdtar`.
- Script : `scripts/fetch-firmware.sh` (dongle branché par défaut, `--pid`, `--accept-license`, `--dest`). sudo uniquement pour la copie finale.
- Emplacement installé : `/usr/local/lib/firmware/xdongle/xdongle_<pid>.bin` (scripts) ; `.deb` : `/usr/lib/firmware/xdongle/`.
- Recherche par `xdongled` (ordre) : option `--firmware <fichier>` → `/usr/local/lib/firmware/xdongle/` → `/usr/lib/firmware/xdongle/` → `/lib/firmware/xone_dongle_<pid>.bin` (réutilise xone) → `/lib/firmware/xow_dongle.bin` (xow, `02e6`/`02fe` seulement).
- Contrôle au chargement : taille = 32 + ILM + DLM (en-tête), sinon erreur explicite.

## Choix techniques
- Licence : **GPL-2.0-or-later**. xow et xone : GPL-2.0-or-later (SPDX vérifié) → reprise de logique OK avec citation. Constantes MT76 d'origine OpenWrt mt76 : licence ISC (compatible) → citer.
- Rust : version figée dans `rust-toolchain.toml` (rustup).
- Crates retenues (versions au 2026-12-10) :

| Rôle | Crate | Version | Côté | Raison |
|---|---|---|---|---|
| USB | `nusb` | 0.2 | core (impl) | 100 % Rust, pas de libusb ; `detach_and_claim_interface` ; buffers réutilisés (`Endpoint::allocate/submit/wait_next_complete`) ; hotplug `watch_devices` |
| uinput | `evdev` | 0.13 | xdongled | `VirtualDevice` + FF (`with_ff`, `process_ff_upload`) |
| Erreurs lib | `thiserror` | 2 | core | types d'erreur dédiés |
| Erreurs bin | `anyhow` | 1 | xdongled | contexte d'erreur |
| Logs | `log` + `env_logger` | 0.4 / 0.11 | core / xdongled | stderr → journald ; niveau via `RUST_LOG` / `-v` |
| CLI | `lexopt` | 0.3 | xdongled | minimal, sans dépendances |
| Signaux | `signal-hook` | 0.4 | xdongled | itérateur bloquant, pas de polling |
| `kill` sûr | `rustix` (feature `process`) | 1 | xdongled | `xdongled --pair` → SIGUSR1 sans `unsafe` ; déjà présent via nusb |

- Pièges crates : `evdev::process_ff_upload` panique si le code n'est pas `UI_FF_UPLOAD` → tester le code avant. `nusb` : API `MaybeFuture` → `.wait()` en mode bloquant.
- Dépendances système : `build-essential` (linker), `pkg-config`. `libusb` non utilisé (retiré étape 01). Exécution : `cabextract` (ou `7z`), `curl`.
- Distribution : scripts `install.sh`/`uninstall.sh` (étape 06), puis paquet `.deb` (étape 11).
- Cible : Debian/Ubuntu/Mint en priorité (testé : Ubuntu 26.04, noyau 7.0).

## Service système (étape 06)
- `dist/70-xdongle.rules` : `SYSTEMD_WANTS=xdongled.service` sur `045e:02e6|02fe|02f9|091e` (`usb_device`). Aucun changement de droits.
- `dist/xdongled.service` : root **sans capacité** (`CapabilityBoundingSet=` vide : root reste propriétaire des nœuds usbfs et de `/dev/uinput`), `PrivateNetwork`, `ProtectSystem=strict`, `DevicePolicy=closed` + `char-usb_device` + `/dev/uinput`, `RuntimeDirectory=xdongle`. `Restart=on-failure` (2 s, 5/60 s), `RestartPreventExitStatus=69`. Pas de `[Install]`, pas de `BindsTo` (le dongle se ré-énumère au démarrage du firmware).
- Fin : le service sort seul au débranchement (code 0).
- Veille : décalage `CLOCK_BOOTTIME − CLOCK_MONOTONIC` vérifié toutes les 2 s (`resume::SuspendWatch`, seuil 1 s) → ré-init complète. Dongle perdu (USB) → attente 10 s d'un dongle → ré-init ; sinon fin. Pas de D-Bus/logind.
- Installation : `scripts/install.sh` (compile, firmware, `/usr/local/bin`, `/etc/udev/rules.d`, `/etc/systemd/system`, garde `mt76x2u`, `udevadm trigger`) ; `scripts/uninstall.sh` (`--purge` = firmware). `--root <dir>` : installation dans un dossier (tests).
- Paquet `.deb` (étape 11) : `scripts/build-deb.sh` (dpkg-deb) ; `/usr/bin/xdongled`, `/usr/sbin/xdongle-fetch-firmware`, `/usr/lib/udev/rules.d/70-xdongle.rules`, `/usr/lib/systemd/system/xdongled.service`, `/usr/lib/modprobe.d/xdongle-mt76x2u.conf`, `/usr/lib/xdongle/mt76x2u-guard.sh`. Firmware (4 modèles) téléchargé au postinst, supprimé au purge. Exclusif avec l'installation par script (preinst la retire). Release GitHub sur tag `v*`.

## Exposition uinput (étape 05)
- Identité : VID/PID de la manette (paquet Announce), version = firmware majeur.mineur (`0x0301`), bus `BUS_USB` (comme xpad ; xone : `BUS_VIRTUAL`, repli possible si un jeu la refuse) → reconnue nativement par SDL/Steam comme manette Xbox One.
- Nom : `Microsoft ` + modèle selon PID (`Announce::model`, ex. `Microsoft Xbox One S Controller` ; inconnu : `Microsoft Xbox Controller`).
- Sticks bruts (fuzz 16, flat 128), pas de zone morte côté Xdongle : laissée aux jeux (choix utilisateur étape 05). Gâchettes 0..1023, croix −1..1.
- Création après IDENTIFY (étape 09, comme xone : boutons connus), repli à la 1ʳᵉ entrée/Guide si pas d'IDENTIFY (sans Partage) ; suppression à l'extinction (STATUS), au départ du client Wi-Fi et à l'arrêt du service.
- Mapping (identique xpad/xone) : `BTN_A/B/X/Y`, `BTN_TL/TR`, `BTN_THUMBL/R`, `BTN_START` (Menu), `BTN_SELECT` (View), `BTN_MODE` (Guide), `ABS_X/Y/RX/RY` (−32768..32767, Y inversés par `!y` : haut = négatif), `ABS_Z/RZ` (0..1023), `ABS_HAT0X/Y` (croix). Series : `KEY_RECORD` (Partage, si interface GUID Partage). Elite (`02e3`) / Elite 2 (`0b00`, Microsoft seulement) : `BTN_GRIPL/L2/R/R2` (`0x224..0x227`, noyau ≥ 6.17, choix utilisateur ; absents d'evdev 0.13 → `KeyCode::new`). Elite 2 Core non géré (comme xone). Touches déclarées seulement si le modèle les a (`gip::Profile`).

## Vibrations (étape 08)
- uinput `FF_RUMBLE` + `FF_GAIN`, 16 effets ; `--no-rumble` → aucune capacité FF (choix utilisateur : option CLI, réglage service par drop-in systemd).
- Thread `xdongle-ff` : `poll` bloquant sur des dup des fd des manettes + eventfd (`ff::Waker`, réveillé à chaque création/suppression de manette et à l'arrêt) ; aucun réveil périodique. Verrou `Controllers` pris seulement pour lire (fd non bloquants).
- Requêtes brutes (`FfEvent` : Upload/Erase/Play/Gain) → `Msg::Gip { HostEvent::Ff }` → `Host` : `Mixer` par client, paquet si niveaux changés, ≥ 10 ms entre paquets (dernier état), échéances dans `next_deadline`. Effets conservés si la même association ré-annonce.
- Moteurs de gâchettes non pilotés (choix utilisateur, comme xone).
- Tests réels uinput (`cargo test -- --ignored`, besoin d'accès à `/dev/uinput`) : `gamepad::tests::real_uinput_rumble_round_trip`, `ff::tests::requests_of_a_real_gamepad_reach_the_event_loop`.

## Performance
- Aucune allocation dans la boucle de lecture des entrées (buffers préalloués, tailles fixes).
- Latence ajoutée < 1 ms.
- CPU au repos (manette connectée, inactive) ~0 % : I/O bloquantes, pas de polling actif. Timeout bulk IN long (≥ 1 s) uniquement pour vérifier l'arrêt.
- Viser les vieilles machines.
- Vérification (07) : test `readers::tests::the_input_path_does_not_allocate` (allocateur de comptage `alloc_count`, tests seulement) ; `readers::dispatch` = chemin chaud.
- Mesure continue `stats::Latency` (atomiques relaxés, sans allocation) : fin `bulk_in` → fin `Gamepad::input`, trames données manette seulement. Non mesuré : délai complétion USB → réveil du thread lecteur.
- Journal : `latency: N frames, mean X µs, max Y µs; <50 µs a%, …` à la sortie (info), toutes les 5 min (debug).
- Réveils au repos attendus : 2 lecteurs × 1/s (timeout) + boucle ≤ 1/2 s + signaux/socket bloquants.

## Conventions
- `cargo fmt`, `cargo clippy -D warnings`, `cargo test` verts avant chaque commit.
- `unwrap`/`expect` interdits hors tests (lints workspace dans `Cargo.toml`, `clippy.toml`).
- Erreurs explicites : `Result` + types d'erreur dédiés dans la lib.
- Code inspiré de xow/xone : commentaire citant fichier source + licence.
- Tests unitaires : dans `<module>/tests.rs` (`#[cfg(test)] mod tests;`) dès qu'ils dépassent ~40 lignes.
- Code, commentaires, commits : anglais. `.docs/` : français télégraphique. `README.md` : français.
- Branches : `dev/etape-XX`, fusionnée dans `main` puis push (précautions : `WORKFLOW.md` §10).
