# État — passation

Dernière mise à jour : étape 02 (init MT76) **terminée et validée sur matériel** (2026-12-10). Prochaine : **étape 03** (appairage, association Wi-Fi).

## Fait
- Étape 00 : recherche (`PROTOCOL.md`, `SPECS.md`, dongle `045e:02e6`).
- Étape 01 : outillage, `fetch-firmware.sh`, `model`, `firmware`, `usb` (trait + mock + nusb), `xdongled --probe`. Détails : historique git.
- Étape 02 :
  - `xdongle-core::mt76` :
    - `regs` : registres, champs, commandes MCU/ms, table `INIT_REGISTERS` (65 écritures xone).
    - `message` : `MessageBuf` (buffer réutilisé, info + padding + trailer), `command_info`, `wlan_info`, `RxInfo` (décodage info RX ; à réutiliser étape 03), constantes `port`/`event`.
    - `Mt76<T: UsbTransport>` : `read_reg`/`write_reg` (`addr | regs::CFG` → requêtes CFG), `poll` (50 × 10 ms), `read_efuse` (≤ 16 o).
    - `mcu` : commandes (fun_set, power, load_cr, burst_write, ms_command, LED, switch_channel, calibrate, WoW). Attente réponse synchrone sur EP `0x85` si `wait_resp` (init) ; réponse manquante → `wait_resp=false` + `missed_response()=true`.
    - `boot` : `load_firmware` → `FirmwareStart::{Running, Disconnected}` ; firmware présent → reset IVB `0x01` + ré-upload (xow). Toute erreur USB après load IVB = `Disconnected`. `wait_firmware_started`. `bring_up(open, fw)` : ouvre → firmware → rouvre si `Disconnected` (`open(true)`) → `init_radio`.
    - `radio` : `init_radio` (ordre xone), `set_pairing(bool)` (beacon + RX filter + timer, prêt pour étape 03), `beacon()`, `Txwi`, `channel_power`, `shutdown` (LED off + radio off), `MacFmt`, `address()`, `channel()`.
    - `testing` (cfg test) : `FakeChip` = faux chip réactif sur `MockTransport` (registres, efuse, DMA, IVB, réponses MCU, déconnexion simulée).
  - `MockTransport` : handlers `set_control_in_handler` (peut renvoyer une erreur), `set_control_out_handler`, `set_bulk_out_handler` (réponse EP event).
  - `xdongled` sans option = service (`service.rs`) : dongle → firmware → `bring_up` (ré-énumération : même bus/ports, nouvelle adresse, 5 s max, +200 ms) → LED clignote 3 s puis off → attente SIGINT/SIGTERM (`signal-hook` 0.4) → `shutdown`. Erreurs avec indice (`explain`).
  - `scripts/mt76x2u-guard.sh install|remove|status` (+ `--dir`, `--sysfs`, `--no-unload`) : alias modprobe `xdongle_blacklist` pour 02e6/02fe ; si `mt76x2u` ne sert que le dongle → `modprobe -r`, sinon unbind de l'interface du dongle. Testé sur faux sysfs + `status` réel.
  - Essai sans root sur la machine : dongle trouvé, firmware système trouvé (installé par l'utilisateur), arrêt propre sur « permission denied ». **Rien n'a été envoyé au dongle par l'agent.**
- Tests : 63 (core 54, xdongled 9).

## Décisions (étape 02, formulaire 2026-12-10)
- Repli `mt76x2u` : script optionnel prêt dès maintenant, utilisé seulement si la validation échoue.
- `sudo xdongled` reste actif jusqu'à Ctrl+C (comportement final du service).
- LED après init : clignote 3 s puis s'éteint (signal « prêt »). Sens futur : clignote = appairage, fixe = manette.
- Agent : firmware présent → **toujours** reset + ré-upload (xow), jamais le restart seul de xone (firmware MediaTek possible).
- Chunks firmware au format xone (`TYPE=cmd`, `CMD=0`, `LEN` paddé).
- Quartz : résultat borné à `0..0x7f` (xone laisse déborder un offset négatif dans d'autres bits).
- Puissance canal : `saturating_add/sub`, pas de plafond `0x2f` (comme xone).

## Validation matérielle 02 (2026-12-10, 3 essais)
- Essai 1 ❌ : timeout 1re écriture MULTI après reset IVB → `FIRMWARE_RESET_DELAY` 20 ms (mt76x2u mainline attend 5-10 ms).
- Essai 2 : init OK, mais LED bloquée en clignotement (arrêt ignoré) : plus personne ne lisait EP `0x84`/`0x85` → files du chip pleines → MCU bloqué. Correctif : `xdongled::drain` (1 thread lecteur par EP IN).
- Essai 3 ✅ : `firmware running`, chip `7612`, MAC `62:45:b4:f2:8d:fc`, canal 36 (puissance 42), `dongle ready`, LED clignote ~3 s puis s'éteint, `wlx…` disparue, Ctrl+C → `dongle stopped`. Drain sur ~5 s : 1 message EP event, 202 messages EP WLAN (trafic radio ambiant probable, à décoder étape 03).
- Constats : firmware MediaTek (chargé par `mt76x2u`) → reset IVB + ré-upload fonctionne **sans déconnexion USB** sur le 02e6 ; aucune réponse MCU manquée ; `mt76x2u-guard.sh` non nécessaire (détachement au démarrage suffit).

## Pièges
- Chemin ré-énumération (`bring_up` + `open(true)`) **jamais exercé sur matériel** (pas de déconnexion sur 02e6) : testé seulement sur `FakeChip`. Pertinent pour autres modèles (étape 10).
- Si un jour `mt76x2u` se re-lie et recharge son firmware → warning `did not answer every command` → repli `mt76x2u-guard.sh install`.
- Lecture continue des EP IN **obligatoire** dès la fin de l'init (sinon MCU bloqué) : ne jamais arrêter les lecteurs avant `shutdown`.
- Après arrêt de `xdongled`, `mt76x2u` peut reprendre le dongle (`wlx…` revient) : attendu.
- Signaux : SIGINT pendant l'init n'interrompt pas l'init (quelques secondes) ; arrêt propre juste après.
- `Mt76` : `sleep` injectable (`set_sleep`, doc(hidden)) ; tests sans délai réel.
- EP `0x85` : pendant l'init, messages non-réponse (bouton…) **jetés**. Étape 03 : thread lecteur dédié ; ne pas lire EP `0x85` depuis deux threads (contrat `UsbTransport`).
- Hérités étape 01 : `bulk_in` copie le buffer nusb ; control transfers nusb allouent (init seulement) ; `transfer_blocking` OUT protégé par mutex ; SRAM clés effacée à l'init (fait) ; rumble ≥ 10 ms ; `evdev::process_ff_upload` panique si mauvais code.
- Droits : `/dev/bus/usb/...` root → `sudo` jusqu'à l'étape 06. `/dev/uinput` OK.
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. `7z` présent (pas `cabextract`/`bsdtar`). Pas de `shellcheck`.
- Clippy 1.100 : `chunks_exact(N)` constant → `as_chunks::<N>()` ; `panic!` interdit même en test (lint `panic` warn + `-D warnings`).
- Cargo 1.100 : n'ajouter une dépendance qu'au lot qui l'utilise.

## En suspens pour l'étape 03
- Lecteurs EP `0x85`/`0x84` existent déjà (`xdongled::drain`, jettent tout) : les transformer en décodeurs (bouton `0x04`, client perdu `0x0e`, trames `0x0c` sur port CPU_RX, WLAN) ; `RxInfo` déjà là. Logger en `trace` le contenu pour comprendre les 202 messages WLAN reçus sans manette.
- `Mt76` est `&mut self` pour les commandes : prévoir partage (mutex autour de `Mt76`, ou séparer émission/réception).
- Appairage : `set_pairing(true)` + LED `Blink` existent ; déclencheurs CLI/`SIGUSR1` (préférence utilisateur), bouton secondaire.
- MAC utilisateur : `62:45:b4:f2:8d:fc` (efuse, pas forcée). Canal choisi : 36.
- Guard `mt76x2u` : pas d'intégration obligatoire à `install.sh` (étape 06), option seulement.

## Notes pour l'étape 03 (retour utilisateur)
- Bouton du dongle : l'utilisateur l'appuie ~2 s « pour l'allumer » → en réalité appairage (EVT `0x04`). Vérifier : appui court suffit-il ? EVT à l'appui ou après 2 s ?
- Préférence utilisateur : **appairage sans bouton** (CLI / `SIGUSR1`) = voie principale. Bouton = secondaire. Si impossible → repli bouton, le signaler.
