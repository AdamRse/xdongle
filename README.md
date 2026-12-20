# Xdongle

Driver Linux en espace utilisateur (Rust) pour le **dongle USB sans fil Xbox One** et les manettes Xbox One (puis Series X|S et Elite).
La manette apparaît comme une manette standard, utilisable par les jeux (Steam, SDL…). Aucun module kernel : Xdongle survit aux mises à jour du noyau.

> 🚧 **En développement** : le dongle s'initialise, appaire et connecte une manette Xbox One, qui apparaît comme une manette virtuelle pour les jeux. Le service démarre tout seul au branchement du dongle (après installation du paquet `.deb` ou `./scripts/install.sh`). Vibrations : faites. Series X|S (bouton Partage) et Elite (palettes) : pris en charge mais non testés sur matériel (retours bienvenus). Suivi : `.docs/BACKLOG.md`.

## Fonctionnalités prévues
- Reconnaissance du dongle et appairage des manettes.
- Jusqu'à 8 manettes simultanées.
- Vibrations.
- Manettes Xbox One, Series X|S, Elite.
- Démarrage automatique au branchement du dongle (udev + systemd).

## Matériel
- Dongle testé : **Xbox Wireless Adapter for Windows, modèle 2015** (`045e:02e6`, le « gros » modèle).
- Prévus mais non testés : modèle slim 2017 (`045e:02fe`), adaptateurs intégrés (`045e:02f9`, `045e:091e`). Leurs firmwares sont vérifiés et l'initialisation est la même que pour le 2015 : ils devraient fonctionner.
- **Tu as un de ces dongles ?** Lance `./scripts/dongle-report.sh` (sans sudo, ~5 min, questions o/n) puis joins `outputs/dongle-report.txt` à un ticket GitHub, que ça marche ou non. Les adresses MAC et numéros de série y sont en partie masqués.

Pour connaître ton modèle : `lsusb | grep 045e`.

## Installation
Deux méthodes, au choix (le paquet remplace automatiquement une installation faite par le script).

### Paquet .deb (Debian, Ubuntu et dérivées — recommandé)
Télécharger `xdongle_<version>_amd64.deb` depuis la page *Releases* du dépôt GitHub (ou le construire : `./scripts/build-deb.sh`, résultat dans `target/deb/`), puis :
```bash
sudo apt install ./xdongle_*_amd64.deb
```
- **Installer le paquet vaut acceptation des conditions d'utilisation Microsoft du firmware** (affichées pendant l'installation) : le firmware des 4 modèles de dongle est téléchargé depuis Windows Update dans `/usr/lib/firmware/xdongle` (internet nécessaire).
- Si le téléchargement échoue (pas de réseau) : le paquet s'installe quand même ; relancer plus tard `sudo xdongle-fetch-firmware --all`.
- Installe `/usr/bin/xdongled`, la règle udev, le service systemd et la règle `mt76x2u` dans `/usr/lib/…`, puis démarre le service si le dongle est branché.
- **Mise à jour** : installer le nouveau `.deb` de la même façon (`sudo apt install ./xdongle_*_amd64.deb`) : apt remplace l'ancienne version (service arrêté puis relancé, firmware déjà présent conservé, appairages conservés).
- `.deb` construit en local : version `X.Y.Z+dev.<date>.<commit>` (ex. `0.2.0+dev.20261220.153012.gcf37003`), donc chaque nouveau build met à jour le précédent, et la version publiée suivante les remplace. `./scripts/build-deb.sh --release` : version exacte du `Cargo.toml` (utilisé par GitHub).

