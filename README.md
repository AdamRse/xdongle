# Xdongle

Driver Linux en espace utilisateur (Rust) pour le **dongle USB sans fil Xbox One** et les manettes Xbox One (puis Series X|S et Elite).
La manette apparaît comme une manette standard, utilisable par les jeux (Steam, SDL…). Aucun module kernel : Xdongle survit aux mises à jour du noyau.

> 🚧 **En développement** : pas encore utilisable avec une manette. Le dongle s'initialise (étape 02) ; l'appairage arrive à l'étape 03. Voir `.docs/ROADMAP.md`.

## Fonctionnalités prévues
- Reconnaissance du dongle et appairage des manettes.
- Jusqu'à 8 manettes simultanées.
- Vibrations.
- Manettes Xbox One, Series X|S, Elite.
- Démarrage automatique au branchement du dongle (udev + systemd).

## Matériel
- Dongle testé : **Xbox Wireless Adapter for Windows, modèle 2015** (`045e:02e6`, le « gros » modèle).
- Prévus mais non testés : modèle slim 2017 (`045e:02fe`), adaptateurs intégrés (`045e:02f9`, `045e:091e`).

Pour connaître ton modèle : `lsusb | grep 045e`.

## Installation
*Installation complète à venir (étape 06 : scripts, étape 11 : paquet `.deb`).*

### Firmware du dongle
Le firmware du dongle appartient à Microsoft : il n'est **pas** fourni dans ce dépôt. Un script le télécharge depuis la source officielle (Windows Update) et vérifie son empreinte :

```bash
sudo apt install -y cabextract curl
./scripts/fetch-firmware.sh
```

- Le dongle doit être branché (le script détecte son modèle). Sinon : `--pid 02e6` (ou `02fe`, `02f9`, `091e`).
- Le script affiche les conditions d'utilisation Microsoft et demande ton accord (`--accept-license` pour ne pas être interrogé).
- Le mot de passe sudo est demandé uniquement pour copier le fichier dans `/usr/local/lib/firmware/xdongle/`.

### Vérifier l'installation
```bash
cargo build --release
./target/release/xdongled --probe
```
Affiche : dongle détecté, pilote noyau en place, firmware trouvé, droits d'accès. Ne modifie rien.

### Lancer le service (pour l'instant à la main)
```bash
sudo ./target/release/xdongled        # ajouter -v pour plus de détails
```
- Récupère le dongle (le pilote Wi-Fi du noyau `mt76x2u` est détaché de **ce seul** dongle), charge le firmware Microsoft, initialise la radio.
- Quand c'est prêt, la LED du dongle **clignote 3 s puis s'éteint**, et le message `dongle ready` s'affiche.
- `Ctrl+C` arrête proprement (LED et radio éteintes).
- `sudo` est nécessaire jusqu'à l'étape 06 (règle udev).
- Option `--firmware <fichier>` pour utiliser un autre fichier firmware.

## Désinstallation
*Désinstallation complète à venir.* Pour retirer le firmware :
```bash
sudo rm -r /usr/local/lib/firmware/xdongle
```
Si la règle de repli `mt76x2u` a été installée (voir Dépannage) :
```bash
./scripts/mt76x2u-guard.sh remove
```

## Dépannage
*Section complétée au fil des étapes.*

- **`xdongled --probe` : « Firmware: not found »** : lancer `./scripts/fetch-firmware.sh`.
- **`--probe` : « permission denied » sur `/dev/bus/usb/…`** : normal pour l'instant, le dongle n'est accessible qu'en root. Une règle udev (étape 06) corrigera ça.
- **`fetch-firmware.sh` : « no cab extractor found »** : `sudo apt install cabextract`.
- **`fetch-firmware.sh` : « checksum mismatch »** : fichier corrompu ou modifié côté Microsoft. Relancer ; si ça persiste, ouvrir un ticket.
- **`xdongled` : « permission denied on the dongle device node »** : lancer avec `sudo`.
- **`xdongled` : « timed out waiting for … » ou « did not answer every command »** : débrancher/rebrancher le dongle et relancer. Si ça persiste, le pilote Wi-Fi du noyau reprend sans doute le dongle pendant son redémarrage. Installer la règle de repli (ne vise **que** les dongles Xbox `02e6`/`02fe`, tes autres clés Wi-Fi ne sont pas touchées) :
  ```bash
  ./scripts/mt76x2u-guard.sh install   # demande sudo
  ```
  puis débrancher/rebrancher le dongle et relancer `sudo xdongled`. État : `./scripts/mt76x2u-guard.sh status`. Retour en arrière : `./scripts/mt76x2u-guard.sh remove`.
- **Après l'arrêt de `xdongled`, l'interface `wlx…` réapparaît** : normal, le pilote Wi-Fi du noyau reprend le dongle (sauf si la règle de repli est installée).
- **Le dongle apparaît comme une clé Wi-Fi** (interface `wlx…` dans `ip link`) : c'est normal tant que Xdongle ne tourne pas. Les noyaux récents (pilote `mt76x2u`) prennent le dongle pour une clé Wi-Fi ordinaire. Xdongle le récupérera automatiquement au démarrage, sans toucher à tes autres cartes Wi-Fi.

## Reprendre le développement sur une nouvelle machine
Testé sur Ubuntu 26.04. Devrait fonctionner sur toute distribution basée sur Debian.

1. Installer git et cloner le dépôt :
   ```bash
   sudo apt install -y git
   git clone git@github.com:AdamRse/xdongle.git
   cd xdongle
   ```
2. Lancer le script de préparation (demande le mot de passe sudo) :
   ```bash
   ./scripts/setup-dev.sh
   ```
   Il installe : outils de compilation, `cabextract` (extraction du firmware), `gh` (GitHub en ligne de commande), `evtest`, et Rust dans la version exacte fixée par `rust-toolchain.toml`. Il compile et teste le projet pour vérifier.
3. Ouvrir un nouveau terminal (pour que Rust soit dans le `PATH`), puis se connecter à GitHub :
   ```bash
   gh auth login
   ```
4. Vérifier que tout est prêt :
   ```bash
   cargo test --workspace
   ```
   Résultat attendu : `test result: ok`.
5. Reprendre le travail avec l'agent : lui dire « Tu peux faire l'étape XX » (l'étape suivante est indiquée dans `.docs/STATE.md` et `.docs/ROADMAP.md`).

## Structure du dépôt
- `crates/xdongle-core/` : bibliothèque (protocole, logique), réutilisable dans d'autres logiciels.
- `crates/xdongled/` : le service.
- `scripts/` : scripts de développement et d'installation (`fetch-firmware.sh`, `mt76x2u-guard.sh`, `setup-dev.sh`).
- `.docs/` : documentation pour les agents (workflow, roadmap, spécifications, protocole, état).

## Licence
GPL-2.0-or-later (voir `LICENSE`). S'inspire des projets [xow](https://github.com/medusalix/xow) et [xone](https://github.com/medusalix/xone).
