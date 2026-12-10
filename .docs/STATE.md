# État — passation

Dernière mise à jour : fin de l'étape 02 (init MT76), **validation matérielle en attente**. Prochaine : **étape 03** (après retour de la checklist 02).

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

## Validation matérielle 02 — essai 1 (2026-12-10)
- `sudo xdongled -v` : claim OK (`mt76x2u` détaché), firmware présent détecté, reset IVB OK (poll bit 31 immédiat), écriture CFG `USB_U3DMA_CFG` OK, **1re écriture MULTI (`FCE_PSE_CTRL`) : timeout 1 s** → échec.
- Cause probable : pas de délai après reset IVB. mt76x2u mainline attend 5-10 ms (`usb_mcu.c`). Correctif : `FIRMWARE_RESET_DELAY` 20 ms. Essai 2 en attente.
- Si l'essai 2 échoue pareil : pistes = séquence `mt76x2u_power_on` (CFG `0x148` MTCMOS, `0x80` WLAN_EN, mainline `usb_init.c`), USB reset (`nusb::Device::reset`, comme xow), sinon repli guard.
- `-v` filtre désormais sur Xdongle (nusb seulement avec `-vv`).

## Validation matérielle 02 — essai 2 (2026-12-10)
- ✅ Reset + ré-upload sur firmware MediaTek OK **sans déconnexion USB** (pas de ré-énumération observée), `firmware running`, chip id `7612`, MAC efuse `62:45:b4:f2:8d:fc`, canal 36 choisi (puissance 42), `dongle ready`. Aucune réponse MCU manquée.
- ✅ Interface Wi-Fi du dongle disparue. (`altname wlxf828…` = carte interne `wlp2s0`, ath10k PCI, pas le dongle.)
- ❌ LED : reste en clignotement après `Off`, après Ctrl+C (`dongle stopped`) et après fin du processus.
- Cause probable : plus personne ne lit EP `0x85`/`0x84` après l'init → files du chip pleines (trames `0x0c` reçues) → MCU bloqué, commandes LED off / radio off jamais exécutées. xone garde des URB IN en permanence.
- Correctif : `xdongled::drain::Drain` = 1 thread lecteur par EP IN (jette les messages, buffer unique) démarré après `bring_up`, arrêté après `shutdown` + 200 ms. Essai 3 en attente.
- Après l'essai 2 : aucun driver lié au dongle, pas de ré-énumération → dongle figé en clignotement jusqu'à débranchement.

## Pièges
- **Non vérifié sur matériel** : déconnexion USB après load IVB (ré-énumération réelle ou simple reset ?), rebind `mt76x2u` pendant ce temps, reset IVB `0x01` sur firmware MediaTek. Les logs `-v` de la validation trancheront.
- Si `mt76x2u` se re-lie après ré-énumération : `open(reconnect)` le détache et log un warning. Mais il a pu recharger son firmware → l'init n'obtient plus de réponses MCU → warning `did not answer every command` → repli `mt76x2u-guard.sh install`.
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
- **D'abord** : retour de la checklist matérielle 02 (logs `sudo xdongled -v`). Si échec → analyser avant de coder l'étape 03 ; guard éventuellement intégré à `install.sh` (étape 06).
- Lecteurs EP `0x85`/`0x84` existent déjà (`xdongled::drain`, jettent tout) : les transformer en décodeurs (bouton `0x04`, client perdu `0x0e`, trames `0x0c` sur port CPU_RX, WLAN) ; `RxInfo` déjà là. Règle : lire en continu dès la fin de l'init.
- `Mt76` est `&mut self` pour les commandes : prévoir partage (mutex autour de `Mt76`, ou séparer émission/réception).
- Appairage : `set_pairing(true)` + LED `Blink` existent ; déclencheurs CLI/`SIGUSR1` (préférence utilisateur), bouton secondaire.
- MAC utilisateur : `62:45:b4:f2:8d:fc` (pas forcée). Canal choisi : voir logs de validation.

## Notes pour l'étape 03 (retour utilisateur)
- Bouton du dongle : l'utilisateur l'appuie ~2 s « pour l'allumer » → en réalité appairage (EVT `0x04`). Vérifier : appui court suffit-il ? EVT à l'appui ou après 2 s ?
- Préférence utilisateur : **appairage sans bouton** (CLI / `SIGUSR1`) = voie principale. Bouton = secondaire. Si impossible → repli bouton, le signaler.
