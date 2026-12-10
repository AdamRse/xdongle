# Workflow obligatoire

Déclencheur : « Tu peux faire l'étape XX ».
Rappel : une étape = un agent. Aucun accès aux conversations passées → seuls les fichiers du dépôt font foi.

## Contexte utilisateur
- Langue avec l'utilisateur, formulaires, `README.md` : **français**.
- Code, commentaires, messages de commit : **anglais**.
- `.docs/` : français, style télégraphique (points courts, pas de prose).
- L'utilisateur ne connaît pas Rust : questions sur les grandes lignes uniquement, jamais sur des détails d'implémentation.

## Étapes
1. **Lecture** : `CLAUDE.md`, `.docs/STATE.md` (en premier), puis `ROADMAP.md`, `SPECS.md`, `PROTOCOL.md` selon besoin.
2. **Analyse** : étudier le code existant. Plan provisoire en lots (1 lot = 1 fonctionnalité = 1 commit ; sous-lots 1.1, 1.2… si trop long). Ne pas l'écrire formellement.
3. **Formulaire** : questions à choix multiples (outil dédié). Pour chaque question : option recommandée en premier (suffixe « (Recommandé) »), explication vulgarisée des conséquences de chaque option.
4. **Plan final** : écrire le plan intégrant les réponses. En tête :
   - `⚠️ ACTION REQUISE` + liste (commande sudo, branchement, appairage, test en jeu…) avec le lot concerné ;
   - ou `✅ AUCUNE ACTION REQUISE`.
   Enchaîner sans attendre.
5. **Branche** : `git switch main && git pull` puis `git switch -c dev/etape-XX` (XX sur 2 chiffres).
6. **Développement par lot** : coder puis tester avant le lot suivant :
   - `cargo fmt --all --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - matériel requis → données simulées (trames capturées, mocks de traits).
   - commit seulement si tout passe.
7. **Interruptions** : uniquement pour question critique ou action matérielle de l'utilisateur. Sinon, étape entière d'une traite.
8. **Validation matérielle** : l'agent n'a pas le dongle. Fournir une checklist courte : commande à copier-coller → résultat attendu.
9. **Documentation** :
   - `STATE.md` : réécrire (décisions, état du code, pièges, points en suspens pour l'étape suivante).
   - `ROADMAP.md` : statuts ; affiner les étapes suivantes si nécessaire.
   - `SPECS.md` / `PROTOCOL.md` : si changement.
   - `README.md` (français) : installation, désinstallation, dépannage, reprise du projet sur une nouvelle machine.
10. **Livraison** (push direct sur `main` autorisé, avec précautions) :
    - `git push -u origin dev/etape-XX` (trace de la branche).
    - `git switch main && git pull --ff-only` ; si `main` a bougé : `git rebase main` sur la branche, relancer fmt/clippy/test.
    - `git merge --no-ff dev/etape-XX` puis relancer fmt/clippy/test sur `main`.
    - `git push origin main` seulement si tout est vert.
    - Interdits : `push --force`, réécriture de l'historique de `main`, push avec tests rouges ou conflits non résolus.
    - Message final à l'utilisateur : résumé (lots, tests) + checklist matérielle.

## Règles permanentes
- Firmware Microsoft : **jamais commité**. Récupéré par script uniquement.
- Pas de `unwrap()` / `expect()` hors tests (lint clippy en erreur).
- Pas d'allocation dans la boucle de lecture des entrées.
- Ne pas copier de code incompatible avec GPL-2.0-or-later. Code inspiré de xow/xone : citer la source en commentaire.
