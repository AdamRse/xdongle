# Xdongle

Driver Linux en espace utilisateur (Rust) pour le **dongle USB sans fil Xbox One** et les manettes Xbox One (puis Series X|S et Elite).
La manette apparaît comme une manette standard, utilisable par les jeux (Steam, SDL…). Aucun module kernel : Xdongle survit aux mises à jour du noyau.

> 🚧 **En développement** : pas encore utilisable dans les jeux. Le dongle s'initialise (étape 02) et sait appairer/connecter une manette (étape 03, à valider sur le matériel) ; le dialogue avec la manette (boutons) arrive à l'étape 04. Voir `.docs/ROADMAP.md`.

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
- Quand c'est prêt, le message `dongle ready` s'affiche ; la LED du dongle est **éteinte** (elle clignote seulement pendant l'appairage, et reste fixe quand une manette est connectée).
- `Ctrl+C` arrête proprement (LED et radio éteintes).
- `sudo` est nécessaire jusqu'à l'étape 06 (règle udev).
- Option `--firmware <fichier>` pour utiliser un autre fichier firmware.
- Option `--no-pair-scan` : pendant l'appairage, le dongle reste sur un seul canal radio (par défaut il en change toutes les 2 s tant qu'aucune manette ne répond).

### Appairer une manette
Le service doit tourner (voir ci-dessus). Dans un **autre** terminal :
```bash
sudo ./target/release/xdongled --pair
```
- Ou appuyer sur le bouton du dongle.
- La LED du dongle clignote pendant 60 s maximum : pendant ce temps, maintenir le petit bouton d'appairage de la manette (sur la tranche, à côté du port USB) jusqu'à ce que son logo Xbox clignote **vite**.
- Une fois appairée : LED du dongle **fixe**, message `controller … connected`. Une manette déjà appairée se reconnecte seule en appuyant sur son bouton Xbox.
- Tant que l'étape 04 n'est pas faite, la manette ne « parle » pas encore aux jeux et son logo peut continuer à clignoter : c'est normal.

