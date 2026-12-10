# État — passation

Dernière mise à jour : fin de l'étape 01 (outillage, firmware, détection). Prochaine : **étape 02**.

## Fait
- Étape 00 : recherche (`PROTOCOL.md`, `SPECS.md`, dongle `045e:02e6`).
- Étape 01 :
  - libusb retiré (CI, `setup-dev.sh`, README) ; `cabextract` ajouté à `setup-dev.sh`.
  - `scripts/fetch-firmware.sh` : détecte le dongle branché (sysfs) ou `--pid` (répétable) ; licence (prompt ou `--accept-license`) ; extraction cabextract → 7z → bsdtar ; SHA-256 ; `--dest` (défaut `/usr/local/lib/firmware/xdongle`) ; sudo seulement pour la copie finale si dossier non inscriptible. **Testé en réel** (02e6, 7z, `--dest` temporaire) : 70 008 o, SHA OK.
  - `xdongle-core` :
    - `model` : `VENDOR_ID`, `MODELS` (4 PID, `tested`), `find_model`, `firmware_file_name()` = `xdongle_<pid>.bin`.
    - `firmware` : `Firmware::parse` (en-tête 32 o, taille = 32+ILM+DLM), `ilm()`/`dlm()`, `search_paths` (ordre SPECS), `find_existing`, `load`.
    - `usb` : trait `UsbTransport` (`control_in/out` vendeur-device, `bulk_out` EP 0x04, `bulk_in(BulkIn::{Wlan,Event}, buf, timeout)`), impl `Arc<T>`, `UsbError`.
    - `usb::mock::MockTransport` : enregistre les `Op` (ControlIn/ControlOut/BulkOut), réponses scriptées (control IN, bulk IN par EP, erreurs bulk OUT).
    - `usb::NusbTransport::open(&DongleInfo)` : `detach_and_claim_interface(0)`, EP 0x04/0x84/0x85 ; 4 transferts IN en vol par EP, buffers réutilisés ; buffer OUT réutilisé (agrandi si besoin). **Non testé sur matériel** (open = étape 02).
    - `usb::list_dongles()` : énumération nusb sans ouverture (sans root), driver noyau via sysfs (`interface_driver`).
  - `xdongled` : CLI `lexopt` (`--probe`, `--firmware`, `-v`, `-h`, `-V`), logs `env_logger` (stderr, `RUST_LOG`). Sans option : erreur « pas encore implémenté ».
  - `--probe` validé sur le dongle réel (sans root) : dongle 02e6 port 1-6, `mt76x2u` lié (et toujours lié après), firmware OK avec `--firmware`, USB = permission refusée (attendu), uinput OK.
- Tests : 26 (core 20, xdongled 6).

## Décisions (étape 01)
- Firmware : par défaut **seulement le dongle branché** ; `--pid` pour forcer.
- Licence acceptée par l'utilisateur (2026-12-10) pour le test de l'agent ; le script la redemande à chaque installation.
- `bulk_in` copie le buffer nusb vers le buffer appelant (copie ≤ 33 Kio, pas d'allocation). Taille min. buffer appelant : `BulkIn::transfer_len()` (Wlan `0x8400`, Event `0x800` = `0x654` arrondi à 512).
- Control transfers nusb allouent un `Vec` (API) → acceptable : init et changements d'état uniquement, jamais par entrée.
- Timeout `bulk_in` → `UsbError::Timeout` (non fatal) ; `TransferError::Cancelled` mappé en `Timeout`.
- Accès USB testé dans `--probe` en ouvrant le nœud `/dev/bus/usb/...` (pas de claim → driver noyau intact).

## Pièges
- **`mt76x2u` capture le dongle** (noyau 7.0) : interface `wlx…`, firmware MediaTek générique chargé. Reset xone insuffisant → tester méthode xow (reset IVB `0x01` + ré-upload) à l'étape 02.
- Après load IVB le chip se **déconnecte brièvement de l'USB** : attendre 500 ms ; avec nusb le handle peut devenir invalide (`UsbError::Disconnected`) → prévoir ré-énumération (`list_dongles`) + réouverture.
- `NusbTransport::bulk_in` sur `Disconnected` : ne re-soumet pas, `started=false`. Les transferts encore en vol ne sont pas récupérés → recréer le transport après déconnexion.
- `Endpoint::transfer_blocking` (bulk OUT) panique si un transfert est déjà en attente : garanti par le mutex OUT (ne pas soumettre ailleurs).
- `nusb::Buffer::extend_from_slice` panique si capacité insuffisante : vérifié avant (réallocation).
- SRAM clés WCID non initialisée → effacer à l'init. RF patch (`0x0130` bit 19) obligatoire. MCU sans contrôle de flux : attendre chaque réponse pendant l'init.
- Rumble ≥ 10 ms entre paquets. `evdev::process_ff_upload` panique si mauvais code.
- Droits : `/dev/bus/usb/001/xxx` = `root:root 664` → sudo requis jusqu'à l'étape 06. `/dev/uinput` OK (ACL).
- Agent : `export PATH=$HOME/.cargo/bin:$PATH`. `cabextract`/`bsdtar` absents sur la machine de dev, `7z` présent (repli utilisé). Pas de `shellcheck`.
- Cargo 1.100 : avertissement `unused_dependencies` → n'ajouter une dépendance qu'au lot qui l'utilise.

## En suspens pour l'étape 02
- Firmware système pas encore installé par l'utilisateur (checklist étape 01) ; sinon utiliser `--firmware`.
- Couche `mt76` au-dessus de `UsbTransport` : registres (`MULTI_READ/WRITE`, `READ/WRITE_CFG` : `wValue = addr>>16`, `wIndex = addr & 0xffff`), MCU, upload firmware (`Firmware::ilm()/dlm()`).
- Commande de lancement service : `sudo xdongled` (pour l'instant renvoie une erreur).
- Tests : séquences attendues comparées à `MockTransport::ops()`.

## Notes pour l'étape 03 (retour utilisateur)
- Bouton du dongle : l'utilisateur l'appuie ~2 s « pour l'allumer » → en réalité appairage (EVT `0x04`). Vérifier : appui court suffit-il ? EVT à l'appui ou après 2 s ?
- Préférence utilisateur : **appairage sans bouton** (CLI / `SIGUSR1`) = voie principale. Bouton = secondaire. Si impossible → repli bouton, le signaler.