### Publier une version (mainteneur)
```bash
./scripts/update.sh          # ou ./scripts/update.sh 0.2.1
```
1. Le script affiche la version actuelle et la dernière publiée, puis demande la nouvelle (`X.Y` ou `X.Y.Z` ; `X.Y` = `X.Y.0`, doit être plus récente).
2. Il met `main` à jour, crée la branche `release/X.Y.Z`, change la version (`Cargo.toml`, `Cargo.lock`), lance format/clippy/tests, commite et pousse la branche (rien n'est poussé si une étape échoue). Il affiche le lien pour ouvrir la pull request.
3. Fusionner la pull request sur GitHub : GitHub construit le `.deb`, crée le tag `vX.Y.Z` et publie la release (marquée « Latest »). Suivi : onglet *Actions*.
4. En local : `git pull`.
- Secours : `git tag vX.Y.Z && git push origin vX.Y.Z` (la version du `Cargo.toml` doit être `X.Y.Z`).

### Script (depuis les sources)
Prérequis : Rust (voir « Reprendre le développement… », étape 3 : `./scripts/setup-dev.sh`), `cabextract` et `curl` pour le firmware.

Dongle **branché**, dans le dossier du dépôt, en utilisateur normal (le mot de passe sudo est demandé quand il faut) :
```bash
./scripts/install.sh
```
Ce que fait le script :
1. compile `xdongled` ;
2. télécharge le firmware Microsoft s'il manque (affiche les conditions d'utilisation et demande ton accord ; `--accept-license` pour ne pas être interrogé ; `--pid 02e6` si le dongle n'est pas branché) ;
3. installe le programme (`/usr/local/bin/xdongled`), la règle udev (`/etc/udev/rules.d/70-xdongle.rules`) et le service systemd (`/etc/systemd/system/xdongled.service`) ;
4. écarte le pilote Wi-Fi du noyau `mt76x2u` **pour les seuls dongles Xbox** (`/etc/modprobe.d/xdongle-mt76x2u.conf`, tes autres clés Wi-Fi ne sont pas touchées) ;
5. démarre le service si le dongle est branché.

Ensuite, plus rien à lancer : le service démarre au branchement du dongle (et au démarrage du PC s'il est branché), s'arrête au débranchement, et se relance seul après une mise en veille ou un plantage.
- Mise à jour : `git pull` puis relancer `./scripts/install.sh`.
- Vérifier : `xdongled --probe` (installation, service, dongle, firmware ; ne modifie rien).
- Journaux : `journalctl -u xdongled -f`. État : `systemctl status xdongled`.
- Quand c'est prêt, la LED du dongle est **éteinte** (elle clignote pendant l'appairage, reste fixe quand une manette est connectée).
- Sécurité : le service tourne en root mais **bridé** par systemd (aucun privilège particulier, pas de réseau, système en lecture seule, accès limité aux périphériques USB et à `/dev/uinput`).

### Appairer une manette
```bash
xdongled --pair
```
- Pas besoin de `sudo`. Ou appuyer sur le bouton du dongle.
- La LED du dongle clignote pendant 60 s maximum : pendant ce temps, maintenir le petit bouton d'appairage de la manette (sur la tranche, à côté du port USB) jusqu'à ce que son logo Xbox clignote **vite**.
- Une fois appairée : LED du dongle **fixe**. Une manette déjà appairée se reconnecte seule en appuyant sur son bouton Xbox.

### Utiliser la manette dans les jeux
- Une fois connectée (logo Xbox fixe), la manette apparaît comme une manette Xbox ordinaire (`Microsoft Xbox One S Controller`, etc.) : Steam et les jeux SDL la reconnaissent directement.
- Elle disparaît quand on l'éteint (bouton Xbox maintenu ~6 s) ou quand le service s'arrête (les manettes sont alors éteintes).
- Après une mise en veille du PC : le dongle est réinitialisé tout seul (quelques secondes), rallumer la manette avec son bouton Xbox.
- Vérifier ce qu'elle envoie : `sudo evtest` puis choisir la ligne « Microsoft Xbox … ».
- Zone morte des sticks : laissée aux jeux (réglable dans Steam), comme les pilotes officiels.
- Manettes Series X|S : le bouton Partage envoie `KEY_RECORD`. Manettes Elite / Elite Series 2 : les 4 palettes arrière envoient `BTN_GRIPL`, `BTN_GRIPR`, `BTN_GRIPL2`, `BTN_GRIPR2` (codes du noyau ≥ 6.17, comme xpad et xone ; logiciels anciens : peuvent les ignorer). Elite Series 2 « Core » : palettes non gérées (comme xone). Non testé sur matériel.
- Vibrations : les deux moteurs principaux (gauche fort, droit léger) répondent aux jeux. Les moteurs des gâchettes ne sont pas utilisés (comme xone et le pilote du noyau).
- Désactiver les vibrations : `sudo systemctl edit xdongled`, ajouter
  ```ini
  [Service]
  ExecStart=
  ExecStart=/usr/local/bin/xdongled --no-rumble
  ```
  puis `sudo systemctl restart xdongled` (pour annuler : `sudo systemctl revert xdongled`).

### Lancer à la main (développement)
```bash
sudo systemctl stop xdongled           # si le service est installé
cargo build --release
sudo ./target/release/xdongled -v      # Ctrl+C arrête proprement
```
- Option `--firmware <fichier>` pour utiliser un autre fichier firmware.
- Option `--no-pair-scan` : pendant l'appairage, le dongle reste sur un seul canal radio (par défaut il en change toutes les 2 s tant qu'aucune manette ne répond).
- Les scripts `uinput-test.sh` et `gip-test.sh` lancent le service à la main : arrêter d'abord le service installé (`sudo systemctl stop xdongled`).

