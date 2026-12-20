# Workflow obligatoire

Roadmap terminée (`ROADMAP.md` = archive, ne plus la suivre). Travail piloté par `.docs/BACKLOG.md`.

Déclencheurs :
- « Tu peux faire la tâche BXX » → tâche BXX.
- « Tu peux faire une tâche du backlog » → première tâche `À faire` de priorité la plus haute (à priorité égale : la plus ancienne). Annoncer la tâche choisie avant de commencer.

Rappel : **une tâche = un agent**. Une seule tâche par agent ; ne jamais enchaîner sur une autre tâche du backlog. Aucun accès aux conversations passées → seuls les fichiers du dépôt font foi.

## Contexte utilisateur
- Langue avec l'utilisateur, formulaires, `README.md` : **français**.
- Code, commentaires, messages de commit : **anglais**.
- `.docs/` : français, style télégraphique (points courts, pas de prose).
- L'utilisateur ne connaît pas Rust : questions sur les grandes lignes uniquement, jamais sur des détails d'implémentation.

## Étapes
1. **Lecture** : `CLAUDE.md`, `.docs/STATE.md` (en premier), puis `.docs/BACKLOG.md` (sommaire `grep -n '^## '`, puis la section de la tâche seulement). Passer son statut à `En cours` (commit avec la branche). `ROADMAP.md` : jamais par défaut. `SPECS.md` / `PROTOCOL.md` : sommaire (`grep -n '^#'`) puis sections utiles seulement. `HISTORY.md` : jamais par défaut.
2. **Analyse** : étudier le code existant (voir « Économie de contexte »). Plan provisoire en lots (1 lot = 1 fonctionnalité = 1 commit ; sous-lots 1.1, 1.2… si trop long). Ne pas l'écrire formellement.
3. **Formulaire** : questions à choix multiples (outil dédié). Pour chaque question : option recommandée en premier (suffixe « (Recommandé) »), explication vulgarisée des conséquences de chaque option.
4. **Plan final** : écrire le plan intégrant les réponses. En tête :
   - `⚠️ ACTION REQUISE` + liste (commande sudo, branchement, appairage, test en jeu…) avec le lot concerné ;
   - ou `✅ AUCUNE ACTION REQUISE`.
   Enchaîner sans attendre.
