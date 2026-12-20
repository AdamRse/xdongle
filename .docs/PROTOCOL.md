# Protocole

Synthèse étape 00. Sources : §7. Référence principale : **xone (dlundqvist)**, plus récent et plus robuste ; xow pour la structure userspace.
Tout est little-endian sauf mention. `BIT(n)`, `GENMASK(h,l)` : notation noyau.

## 1. USB

### Descripteurs (`045e:02e6`, relevé réel)
- USB 2.01, High Speed, 1 configuration, 1 interface (n° 0), classe vendeur `ff/ff/ff`, 500 mA, remote wakeup.
- 8 endpoints bulk, 512 octets :

| EP | Sens | Usage |
|---|---|---|
| `0x85` | IN | événements MCU + réponses aux commandes (buffer xone : `0x654`) |
| `0x84` | IN | paquets WLAN (données manettes) (buffer xone : `0x8400`) |
| `0x04` | OUT | **tout** l'envoi : commandes MCU, chunks firmware, trames WLAN |
| `0x05..0x09` | OUT | inutilisés |

- Ouverture : `detach_and_claim_interface(0)` (retire `mt76x2u`). xow fait aussi `reset_device` + `set_configuration(1)` avant le claim.
- xone garde 12 transferts IN en vol par EP → avec nusb : `Endpoint::submit` de N buffers préalloués, `wait_next_complete`, re-`submit` du même buffer (zéro allocation).

### Transferts de contrôle (registres)
- Type `VENDOR | DEVICE`, données 4 octets LE, timeout 1000 ms.
- Adresse 32 bits : `wValue = addr >> 16`, `wIndex = addr & 0xffff`.
- Requêtes :

| Req | Nom | Usage |
|---|---|---|
| `0x01` | `DEV_MODE` | OUT sans données, `wValue` = `0x12` (load IVB) ou `0x01` (reset IVB, xow) |
| `0x02` | `WRITE` | — |
| `0x06` | `MULTI_WRITE` | écriture registre MAC/BBP |
| `0x07` | `MULTI_READ` | lecture registre MAC/BBP |
| `0x09` | `READ_EEPROM` | — |
| `0x42` | `WRITE_FCE` | — |
| `0x46` | `WRITE_CFG` | écriture registre « CFG » |
| `0x47` | `READ_CFG` | lecture registre « CFG » |

- Convention xone : `addr | BIT(30)` (`MT_VEND_TYPE_CFG`) → utiliser `READ_CFG`/`WRITE_CFG`.

### Messages bulk OUT (EP `0x04`)
- Format : `info u32` + payload + padding à 4 octets + **trailer 4 octets à zéro**.
- `info` commande MCU : `LEN[15:0]` (payload paddé) · `SEQ[19:16]` · `CMD[26:20]` · `PORT[29:27]=2` (CPU_TX) · `TYPE[31:30]=1` (cmd).
- `info` chunk firmware : xone = `TYPE=1` (cmd), `CMD=0`, `SEQ=0`, `LEN` paddé ; xow = `TYPE=0`, `LEN` non paddé. Les deux marchent ; **Xdongle suit xone** (corrigé étape 02).
- `info` trame WLAN : `LEN` · `BIT(19)` 802.11 · `BIT(24)` WIV · `QSEL[26:25]=2` (EDCA) · `DPORT[29:27]=0` (WLAN) · `TYPE=0`.
- Séquence (xone) : `SEQ` 1..15 (0 = pas de réponse). `FUN_SET_OP Q_SELECT` : jamais d'attente (choisit où vont les réponses). Réponse manquante → arrêt de l'attente pour la suite (xone). Pendant l'init, attendre la réponse (EP `0x85`, `EVT ≤ 2`, même `SEQ`) avant la commande suivante, timeout 1 s ; sinon le MCU sature et ne répond plus jusqu'au débranchement. Après l'init (xone, Xdongle étape 03) : attente conservée, la réponse arrive par le thread lecteur (`ResponseSignal`) ; `PACKET_TX` jamais attendu ; réponse manquante → plus d'attente.

### Messages bulk IN
- Un transfert IN = un message (xone `xone_dongle_process_buffer`). Retirer `info` (4 o) en tête et le trailer (4 o) en fin ; le champ `LEN` n'est pas utilisé.
- `info u32` : `LEN[13:0]` · `SELF_GEN BIT(15)` · `SEQ[19:16]` · `EVT[23:20]` · `PCIE_INTR BIT(24)` · `QSEL[26:25]` · `PORT[29:27]` · `TYPE[31:30]` ; puis payload ; puis trailer 4 octets.
- `PORT=1` (CPU_RX) + `SEQ≠0` + `EVT≤2` → réponse à commande. Autres messages `SEQ=1` → ignorer.
- `PORT=0` (WLAN) → trame WLAN (§4). `PORT=1` → événement :