### Enregistrer les échanges avec la manette (développement)
```bash
sudo systemctl stop xdongled
sudo ./target/release/xdongled -v --capture ~/xdongle-capture.txt
```
Écrit dans le fichier ce que la manette envoie (texte). Sert à écrire les tests des étapes suivantes.

## Désinstallation
Paquet :
```bash
sudo apt remove xdongle    # garde le firmware (/usr/lib/firmware/xdongle)
sudo apt purge xdongle     # retire aussi le firmware
```
Script :
```bash
./scripts/uninstall.sh            # garde le firmware
./scripts/uninstall.sh --purge    # retire aussi le firmware
```
Arrête le service (manettes et dongle éteints proprement), retire le programme, la règle udev, le service systemd et la règle `mt76x2u` (`--keep-guard` pour la garder). Après débranchement/rebranchement, le dongle redevient une clé Wi-Fi ordinaire.

## Dépannage
*Section complétée au fil des étapes.*

- **`xdongled --probe` : « Firmware: not found »** : `sudo xdongle-fetch-firmware --all` (paquet) ou `./scripts/fetch-firmware.sh` (script).
- **`apt install` : « firmware download failed »** : pas d'accès à Windows Update pendant l'installation ; relancer `sudo xdongle-fetch-firmware --all` une fois en ligne, puis débrancher/rebrancher le dongle.
- **`--probe` : « Service partly installed »** : fichiers manquants ; paquet : `sudo apt install --reinstall xdongle`, script : `./scripts/install.sh`.
- **« not the firmware published for this dongle »** (`--probe` ou journaux) : le fichier firmware trouvé est celui d'un autre modèle de dongle (ex. fichier de xow). Ça peut marcher ; sinon `sudo xdongle-fetch-firmware --all` (paquet) ou `./scripts/fetch-firmware.sh`.
- **Dongle autre que le 2015 qui ne marche pas** : `./scripts/dongle-report.sh` et joindre `outputs/dongle-report.txt` à un ticket.
- **`--probe` : « Access … root only » (WARN)** : normal, seul le service (root) accède au dongle. En `FAIL` (service non installé) : `./scripts/install.sh`.
- **Le service ne démarre pas au branchement** : `systemctl status xdongled` et `journalctl -u xdongled -b`. Code de sortie 69 = pas de dongle ou pas de firmware (pas de relance automatique : corriger puis rebrancher). Relancer `./scripts/install.sh` en cas de doute.
- **Démarrage ou sortie de veille très lents (~1 min, écrans noirs) avec le dongle branché, dongle absent de `lsusb`** : le dongle est bloqué et le noyau s'épuise à le reconnaître. Les ports USB restent alimentés PC éteint ou en veille, donc seul un **débranchement du dongle (10 s)** le débloque (ou couper la prise du PC 30 s). Ensuite : `./scripts/sleep-boot-test.sh` vérifie veille et redémarrages. Depuis B01, le service s'arrête (code 69, « unplug the dongle for 10 s ») au lieu d'insister quand le dongle ne répond plus.
- **Veille** : le service est arrêté proprement avant la veille (manettes éteintes) puis relancé ~2 s après le réveil (`/usr/lib/systemd/system-sleep/xdongle`). Rappuyer sur le bouton Xbox de la manette au réveil.
- **Après une mise en veille, la manette ne se reconnecte pas** : attendre ~10 s puis appuyer sur son bouton Xbox ; sinon débrancher/rebrancher le dongle. Transmettre `journalctl -u xdongled -b`.
- **`fetch-firmware.sh` : « no cab extractor found »** : `sudo apt install cabextract`.
- **`fetch-firmware.sh` : « checksum mismatch »** : fichier corrompu ou modifié côté Microsoft. Relancer ; si ça persiste, ouvrir un ticket.
- **`xdongled` : « permission denied on the dongle device node »** (lancement à la main) : lancer avec `sudo`.
- **`xdongled` : « Device or resource busy »** (lancement à la main) : le service installé tient déjà le dongle : `sudo systemctl stop xdongled`.
- **`xdongled` : « timed out waiting for … » ou « did not answer every command »** : débrancher/rebrancher le dongle et relancer. Si ça persiste, le pilote Wi-Fi du noyau reprend sans doute le dongle pendant son redémarrage. Installer la règle de repli (ne vise **que** les dongles Xbox `02e6`/`02fe`, tes autres clés Wi-Fi ne sont pas touchées) :
  ```bash
  ./scripts/mt76x2u-guard.sh install   # demande sudo
  ```
  puis débrancher/rebrancher le dongle (`install.sh` l'installe d'office). État : `./scripts/mt76x2u-guard.sh status`. Retour en arrière : `./scripts/mt76x2u-guard.sh remove`.