### Enregistrer les échanges avec la manette (développement)
```bash
sudo ./target/release/xdongled -v --capture ~/xdongle-capture.txt
```
Écrit dans le fichier ce que la manette envoie (texte). Sert à écrire les tests des étapes suivantes.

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
- **`xdongled --pair` : « xdongled is not running »** : lancer d'abord le service (`sudo ./target/release/xdongled`) dans un autre terminal.
- **`xdongled --pair` : « not allowed to signal the service »** : ajouter `sudo` (le service tourne en root).
- **Appairage : rien ne se passe** : maintenir le bouton d'appairage de la manette jusqu'au clignotement rapide de son logo, manette près du dongle. Relancer `--pair` (60 s max). Essayer aussi le service avec `--no-pair-scan` (le dongle reste sur un seul canal radio pendant l'appairage). Si ça persiste : relancer le service avec `-v` et transmettre les logs.
- **Après l'arrêt de `xdongled`, l'interface `wlx…` réapparaît** : normal, le pilote Wi-Fi du noyau reprend le dongle (sauf si la règle de repli est installée).
- **Le dongle apparaît comme une clé Wi-Fi** (interface `wlx…` dans `ip link`) : c'est normal tant que Xdongle ne tourne pas. Les noyaux récents (pilote `mt76x2u`) prennent le dongle pour une clé Wi-Fi ordinaire. Xdongle le récupérera automatiquement au démarrage, sans toucher à tes autres cartes Wi-Fi.

## Reprendre le développement sur une nouvelle machine
Testé sur Ubuntu 26.04 et Debian 13. Devrait fonctionner sur toute distribution basée sur Debian.
Tout ce qui compte est dans le dépôt GitHub (code + `.docs/`). Ce qui **n'est pas** dans le dépôt et doit être refait sur chaque machine : outils (Rust…), connexion GitHub, firmware Microsoft, règle de repli `mt76x2u` éventuelle.

### 1. Connexion à GitHub (avant de cloner)
Le dépôt est cloné en SSH : il faut une clé SSH reconnue par GitHub. Le plus simple est de passer par `gh`, qui crée et enregistre la clé :
```bash
sudo apt update && sudo apt install -y git gh
gh auth login
```
Répondre : `GitHub.com` → `SSH` → générer une nouvelle clé (`Y`, phrase de passe au choix) → `Login with a web browser`.
Vérifier : `ssh -T git@github.com` → `Hi AdamRse! You've successfully authenticated…`.

Configurer l'auteur des commits (une seule fois par machine) :
```bash
git config --global user.name "AdamRse"
git config --global user.email "<ton e-mail GitHub>"
```

### 2. Récupérer le projet
```bash
mkdir -p ~/dev/projets && cd ~/dev/projets
git clone git@github.com:AdamRse/xdongle.git
cd xdongle
```

### 3. Installer l'environnement
```bash
./scripts/setup-dev.sh        # demande le mot de passe sudo
```
Installe : outils de compilation, `cabextract` (extraction du firmware), `gh`, `evtest`, `joystick`, et Rust dans la version exacte fixée par `rust-toolchain.toml` (1.100.1, avec `rustfmt` et `clippy`). Compile et lance les tests à la fin.

Puis **ouvrir un nouveau terminal** (pour que `cargo` soit dans le `PATH`), ou : `source ~/.cargo/env`.

### 4. Vérifier que tout est vert
Les trois commandes que l'agent lance avant chaque commit :
```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
Résultat attendu : aucune erreur, et `test result: ok` pour chaque bloc de tests.

### 5. Firmware du dongle (dongle branché)
Le firmware n'est jamais dans le dépôt : le récupérer sur la nouvelle machine.
```bash
./scripts/fetch-firmware.sh
cargo build --release
./target/release/xdongled --probe
```
Résultat attendu : dongle détecté, firmware trouvé. « permission denied » sur l'accès USB est normal (sans `sudo`).

### 6. Claude Code
- Installer Claude Code et se connecter (voir la documentation officielle), puis le lancer **depuis le dossier `xdongle`** : `claude`.
- L'agent ne se souvient pas des conversations passées, ni de l'ancienne machine : c'est voulu. Il lit `CLAUDE.md` → `.docs/WORKFLOW.md` → `.docs/STATE.md`, qui contiennent tout l'historique utile.

### 7. Reprendre là où on en est
L'étape en cours et la suite sont toujours indiquées en tête de `.docs/STATE.md` et dans `.docs/ROADMAP.md`.

**État au 2026-12-11 : étape 03 codée ; l'appairage d'une manette ne marche pas encore** (la manette n'est jamais vue). Des diagnostics ont été ajoutés : il faut refaire un essai et transmettre les logs.

1. Mettre à jour et compiler :
   ```bash
   git switch main && git pull
   cargo build --release
   ```
2. **Essai A (réglage par défaut)** — terminal 1 :
   ```bash
   sudo ./target/release/xdongled -v --capture ~/xdongle-capture.txt 2>&1 | tee ~/xdongle-essai-a.txt
   ```
   Attendu : `dongle ready`, LED du dongle éteinte.
3. Terminal 2 : `sudo ./target/release/xdongled --pair`, puis tout de suite maintenir le petit bouton d'appairage de la manette (sur la tranche) jusqu'au clignotement **rapide** du logo. Garder la manette à moins d'un mètre.
4. Pendant que le dongle clignote, dans le terminal 2 (vérifie que le dongle émet bien sa « balise » radio, via la carte Wi-Fi interne du PC) :
   ```bash
   sudo iw dev wlp2s0 scan | grep -i -B2 -A12 "62:45:b4:f2:8d:fc"
   ```
   Attendu : un bloc `BSS 62:45:b4:f2:8d:fc` (avec une fréquence en MHz). Rien du tout = le dongle n'émet pas. (Si `wlp2s0` n'existe pas : `iw dev` donne le nom de la carte.)
5. Attendre la fin des 60 s, puis `Ctrl+C` dans le terminal 1.
6. **Essai B (canal fixe)** : comme les points 2 à 5, mais en lançant le service avec :
   ```bash
   sudo ./target/release/xdongled -v --no-pair-scan --capture ~/xdongle-capture.txt 2>&1 | tee ~/xdongle-essai-b.txt
   ```
7. Envoyer à l'agent : les fichiers `~/xdongle-essai-a.txt` et `~/xdongle-essai-b.txt` (complets, **depuis le début** : les lignes de démarrage comptent), le résultat du point 4 pour chaque essai, et ce qu'ont fait la LED du dongle et le logo de la manette.
   - Si un essai réussit (`controller … connected`) : l'agent passe l'étape 03 en ✅ et garde le bon réglage.
   - Sinon : l'agent analyse les logs avant d'aller plus loin.

Plus tard, pour reprendre n'importe quelle étape : `git switch main && git pull`, puis dire à l'agent « Tu peux faire l'étape XX ».

## Structure du dépôt
- `crates/xdongle-core/` : bibliothèque (USB, puce MT76, Wi-Fi/appairage, protocole), réutilisable dans d'autres logiciels.
- `crates/xdongled/` : le service.
- `scripts/` : scripts de développement et d'installation (`fetch-firmware.sh`, `mt76x2u-guard.sh`, `setup-dev.sh`).
- `.docs/` : documentation pour les agents (workflow, roadmap, spécifications, protocole, état).

## Licence
GPL-2.0-or-later (voir `LICENSE`). S'inspire des projets [xow](https://github.com/medusalix/xow) et [xone](https://github.com/medusalix/xone).