| EVT | Sens |
|---|---|
| `0x00/01/02` | réponse cmd : DONE / ERROR / RETRY |
| `0x04` | bouton du dongle pressé → appairage |
| `0x0a` | canaux (non utilisé) |
| `0x0c` | trame WLAN reçue (§4) — **c'est par là qu'arrivent les données des manettes** (constaté étape 04 ; EP `0x84` = autres trames WLAN) |
| `0x0d` | coredump firmware |
| `0x0e` | client perdu, `payload[0]` = WCID |

## 2. Firmware

### Source officielle (catalogue Windows Update, via xone `install/firmware.sh`)

| PID | URL (cab) | Fichier | SHA-256 (fichier extrait) |
|---|---|---|---|
| `02e6` | `https://catalog.s.download.windowsupdate.com/d/msdownload/update/driver/drvs/2017/03/2ea9591b-f751-442c-80ce-8f4692cdc67b_6b555a3a288153cf04aec6e03cba360afe2fce34.cab` | `FW_ACC_00U.bin` | `080ce4091e53a4ef3e5fe29939f51fd91f46d6a88be6d67eb6e99a5723b3a223` |
| `02fe` | `https://catalog.s.download.windowsupdate.com/c/msdownload/update/driver/drvs/2017/07/1cd6a87c-623f-4407-a52d-c31be49e925c_e19f60808bdcbfbd3c3df6be3e71ffc52e43261e.cab` | `FW_ACC_00U.bin` | `48084d9fa53b9bb04358f3bb127b7495dc8f7bb0b3ca1437bd24ef2b6eabdf66` |
| `02f9` | `https://catalog.s.download.windowsupdate.com/c/msdownload/update/driver/drvs/2017/06/1dbd7cb4-53bc-4857-a5b0-5955c8acaf71_9081931e7d664429a93ffda0db41b7545b7ac257.cab` | `FW_ACC_CL.bin` | `0023a7bae02974834500c665a281e25b1ba52c9226c84989f9084fa5ce591d9b` |
| `091e` | `https://catalog.s.download.windowsupdate.com/d/msdownload/update/driver/drvs/2017/08/aeff215c-3bc4-4d36-a3ea-e14bfa8fa9d2_e58550c4f74a27e51e5cb6868b10ff633fa77164.cab` | `FW_ACC_BR.bin` | `e2710daf81e7b36d35985348f68a81d18bc537a2b0c508ffdfde6ac3eae1bad7` |

- Vérifié étape 00 (`02e6`) : cab 216 868 o (SHA-256 cab `d89a72e8dc10b7c4f16d5c887fe7f54c34c22005ac1f360704d5d9462258ef32`), contient `FW_ACC_00U.bin`, `mt7612us.{sys,inf,cat}` ; INF : `DriverVer=11/30/2015,21.50.45.656`, « Copyright 2015 Microsoft ».
- Licence : propriétaire, conditions d'utilisation Microsoft (`https://www.microsoft.com/en-us/legal/terms-of-use`). Pas de redistribution → script, avertissement affiché, jamais commité.
- Extraction : `cabextract -F FW_ACC_00U.bin x.cab` ou `7z e x.cab FW_ACC_00U.bin` ou `bsdtar -xf x.cab FW_ACC_00U.bin`. Vérifier SHA-256 **après** extraction.

### Format
- En-tête 32 o : `ilm_len u32` · `dlm_len u32` · `build_ver u16` · `fw_ver u16` · `pad[4]` · `build_time[16]` (ASCII).
- Taille fichier = 32 + ILM + DLM (sinon refuser).
- Relevé étape 10 (fichiers Windows Update, SHA-256 OK, en-tête cohérent, `build_ver 1`, `fw_ver 0`) :

| PID | ILM | DLM | Total | Build |
|---|---|---|---|---|
| `02e6` | 60 856 | 9 120 | 70 008 | `201509162123____` |
| `02fe` | 61 456 | 9 132 | 70 620 | `201703281033____` |
| `02f9` | 64 316 | 9 172 | 73 520 | `201703171751____` |
| `091e` | 65 464 | 9 212 | 74 708 | `201604261926____` |

- Build attendu par modèle : `DongleModel::firmware_build` ; autre build → warn (service + `--probe`), pas de refus.

### Chargement (xone `xone_mt76_load_firmware`)
1. Lire `FCE_DMA_ADDR` (`0x0230`, CFG). ≠ 0 → firmware déjà présent → **reset** (voir piège ci-dessous).
2. Config DMA : `USB_U3DMA_CFG` (`0x9018`, CFG) = `BIT(22)|BIT(23)` (RX/TX bulk) ; `FCE_PSE_CTRL` (`0x0800`) = 1 ; `TX_CPU_FROM_FCE_BASE_PTR` (`0x09a0`) = `0x400230` ; `..._MAX_COUNT` (`0x09a4`) = 1 ; `..._CPU_DESC_IDX` (`0x09a8`) = 1 ; `FCE_PDMA_GLOBAL_CONF` (`0x09c4`) = `0x44` ; `FCE_SKIP_FS` (`0x0a6c`) = 3.
3. ILM à l'offset `0x080000`, puis DLM à `0x110800`, par chunks de `0x3800` :
   - `FCE_DMA_ADDR` (CFG) = offset + pos ; `FCE_DMA_LEN` (`0x0234`, CFG) = `len_paddé << 16` ;
   - bulk OUT chunk (§1, TYPE=0) ;
   - poll `FCE_DMA_LEN` == `0xc0000000 | len_paddé << 16` (50 essais × 10-20 ms).