- **`xdongled --pair` : « xdongled is not running »** : brancher le dongle (service installé) ou lancer le service à la main.
- **`xdongled --pair` : « not allowed to signal the service »** : service lancé à la main sans socket de contrôle : ajouter `sudo`.
- **« cannot create the gamepad »** dans les journaux : `/dev/uinput` inaccessible. Vérifier que le module est chargé (`ls /dev/uinput`, sinon `sudo modprobe uinput`).
- **Manette connectée mais absente des jeux** : vérifier qu'elle apparaît dans `sudo evtest`. Si oui, relancer le jeu ou Steam après avoir connecté la manette. Le diagnostic complet : `./scripts/uinput-test.sh`.
- **Retard ressenti sur la manette** : à l'arrêt du service, le journal donne le délai ajouté par Xdongle (`journalctl -u xdongled -b | grep latency`) : moyenne attendue bien sous 1 ms. Avec `-v`, le résumé est aussi écrit toutes les 5 minutes. Mesure complète (CPU au repos, latence) : `./scripts/perf-test.sh`.
- **Pas de vibration** : vérifier que le jeu les active et que le service ne tourne pas avec `--no-rumble` (`systemctl cat xdongled`). Test seul : `./scripts/rumble-test.sh`. Journaux détaillés (une ligne par ordre de vibration) : service lancé avec `-v`.
- **Un stick fait dériver le personnage** : augmenter la zone morte dans le jeu ou dans Steam (Paramètres > Manette).
- **Appairage : rien ne se passe** : maintenir le bouton d'appairage de la manette jusqu'au clignotement rapide de son logo, manette près du dongle. Relancer `--pair` (60 s max). Essayer aussi le service avec `--no-pair-scan` (le dongle reste sur un seul canal radio pendant l'appairage). Si ça persiste : relancer le service avec `-v` et transmettre les logs.
- **Après l'arrêt de `xdongled`, l'interface `wlx…` réapparaît** : normal si la règle `mt76x2u` n'est pas installée (`install.sh` l'installe).
- **Le dongle apparaît comme une clé Wi-Fi** (interface `wlx…` dans `ip link`) : c'est normal tant que Xdongle ne tourne pas. Les noyaux récents (pilote `mt76x2u`) prennent le dongle pour une clé Wi-Fi ordinaire. Xdongle le récupérera automatiquement au démarrage, sans toucher à tes autres cartes Wi-Fi.

## Reprendre le développement sur une nouvelle machine
Testé sur Ubuntu 26.04 et Debian 13. Devrait fonctionner sur toute distribution basée sur Debian.
Tout ce qui compte est dans le dépôt GitHub (code + `.docs/`). Ce qui **n'est pas** dans le dépôt et doit être refait sur chaque machine : outils (Rust…), connexion GitHub, firmware Microsoft, installation du service (`./scripts/install.sh`, qui récupère aussi le firmware et pose la règle `mt76x2u`).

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

### 5. Firmware et service (dongle branché)
Le firmware n'est jamais dans le dépôt : `install.sh` (ou le paquet `.deb`) le récupère sur la nouvelle machine. Pour développer, préférer `install.sh` (installe la version en cours des sources ; les scripts de diagnostic l'utilisent).
```bash
./scripts/install.sh
xdongled --probe
```
Résultat attendu : service installé et en marche, dongle détecté, firmware trouvé.

### 6. Claude Code
- Installer Claude Code et se connecter (voir la documentation officielle), puis le lancer **depuis le dossier `xdongle`** : `claude`.
- L'agent ne se souvient pas des conversations passées, ni de l'ancienne machine : c'est voulu. Il lit `CLAUDE.md` → `.docs/WORKFLOW.md` → `.docs/STATE.md`, qui contiennent tout l'historique utile.

