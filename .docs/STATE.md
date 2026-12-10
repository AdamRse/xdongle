# État — passation

Dernière mise à jour : 2026-12-10, fin du code de l'étape 03 (appairage, association). **Validation matérielle en attente** : essai 3 de l'étape 02 + appairage étape 03, en une seule session (checklist dans `README.md` § « Reprendre là où on en est »). Prochaine : **étape 04** après retour (logs + fichier de capture).

## Fait
- Étapes 00-01 : recherche, outillage, firmware, détection. Détails : historique git.
- Étape 02 (init MT76) : `mt76::{regs, message, mcu, boot, radio, testing}`, `bring_up`, service. Essai 2 : init OK sur matériel, LED restait clignotante → correctif « lire les EP IN en continu » (essai 3 non fait).
- Étape 03 :
  - `xdongle-core::wlan::rx` : `parse_message` → `Message::{CommandResponse, Button, ClientLost, Frame, Event, Ignored}` ; `Frame::{Data, AssociationRequest, Disassociation, ClientCommand, Other}` ; RXWI, L2PAD, `MPDU_LEN`, en-têtes 802.11. Emprunte le buffer (zéro allocation).
  - `mt76::client` : `send_wlan`, `pair_client`, `associate_client`, `remove_client`, `send_client_data` (PACKET_TX, max `MAX_CLIENT_DATA` = 1556 o), `set_channel(idx)`, `channel_index`, `channels`.
  - `mt76::ResponseSignal` + `Mt76::attach_responses` : après l'init, les commandes attendent leur réponse via le lecteur EP `0x85` (xone). Réactivé seulement si aucune réponse manquée pendant l'init.
  - `wlan::clients::ClientTable` : 16 slots, `assoc_id`, quarantaine 1 s, `accept_data` (→ premier message ?).
  - `wlan::dongle` : `RxHandler` (threads lecteurs : réponses → signal, données → `Rx::Data`, reste → `Event`) ; `Dongle` (boucle : `handle(Event, now)`, `tick(now)`, `next_deadline()`, `set_pairing`, `start_ready_blink`, `send_client_data`, `shutdown`). Logique xone : appairage 60 s, rotation canal 2 s, garde-fou 30 s, ré-association d'un client muet, LED.
  - `xdongled` : `readers` (remplace `drain`) ; `service` (file bornée 64, thread signaux SIGINT/SIGTERM/SIGUSR1, boucle d'événements, arrêt propre ou « dongle unplugged ») ; `pair` (`--pair` : `/proc/*/comm` = `xdongled`, hors `--pair`/`--probe`, `rustix::kill_process` SIGUSR1, EPERM → indice sudo) ; `capture` (`--capture <fichier>` : `<s> rx <wcid> <hex>` + lignes `#` de contexte, flush par ligne).
  - Vérifié sans matériel : `--pair` sur faux processus `xdongled` (signal reçu) ; service sans root → arrêt propre « permission denied ». **Rien envoyé au dongle par l'agent.**
- Tests : 98 (core 83, xdongled 15).

## Décisions (formulaire étape 03, 2026-12-10)
- Essai 3 (étape 02) fait par l'utilisateur **avec** la validation 03 (pas d'attente).
- Appairage : `sudo xdongled --pair` (SIGUSR1) en voie principale ; bouton du dongle aussi actif. Pas de socket.
- Rotation de canal pendant l'appairage : oui, comme xone.
- Captures : option `--capture <fichier>` (texte) → tests de l'étape 04.
- Agent : attente des réponses MCU aussi à l'exécution (xone) ; « GIP démarré » = première trame de données acceptée (à affiner étape 04).
- Agent : LED « prêt » = minuterie du `Dongle` (3 s, annulée si appairage/manette), plus de `sleep` bloquant.

## Pièges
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

## En suspens pour l'étape 04
- **D'abord** : retour de la validation (logs `sudo xdongled -v --capture …` + fichier). Si échec : analyser avant de coder.
  - Rien après `pairing for 60 s` : manette sur un autre canal malgré la rotation ? bouton d'appairage de la manette tenu jusqu'au clignotement rapide ? Logs `-vv` (trames `Other`).
  - `connected` puis `never started talking` : données filtrées (vérifier `addr2`/WCID dans `-vv`) ou chiffrement exigé (log `asks for encryption`) → étape 12 avancée.
- Brancher le parseur GIP sur `Rx::Data { wcid, payload }` (`xdongled::readers`) ; état GIP par client (buffer chunks préalloué) ; nettoyage à la dissociation (événement `Disassociate` → étape 04 doit aussi notifier la couche GIP).
- Envoi GIP depuis la boucle d'événements (`Dongle::send_client_data`) : les ACK/handshake GIP partent du thread lecteur → prévoir un `Event` « envoyer » ou un émetteur partagé (buffer + mutex). Choix à faire étape 04.
- Arrêt : POWER off GIP avant `Dongle::shutdown`.
- Tests : rejouer le fichier de capture réel.
- Bouton du dongle : vérifier dans les logs si un appui court suffit (`dongle button pressed`).