5. **Branche** : `git switch main && git pull` puis `git switch -c dev/BXX` (identifiant de la tâche, ex. `dev/B01`).
6. **Développement par lot** : coder puis tester avant le lot suivant :
   - `cargo fmt --all` puis `cargo fmt --all --check`
   - `cargo clippy -q --workspace --all-targets --message-format short -- -D warnings 2>&1 | tail -40`
   - `cargo test -q --workspace 2>&1 | grep -E 'test result|FAILED|panicked|error' | head -40` (détail d'un échec : relancer le seul test concerné)
   - matériel requis → données simulées (trames capturées, mocks de traits).
   - commit seulement si tout passe.
7. **Interruptions** : uniquement pour question critique ou action matérielle de l'utilisateur. Sinon, tâche entière d'une traite.
   - Problème nouveau découvert en cours de route (bug, amélioration hors périmètre) : **ne pas le traiter**, l'ajouter à `BACKLOG.md` comme nouvelle tâche (`BXX` suivant, statut `À faire`, priorité, date, symptômes, pistes).
8. **Validation matérielle** : l'agent n'a pas le dongle. Appliquer « Tests matériels » ci-dessous.
9. **Documentation** :
   - `STATE.md` : réécrire, **≤ 5 000 caractères** (état, décisions en vigueur, pièges, points en suspens). Récits d'essais, décisions closes, détails dépassés → déplacés en tête de `HISTORY.md` (section datée), pas supprimés.
   - `BACKLOG.md` : statut de la tâche → `Fait` (ou `À faire` + raison si bloquée/en attente de validation matérielle) ; section de la tâche résumée en quelques lignes, le détail (analyse, essais) déplacé dans `HISTORY.md` (section datée « BXX — titre »).
   - `SPECS.md` / `PROTOCOL.md` : si changement.
   - `README.md` (français) : installation, désinstallation, dépannage, reprise du projet sur une nouvelle machine.
10. **Livraison** (push direct sur `main` autorisé, avec précautions) :
    - `git push -u origin dev/BXX` (trace de la branche).
    - `git switch main && git pull --ff-only` ; si `main` a bougé : `git rebase main` sur la branche, relancer fmt/clippy/test.
    - `git merge --no-ff dev/BXX` puis relancer fmt/clippy/test sur `main`.
    - `git push origin main` seulement si tout est vert.
    - Interdits : `push --force`, réécriture de l'historique de `main`, push avec tests rouges ou conflits non résolus.
    - Avant le commit final : nettoyage des scripts de test et de `outputs/` (voir « Tests matériels »).
    - Message final à l'utilisateur : résumé (lots, tests) + protocole matériel.

## Tests matériels
But : minimum de commandes à taper et de retour à rédiger pour l'utilisateur.
- **Un script par protocole** (`scripts/<sujet>-test.sh`) qui enchaîne toutes les commandes (build, sudo, captures, logs). Idéalement une seule commande à lancer.
- **Consignes en français** affichées par le script, étape par étape : quoi faire sur le matériel (brancher, appuyer, attendre…), quoi observer, et attente de confirmation (`read`) avant de continuer. Code et commentaires du script : anglais.
- **Retour de l'utilisateur** : le script le collecte lui-même (questions fermées : o/n, choix numérotés) et l'écrit dans `outputs/`. Pas de texte libre à rédiger sauf si indispensable.
- **Sorties console** : redirigées par le script dans `outputs/` (dossier dédié, ignoré par git), un fichier par essai, nom explicite + résumé court (`outputs/summary.txt`). L'agent les lit selon « Économie de contexte ».
- **Protocole dans le message à l'utilisateur** : court, numéroté : commande à copier-coller → ce qui va se passer → quoi dire à l'agent ensuite (ex. « résultats dans outputs »).
- **Fin de tâche, avant le commit final** :
  - scripts de test : supprimés s'ils ne servent plus pour la suite ; sinon conservés et cités dans `README.md`.
  - `outputs/` : **toujours vidé**. Avant, reporter uniquement les informations utiles pour la suite dans la doc agents : `PROTOCOL.md` (faits protocole/matériel), `STATE.md` (pièges, points en suspens) ou un nouveau fichier `.docs/` si rien ne convient. Rien à reporter si rien d'utile.

## Économie de contexte
Tout ce qui est lu reste dans le contexte jusqu'à la fin de la tâche et est relu à chaque tour : lire peu, lire ciblé.
- Code Rust du dépôt : survol d'abord (`grep -n 'pub fn\|pub struct\|pub enum\|impl \|^mod \|^pub mod '`), puis plages de lignes (`sed -n a,bp`, ≤ 150 lignes). Pas de `cat` de plusieurs fichiers. Tests (`<module>/tests.rs`) lus seulement pour les modifier.
- Ne pas relire un fichier qu'on vient d'écrire ou de modifier.
- Code externe (xone, xow, noyau, sources de crates dans `~/.cargo/registry`) : **toujours via le sous-agent `ref-reader`** (`.claude/agents/ref-reader.md`), une question précise par appel, plusieurs appels en parallèle si indépendants. Jamais de lecture de ces fichiers dans la session principale. Résultat durable → `PROTOCOL.md` (pour ne plus avoir à le rechercher).
- Sorties de commandes : toujours bornées (`| tail -40`, `| head`, `grep`). `-q` pour cargo, `--no-pager` pour git/journalctl, `git diff --stat` avant tout `git diff`.
- Ne jamais chercher dans `target/` ni `outputs/` sans filtre (`grep -r` → `--exclude-dir=target`).
- Fichiers de l'utilisateur (`outputs/`, logs) : `wc -l` puis `grep`/`tail` ciblés.
- Nouveau module Rust : tests de plus de ~40 lignes dans `<module>/tests.rs` (`#[cfg(test)] mod tests;`).

## Règles permanentes
- Firmware Microsoft : **jamais commité**. Récupéré par script uniquement.
- Pas de `unwrap()` / `expect()` hors tests (lint clippy en erreur).
- Pas d'allocation dans la boucle de lecture des entrées.
- Ne pas copier de code incompatible avec GPL-2.0-or-later. Code inspiré de xow/xone : citer la source en commentaire.