### 7. Reprendre là où on en est
L'état est indiqué en tête de `.docs/STATE.md`. La feuille de route (`.docs/ROADMAP.md`) est terminée : le travail se fait désormais tâche par tâche depuis `.docs/BACKLOG.md` (bugs, améliorations).

**État au 2026-12-20 : feuille de route terminée** (paquet `.deb` testé sur matériel ; release v0.1.0 publiée par tag ; publication par PR `release/*` pas encore essayée). Series X|S / Elite et autres dongles : codés, non testés faute de matériel. Suite : tâches de `.docs/BACKLOG.md`.

Diagnostics (sans `sudo` : le script compile puis demande le mot de passe ; consignes affichées, réponses `o`/`n`, résultats dans `outputs/`) :
- `./scripts/deb-test.sh` (≈ 5 min) : construit et installe le paquet `.deb` (remplace l'installation par script), vérifie firmware/service/manette, puis `apt remove` et `apt purge`, et te laisse choisir l'état final (paquet, script ou rien).
- `./scripts/dongle-report.sh` (≈ 3 à 5 min) : rapport complet sur le dongle (USB, firmware, init, manette, boutons) dans `outputs/dongle-report.txt`. Aussi utilisé pour les retours sur les dongles non testés.
- `./scripts/model-test.sh` (≈ 3 min) : non-régression avec une manette One S (création de la manette virtuelle après identification, boutons, extinction/rallumage, aucun bouton Partage/palette fantôme).
- `./scripts/rumble-test.sh` (≈ 3 min) : installe la version en cours, fait vibrer la manette avec `fftest` (paquet `joystick`, installé si besoin), test en jeu facultatif.
- `./scripts/perf-test.sh` (≈ 4 min) : installe la version en cours, mesure le CPU du service au repos puis en utilisation, et la latence ajoutée.
- `./scripts/sleep-boot-test.sh` (≈ 5 min, puis `--after-reboot` après un redémarrage et après un arrêt complet) : installe le paquet, 3 cycles de veille/réveil automatiques, temps de démarrage et erreurs USB (dongle bloqué, B01).
- `./scripts/service-test.sh` (≈ 10 min ; `--warm` ≈ 5 min : veille, plantage, arrêt) : installation, branchement/débranchement, appairage sans sudo, veille, plantage simulé, arrêt propre.
- `./scripts/uinput-test.sh` (≈ 5 min) : manette virtuelle (création, boutons, sticks, gâchettes, suppression, test en jeu facultatif). Installe `evtest` si besoin.
- `./scripts/gip-test.sh` (≈ 5 min) : dialogue avec la manette (connexion, boutons dans les journaux, appairage).

Pour lancer une tâche : `git switch main && git pull`, puis dire à l'agent « Tu peux faire une tâche du backlog » (il prend la plus prioritaire) ou « Tu peux faire la tâche BXX ». Un agent (une conversation) par tâche.

## Structure du dépôt
- `crates/xdongle-core/` : bibliothèque (USB, puce MT76, Wi-Fi/appairage, protocole), réutilisable dans d'autres logiciels.
- `crates/xdongled/` : le service.
- `scripts/` : installation (`install.sh`, `uninstall.sh`, `fetch-firmware.sh`, `mt76x2u-guard.sh`), paquet (`build-deb.sh`), publication (`update.sh`), développement (`setup-dev.sh`), essais matériels (`gip-test.sh`, `uinput-test.sh`, `service-test.sh`, `perf-test.sh`, `rumble-test.sh`, `model-test.sh`, `dongle-report.sh`, `deb-test.sh`, `sleep-boot-test.sh` : étapes 04 à 11, B01).
- `dist/` : règle udev et service systemd (installés par `install.sh`, adaptés à `/usr` dans le paquet).
- `packaging/deb/` : scripts du paquet Debian (`preinst`, `postinst`, `prerm`, `postrm`), `control.in`, `copyright`.
- `.github/workflows/` : CI (`ci.yml`) et publication du `.deb` à la fusion d'une PR `release/*` ou sur tag `v*` (`release.yml`).
- `.docs/` : documentation pour les agents (workflow, backlog, roadmap archivée, spécifications, protocole, état, historique).
- `.claude/agents/` : sous-agents de Claude Code (`ref-reader` : lit le code de référence xone/xow et n'en rapporte qu'une synthèse, pour économiser des tokens).

## Licence
GPL-2.0-or-later (voir `LICENSE`). S'inspire des projets [xow](https://github.com/medusalix/xow) et [xone](https://github.com/medusalix/xone).