4. `FCE_DMA_ADDR` (CFG) = 0.
5. RF patch : `0x0130` (CFG) &= `~BIT(19)` (sinon radio muette, pas de beacon).
   - Vérifié 2026-12-11 : si `mt76x2u` a touché la puce (ROM patch noyau), RX OK mais **aucune émission** malgré reset firmware → écarter `mt76x2u` (xone : blacklist, xow : alias modprobe) puis rebrancher.
6. Load IVB : `DEV_MODE`, `wValue=0x12`.
7. Attendre 500 ms (le chip se déconnecte brièvement de l'USB au démarrage firmware !), puis poll `FCE_DMA_ADDR & 1 == 1`.
   - xone (`xone_mt76_wait_keepalive`) : pas d'attente muette → lecture `FCE_DMA_ADDR` toutes les 10-20 ms pendant 500 ms. Après ré-énumération sans coupure d'alimentation (redémarrage à chaud), un trou de quelques centaines de ms (LPM USB 2.0) fait décrocher la puce au 1ᵉʳ accès, en boucle. Xdongle (B01) : idem (15 ms).
   - Xdongle : toute erreur USB après le load IVB = ré-énumération probable → rouvrir (même port physique, nouvelle adresse, 5 s max) puis poll. Pas de nouvelle adresse au bout de 5 s = puce plantée (cas B01) → timeout à la réouverture → `Mt76Error::Unresponsive`.
- Jamais de `usb_reset_device` avant le chargement (xone `dongle.c` probe : la puce disparaît alors du bus jusqu'au débranchement physique ; mainline `mt76x2u` en fait un, xow aussi via libusb).
- LPM : mainline `mt76x2u` a `disable_hub_initiated_lpm = 1` ; Xdongle coupe `power/usb2_hardware_lpm` (règle udev, B01).
- Puce plantée (B01, 2026-12-15) : plus aucune réponse aux transferts de contrôle, puis plus d'énumération du tout (`device descriptor read/64, error -110`) d'un boot et d'une veille à l'autre. Le noyau coupe le port (« attempt power cycle ») sans effet : seul un débranchement physique (ou coupure secteur) la récupère. Les ports USB restent alimentés PC éteint/en veille.

### Reset firmware déjà chargé
- xone : RF patch → load IVB (`0x12`) → poll `FCE_DMA_ADDR & 0x80000000` → 500 ms → **pas** de ré-upload (suppose firmware Microsoft déjà résident).
- xone récent (`xone_mt76_load_firmware`) : `quiesce` (`MAC_SYS_CTRL` = 0, 20 ms, vidage des EP IN par lectures 20 ms, 250 ms max) → `DEV_MODE 0x01` → 5-10 ms → poll `FCE_DMA_ADDR` bit 0 à 0 → ré-upload complet. Xdongle (B01) : quiesce ajouté, reste xow ci-dessous.
- Arrêt (xone `disconnect`/`shutdown`, xow `~Mt76`, mainline) : aucun reset MCU ni USB → firmware résident au boot suivant = cas normal. xone suspend : `MAC_SYS_CTRL`=0 + WoW + `RADIO_OFF_AUTO_WAKEUP` (non repris : Xdongle arrête le service avant la veille).
- xow : RF patch → `DEV_MODE wValue=0x01` → poll jusqu'à `FCE_DMA_ADDR == 0x80000000` (corrigé étape 02 : `pollTimeout` boucle tant que la condition est vraie) → **ré-upload** complet. **Choix Xdongle (étape 02)** : toujours cette méthode si firmware présent.
- ⚠️ Cas Xdongle : `mt76x2u` a chargé `mt7662.bin` + ROM patch MediaTek (pas le firmware Microsoft). Reset seul (xone) = mauvais firmware. Tester étape 02 : variante xow (reset + ré-upload). Échec → débrancher/rebrancher nécessaire → alias modprobe ciblé (SPECS « Conflit »).
- Constaté étape 06 (2026-12-12, firmware Microsoft déjà résident : après veille, SIGKILL, arrêt/redémarrage) : reset xow + ré-upload OK (`firmware running`), mais 1ʳᵉ init radio souvent KO : POWER_SAVING_OP (20) sans réponse puis écriture registre en timeout USB. 2ᵉ tentative complète (nouveau reset + upload) : OK, parfois avec POWER_SAVING_OP encore sans réponse (sans conséquence). Remède : jusqu'à 3 tentatives (`service::INIT_ATTEMPTS`). Cause exacte non établie (piste : délai après reset, cf. xone 500 ms).

## 3. Init MT76 (xone `__xone_mt76_init_radio`, ordre strict)
Commandes MCU (CMD) : `1` FUN_SET_OP · `2` LOAD_CR · `3` INIT_GAIN_OP (= commande Microsoft, « ms cmd ») · `8` BURST_WRITE · `16` LED_MODE_OP · `20` POWER_SAVING_OP · `24` WOW_FEATURE · `30` SWITCH_CHANNEL_OP · `31` CALIBRATION_OP · `0` PACKET_TX.

Commandes Microsoft (CMD 3, payload `u32 id` + données) : `0x00` SET_MAC_ADDRESS · `0x01` ADD_CLIENT · `0x02` REMOVE_CLIENT · `0x05` SET_IDLE_TIME · `0x07` SET_CHAN_CANDIDATES.

BURST_WRITE : payload `u32 (addr + 0x410000)` + données (écrit mémoire chip : MAC, WCID, beacon, clés).

1. FUN_SET_OP `[Q_SELECT=1, 1]`.
2. POWER_SAVING_OP `[RADIO_ON=0x31]`.
3. LOAD_CR `[RF_BBP_CR=2]`.
4. Registres (MULTI_WRITE) : liste xone `xone_mt76_init_registers` (≈ 65 écritures, valeurs fixes ; reprendre telle quelle avec citation).
5. **Effacer les clés** (BURST_WRITE zéros) : pour WCID 0..16 : ATTR (`0xa800 + n*4`, 4 o), IV (`0xa000 + n*8`, 8 o), KEY (`0x8000 + n*32`, 32 o) ; clés partagées `0xac00` et `0xb400` (8×4×32 o chacun) ; modes `0xb000` et `0xb3f0` (16 o). Sinon SRAM aléatoire → chiffrement fantôme → manette associée mais muette.
6. Calibration quartz : efuse `XTAL_TRIM_2` (`0x9e`) / repli `XTAL_TRIM_1` (`0x3a`), défaut `0x14` → `XO_CTRL5` (`0x0114`, CFG) bits C2, `XO_CTRL6` (`0x0118`, CFG), `CMB_CTRL` (`0x0020`) = `0x0091a7ff`.
7. Adresse MAC : efuse `0x04` (6 o). Si `[0] ≠ 0x62` → forcer `62:45:bd:…` (manettes n'acceptent que `62:45:bx`). Écrire `MAC_ADDR_DW0` (`0x1008`) et `MAC_BSSID_DW0` (`0x1010`) en BURST_WRITE, puis ms `SET_MAC_ADDRESS`. MAC contrefaite connue : `62:45:b4:e7:a4:ef` → avertir.
8. ms `SET_IDLE_TIME` `[64 u32]` (évite déconnexion manette inactive).
9. Calibration radio : `BBP(AGC,8)` et `BBP(AGC,9)` = `0x18365efa` ; `MAC_SYS_CTRL` (`0x1004`) = 0, `RF_BYPASS_0` = 0, `RF_SETTING_0` = 0 ; CALIBRATION_OP `[TEMP_SENSOR=2,0]`, `[RXDCOC=3,1]`, `[RC=4,0]` ; `MAC_SYS_CTRL` = `ENABLE_TX|ENABLE_RX` (`BIT(2)|BIT(3)`).
10. Canaux :
    - `RX_FILTR_CFG` (`0x1400`) = `0x014f13` (promiscuité) ;
    - pour les 12 canaux : puissance (efuse table, §3 bis) puis SWITCH_CHANNEL_OP ; garder le **premier** canal de puissance max ;
    - `RX_FILTR_CFG` = `0x017f17` ;
    - SWITCH canal choisi `scan=1` → RADIO_OFF (`0x30`) → 50 ms → RADIO_ON → SWITCH `scan=0` ;
    - ms `SET_CHAN_CANDIDATES` : `[1, canal_choisi, 11, les 11 autres canaux]` (u32 chacun).
11. Attendre 1 s (obligatoire après changement de canal).
12. WOW_FEATURE `[TRAFFIC=3 u32, TO_FIRMWARE=0 u8]` puis `[ENABLE=1 u32, 0 u8, canal u8]` (neutralise un état WoW résiduel).
13. Appairage off (§4) → écrit beacon + `BEACON_TIME_CFG`.

Arrêt : LED off (LED_MODE_OP `[2]`), POWER_SAVING_OP `[RADIO_OFF]`.

### 3 bis. Canaux et puissance
- Liste (index, bande, BW) : `1,6,11` (2,4 GHz, BW20, sous-bandes LOW/MID/HIGH=1/2/3) ; `36,40,44,48` (BW40, UNII-1) ; `149,153,157,161,165` (BW80, UNII-3). `scan=1` pour 1,6,11,36,44,149,157.
- Puissance : efuse 8 o à `0x56` (2,4 GHz, cible `[4]`) ou `0x62 + groupe*5` (5 GHz, cible `[5]`) ; offset `[idx+bande]` : `BIT(7)` actif, `BIT(6)` signe +, `[5:0]` pas 0,5 dB ; borner `0..0x2f`.
- SWITCH_CHANNEL_OP payload 20 o : `canal u8` · `pad[3]` · `tx_rx u16=0x0101` · `pad[10]` · `bw u8 (0=20,1=40,2=80)` · `power u8` · `scan u8` · `0 u8`.

### LED du dongle
- LED_MODE_OP `[u32]` : `0` clignote (appairage) · `1` fixe (≥ 1 manette) · `2` éteinte.

## 4. Wi-Fi

### Trames reçues
- Payload WLAN = RXWI 32 o + trame 802.11.
- RXWI : `rxinfo u32` (`BIT(14)` = L2PAD : 2 o de bourrage après l'en-tête 802.11) · `ctl u32` (`WCID[7:0]`, `MPDU_LEN[29:16]`) · `tid_sn u16` · `rate u16` · `rssi[4]` · `bbp[16]`.
- Rejeter si `MPDU_LEN` > octets reçus (écho de notre propre beacon) ; tronquer la trame à `MPDU_LEN` (bourrage L2PAD non compté).
- Longueur d'en-tête : mgmt 24 ; data 24 (+6 si `TODS|FROMDS`, +2 si QoS) ; trames de contrôle ignorées.
- Dispatch sur `frame_control` (type/sous-type) :

| Trame | Action |
|---|---|
| Data / QoS data (`0x88`) | données GIP du WCID (vérifier `addr2` = MAC du client) ; en-tête 26 o (+2 si L2PAD) |
| Mgmt / assoc req (`0x00`) | si `addr1` = notre MAC et `addr2` unicast valide → association |
| Mgmt / disassoc (`0xa0`) | retrait client (manettes 1537 : se dissocient pendant l'appairage) |
| Mgmt / réservé (`0x70`) | commande client : `data[0]=0x70`, `data[1]` = cmd : `0x01` PAIR_REQ, `0x10` ENABLE_ENCRYPTION (ignorer tant que pas de chiffrement) |

### Beacon (BURST_WRITE à `0xc000`)
- TXWI (20 o) : `flags = TS (BIT(3))`, `rate PHY[15:13]=1` (OFDM), `ack_ctl = NSEQ (BIT(1))`, `len_ctl` = longueur trame.
- 802.11 mgmt beacon : DA broadcast, SA = BSSID = notre MAC ; intervalle 100 ; capabilities `0xc631` ; puis IE (20 o) :
  `00 00 dd 10 00 50 f2 11 01 10 <pair> a5 30 99 <canal> 00 00 00 00 00` (OUI Microsoft `00:50:f2`, `pair` = 1 en appairage).
- `BEACON_TIME_CFG` (`0x1114`) = `BEACON_TX|TBTT_EN|SYNC_MODE(3)|TIMER_EN|INTVAL 0x0640`.

### Appairage
- Déclencheurs : EVT `0x04` (bouton), `SIGUSR1`, CLI.
- On : `RX_FILTR_CFG` = `0x014f13`, beacon `pair=1`, LED clignote. Off : `0x017f17`, `pair=0`, LED fixe si clients sinon éteinte.
- Timeout 60 s.
- xone récent : rotation de canal toutes les 2 s pendant l'appairage si aucun client et aucune trame reçue depuis 2 s (manette sur un autre canal). Optionnel, à évaluer étape 03.
- Réception PAIR_REQ → réponse via port WLAN : TXWI (`ack_ctl=REQ`, `wcid=0xff`, OFDM, `MPDU_DENSITY=4` → `flags = 5 << 5`) + mgmt réservé (`0x70`) DA = manette + payload `70 02 00 45 55 01 0f 8f ff 87 1f` → appairage off.
- Rotation (xone, Xdongle étape 03) : toutes les 2 s, si aucun client et rien entendu depuis 2 s (assoc req, PAIR_REQ, bouton, données), `SWITCH_CHANNEL_OP` sur le canal suivant de la liste (12, circulaire). Beacon non réécrit (octet canal inchangé, comme xone).

### Association
- Allouer WCID libre 1..16 (index chip = WCID − 1).
- BURST_WRITE `0x1800 + WCID*8` = MAC manette.
- ms `ADD_CLIENT` `[WCID−1, 0, 0, 0, 0x40, 0x1f, 0, 0]`.
- Assoc resp via port WLAN : TXWI (comme ci-dessus) + mgmt `0x10` ; status `0x0110`, AID `0x0f00`, + 8 o à zéro.
- LED fixe.
- Garde-fou xone : aucun paquet GIP dans les 30 s → retirer le client (Xdongle étape 03 : « aucune donnée »).
- Filtrage (xone) : assoc req ignorée si `addr1` ≠ notre MAC ou `addr2` multicast/nulle. Client déjà présent qui se ré-associe : gardé s'il a parlé ou s'il a < 1 s, sinon retiré puis ré-associé. Données acceptées seulement si `addr2` = MAC du client du WCID. Événements par WCID porteurs d'un `assoc_id` (ignorés si le slot a changé). Slot libéré sans le chip : quarantaine 1 s.

### Retrait
- Déclencheurs : disassoc, EVT `0x0e`, GIP status non connecté, arrêt.
- ms `REMOVE_CLIENT` `[WCID−1, 0, 0, 0]` ; BURST_WRITE zéros : `0x1800+WCID*8` (6 o), IV, ATTR, KEY.
- LED éteinte si plus de client et pas d'appairage.

### Envoi de données à une manette
- Commande MCU `PACKET_TX` (CMD 0, SEQ 0) dont le payload est :
  `[00 00 queue WCID−1 00 00 00 00]` (`queue` 0 = data) · TXWI (`wcid=WCID−1`, `ack_ctl=REQ`, OFDM, `MPDU_DENSITY=4`, `len_ctl = 26 + len GIP`) · en-tête QoS data 26 o (`FC = 0x88` + `FROMDS BIT(9)` ; durée 144 ; addr1 = manette, addr2 = addr3 = notre MAC ; QoS 0) · 2 o zéro · paquet GIP · padding.
- Taille max xone : `0x654` o par message.

## 5. GIP

### En-tête (variable, xone `gip_encode_header` / `gip_decode_header`)
- `command u8` · `options u8` · `sequence u8` · `length varint` · [`chunk_offset varint` si `CHUNK`].
- varint : 7 bits par octet, `BIT(7)` = suite (LEB128, ≤ 4 octets).
- Longueur d'en-tête **paire** à l'émission : si impaire, mettre `BIT(7)` sur le dernier octet de longueur et ajouter `0x00`.
- `options` : `CLIENT_ID[3:0]` (0 = manette, >0 = accessoire) · `ACK BIT(4)` · `INTERNAL BIT(5)` (commande système) · `CHUNK_START BIT(6)` · `CHUNK BIT(7)`.
- Un buffer WLAN peut contenir plusieurs paquets GIP consécutifs.
- Séquence émise : compteur **par adaptateur** 1..255 (0 sauté) ; ACK = séquence du paquet reçu (xone `data_sequence`).
- Décodage (xone `gip_process_buffer`) : paquets consécutifs tant qu'il reste > 3 o ; `length` > reste → erreur, reste de la trame abandonné (pas de resynchro).
- Paquet max 58 o (sinon chunks).

### Constaté sur matériel (étape 04, Xbox One S `045e:02ea`, fw 3.1.1221.0, hw 1284.1.1.1)
- Sans réponse de l'hôte, ANNOUNCE répété toutes les ~500 ms (séquence +1), **sans** drapeau ACK : `02 20 seq 1c` + 28 o.
- Trame réelle : `0220011c 7eed80b69812 0000 5e04 ea02 0300 0100 c504 0000 0405 0100 0100 0100`.
- IDENTIFY : 218 o en 4 chunks (`04 f0` 1er avec ACK, `04 a0` ×2 sans ACK, `04 b0` dernier avec ACK) + chunk vide `04 a0 01 00 da01`. En-tête des chunks suivants paddé (`ba 00` = 58). Classe `Windows.Xbox.Input.Gamepad`, 3 interfaces.
- INPUT : 18 o (`20 00 seq 0e` + 14), **chaque état envoyé 3 fois** (~8 ms d'écart, séquence +1), sans ACK. Sticks au repos ≠ 0 (ex. LX 0x1043, LY −1057) : zone morte à prévoir (étape 05).
- STATUS : `03 20 seq 04 86 01 00 00` toutes les ~20 s (piles, niveau haut).
- VIRTUAL_KEY : `07 30 seq 02 01 5b` / `… 00 5b` (**avec** ACK).
- Manette déjà appairée au dongle : en mode appairage, simple reconnexion sans PAIR_REQ.
- RB (`0x2000`) signalé enfoncé en permanence sur la manette de l'utilisateur (bouton peut-être coincé) : à revérifier étape 05.
- Commandes client mgmt `0x70` vues : `0x0e` (après association), `0x06` (avant départ, appairage sans réponse GIP) — sens inconnu, ignorées.

### Commandes
| Cmd | Interne | Nom | Sens | Notes |
|---|---|---|---|---|
| `0x01` | oui | ACK | ↔ | payload 9 o : `0, cmd, options, len u16, 0, 0, remaining u16` |
| `0x02` | oui | ANNOUNCE | ← | 28 o : MAC[6], `u16`, VID, PID, fw (4×u16), hw (4×u16) |
| `0x03` | oui | STATUS | ← | `status` : batterie `[1:0]`, type `[3:2]`, connecté `BIT(7)` (absent → déconnexion) |
| `0x04` | oui | IDENTIFY | ↔ | requête vide ; réponse chunkée (classes, interfaces GUID, commandes) |
| `0x05` | oui | POWER | → | `0x00` on, `0x01` veille, `0x04` off, `0x07` reset |
| `0x06` | oui | AUTHENTICATE | ↔ | ignoré (chiffrement reporté) |
| `0x07` | oui | VIRTUAL_KEY | ← | `down u8, key u8` ; `key 0x5b` = bouton Guide |
| `0x0a` | oui | LED | → | `0, mode, luminosité (0..0x20, défaut 0x14)` |
| `0x0c` | non | FIRMWARE | ← | Elite 2 fw ≥ 5.11 : palettes `[14]` |
| `0x1e` | oui | EXTENDED | ↔ | `0x04` = numéro de série (facultatif) |
| `0x09` | non | RUMBLE | → | voir ci-dessous |
| `0x20` | non | INPUT | ← | voir ci-dessous |
| `0x4d` | non (ACK) | « extra data » | → | `[07 00]`, requis Elite 2 fw ≥ 5.11 |

- ACK sur le fil : `01 (0x20|client) seq 09` + `00 cmd (0x20|client) len_le16 00 00 remaining_le16` (`remaining` ≠ 0 seulement pour chunks).
- Répondre ACK à tout paquet reçu avec `ACK` : `hdr(cmd=0x01, options=client|INTERNAL, seq = seq reçu)`, payload `cmd` reçu, `options = client|INTERNAL`, `length = chunk_offset + length` reçus.

### Chunks (réception)
- `CHUNK_START` : `chunk_offset` = taille totale (≤ 0xffff) → buffer ; données du 1er paquet à l'offset 0. Xdongle : 4 Kio préalloués par client (agrandi une fois si besoin).
- Chunks suivants (`CHUNK`) : copier à `chunk_offset` ; erreur si commande ≠ ou `offset+len` > total ; ACK (`length` = offset+len, `remaining` = total − ça) si demandé **ou** dernier chunk non vide.
- Chunk vide (`length=0`) = fin → dispatcher le paquet complet (sans ACK). Chunk vide sans buffer : ignoré.

### IDENTIFY (xone `gip_handle_pkt_identify`)
- ≥ 32 o : 16 o inconnus + 8 offsets `le16` (commandes, fw, audio, caps out, caps in, **classes @26**, **interfaces @28**, HID). Offsets relatifs à l'octet 16.
- Classes : `u8 n` puis n × (`le16 len`, ASCII sans NUL), n = 0 ou len = 0 → invalide. Ex. `Windows.Xbox.Input.Gamepad`.
- Interfaces : `u8 n` puis n × GUID 16 o (ordre `GUID_INIT` : u32/u16/u16 LE + 8 o). Partage `fe d2 dd ec 87 d3 94 42 bd 96 1a 71 2e 3d c7 7d`, DLI `6b e5 f2 87 bb c3 b1 49 82 65 ff ff f3 77 99 ee`.

### Handshake (xone + xow)
1. ← ANNOUNCE (28 o exactement) → mémoriser VID/PID/versions ; → IDENTIFY (requête vide `04 20 seq 00`).
2. ← IDENTIFY (chunké) → interfaces (GUID Partage `ecddd2fe-d387-4294-bd96-1a712e3dc77d`, DLI `87f2e56b-c3bb-49b1-8265-fffff37799ee`).
3. (xone : 700 ms après IDENTIFY, « manettes muettes au réveil ») → POWER on (`05 20 seq 01 00`). Xdongle : si pas d'IDENTIFY en 2 s → init quand même (xow).
4. → LED (`mode 1`, luminosité `0x14`).
5. → RUMBLE stop (moteurs `0x0f`, durée `0xff`, repeat `0xeb`) : débloque l'envoi d'entrées sur certaines manettes.
6. (Elite 2 fw ≥ 5.11) → `0x4d [07 00]`.
7. Créer la manette uinput ; ← INPUT en continu.
- xow : s'arrête à ANNOUNCE → POWER/LED/série, sans IDENTIFY (fonctionne pour Xbox One). IDENTIFY nécessaire pour Partage/DLI.
- xone envoie aussi AUTHENTICATE (étape 12) et EXTENDED série `1e 20 seq 01 04` (xow : options `0x30`) : non envoyés par Xdongle.
- Aucun délai ni renvoi entre paquets (xone, xow).
- STATUS `BIT(7)` = 0 → manette éteinte (xone retire le client GIP, pas le client Wi-Fi).
- Déconnexion propre : → POWER off (`05 20 seq 01 04`), à l'arrêt du service.

### INPUT (`0x20`, ≥ 14 o)
- `buttons u16` : `BIT(2)` Menu · `3` View · `4` A · `5` B · `6` X · `7` Y · `8` haut · `9` bas · `10` gauche · `11` droite · `12` LB · `13` RB · `14` L3 · `15` R3.
- `LT u16`, `RT u16` (0..1023) · `LX, LY, RX, RY i16` (Y à inverser : `!y`).
- Partage (Series, si interface GUID Partage) : octet `data[len − 18]` (`len − 26` si DLI aussi).
- Partage : octet entier, ≠ 0 = enfoncé ; `len < offset` → ignoré.
- Palettes (xone `gip_gamepad_query_paddles`, VID `045e` seulement ; version = fw majeur.mineur) : Elite (`02e3`) `data[28]` ; Elite 2 (`0b00`) fw ≤ 4.x : `data[14]` ; ≤ 5.10 : `data[18]` ; ≥ 5.11 : FIRMWARE `0x0c` (≥ 16 o, `data[14]` palettes, `data[15]` profil ignoré), après `0x4d`.
- Bits P1..P4 = bits 0..3. Elite 2 : P1 → `GRIPR`, P2 → `GRIPR2`, P3 → `GRIPL`, P4 → `GRIPL2`. Elite : P2 → `GRIPR`, P4 → `GRIPR2`, P1 → `GRIPL`, P3 → `GRIPL2`.
- `0x4d` : options `ACK|client` (pas INTERNAL), `[07 00]`, envoyé juste après POWER on (xone `gip_init_extra_data`).
- Aucune particularité PID Series (`0b12`/`0b13`) dans xone : tout passe par les GUID IDENTIFY.
- Constaté (09, One S) : IDENTIFY reçu ~65 ms après ANNOUNCE.

### RUMBLE (`0x09`, 9 o)
- `0` · `moteurs` (`BIT(0)` droit, `BIT(1)` gauche, `BIT(2)` gâchette D, `BIT(3)` gâchette G) · `LT` · `RT` · `gauche` · `droit` (0..100) · `durée` (×10 ms, `0xff` = max) · `délai` · `répétitions`.
- uinput `strong_magnitude` → gauche, `weak_magnitude` → droit (× 100 / 0xffff).
- **≥ 10 ms entre deux paquets** (bug firmware manette) → coalescer, envoyer le dernier état.
- xone : `input_ff_create_memless` (noyau gère durée/gain), paquet fixe `0x0f … 0xff 0 0xeb`, seuls gauche/droit changent ; gâchettes jamais pilotées ; aucun stop à la déconnexion.
- xow : uinput brut, durée/délai/répétitions transmis au firmware (`length/10`, 0 ou > 0xff → 0xff ; `repeat = count − 1`) ; gâchettes via `direction` (astuce, non reprise).
- Xdongle (08) : comme xone côté paquet ; minutage/mélange côté hôte (`gip::rumble::Mixer`, sémantique ff-memless : `count` cycles délai puis durée, durée 0 = infini, magnitudes additionnées saturées, × gain).
- Constaté (08, Xbox One S) : paquet `0x0f … 0xff 0 0xeb` accepté, niveaux 37/0 et 0/56 ressentis, stop `0/0` immédiat ; aucune entrée perdue.
- uinput (constaté, noyau 7.0) : à l'effacement d'un effet, le noyau envoie d'abord un stop (`EV_FF id 0`) puis `UI_FF_ERASE`.

## 6. Différences de modèles
- **Xbox One** (1537, 1697, 1708) : base. 1537 : association/dissociation/association pendant l'appairage.
- **Series X|S** (1914, PID `0b12`/`0b13`…) : bouton Partage (GUID Partage via IDENTIFY). xow : « non testé ». Peut exiger une manette à jour.
- **Elite** (`02e3`) / **Elite 2** (`0b00`) : palettes, position selon version firmware (§5).
- Authentification/chiffrement : optionnels côté manette (« certains appareils sautent l'authentification » — xone) → reporté.
- Dongles : init identique ; seuls PID et firmware changent (§2). Vérifié étape 10 : xone (`transport/dongle.c` `xone_dongle_fw_load`) n'utilise le PID que pour le nom du firmware (`xone_dongle_<pid>.bin`, option `fw_override`) ; ASIC/chip id seulement journalisés. xow : 02e6/02fe/091e (pas 02f9), un seul firmware (cab 02fe) pour tous.
- `mt76x2u` ne déclare que 02e6/02fe (`modinfo`, noyau 7.0) → garde inutile pour 02f9/091e.
- 02e6 (constaté) : chip id efuse `7612`, USB 2.01, `bcdDevice 1.00`.

## 7. Sources
- xow (userspace C++, archivé, GPL-2.0-or-later) : `https://github.com/medusalix/xow` (commit `d335d60`, 2022-04-24). Fichiers : `dongle/usb.cpp`, `dongle/mt76.{h,cpp}`, `dongle/dongle.cpp`, `controller/gip.{h,cpp}`, `controller/controller.cpp`, `install/modprobe.conf`.
- xone (noyau, GPL-2.0-or-later) : original `https://github.com/medusalix/xone` (maintenance) ; fork actif jusqu'en 07/2026 `https://github.com/dlundqvist/xone` (commit `80d3cfa`, 2026-12-07, plus maintenu). Fichiers : `transport/mt76.{h,c}`, `transport/mt76_defs.h`, `transport/dongle.c`, `bus/protocol.{h,c}`, `driver/gamepad.c`, `install/firmware.sh`.
- Constantes MT76 d'origine : OpenWrt mt76 (ISC) — reprises par xow/xone.
- Firmware : catalogue Windows Update (§2).
