# Backlog

Source de travail des agents depuis la fin de `ROADMAP.md` (voir `WORKFLOW.md`). Une tâche = un agent.
Statuts : `À faire` / `En cours` / `Fait`. Priorités : haute / moyenne / basse.
Une tâche traitée → détail dans `HISTORY.md`, résumé court + statut ici.
Nouvelle tâche : `## BXX — titre` (numéro suivant), puis ligne `**Statut** · **Priorité** · **Signalé** (date)`, symptômes, pistes, validation.

---

## B02 — Mise à jour du paquet et publication des versions

**Statut** : Fait (2026-12-20 ; 1ʳᵉ publication par PR à surveiller) · **Priorité** : haute · **Signalé** : 2026-12-20

- Demande : un `.deb` plus récent met à jour le driver installé ; script de montée de version → PR fusionnée = release GitHub avec le `.deb`.
- Fait : builds locaux `X.Y.Z+dev.<date>.g<commit>` (`--release` : version exacte) ; `postinst` signale la mise à jour ; `scripts/update.sh` (demande X.Y/X.Y.Z, vérifs, push `release/X.Y.Z`) ; `release.yml` : PR `release/*` fusionnée → tag + release Latest. Détail : HISTORY « B02 ».

## B01 — Dongle 02e6 bloqué : boot +65 s, sortie de veille +65 s, écrans noirs

**Statut** : Fait (validé sur matériel 2026-12-20) · **Priorité** : haute · **Signalé** : 2026-12-20 · **Modèle** : 02e6

- Symptômes : dongle absent de `lsusb`, noyau bloqué ~65 s sur `usb 1-7` (descriptor read -110) au boot et à chaque reprise ; débranché → normal.
- Cause probable : puce plantée le 15/12 au démarrage du firmware sur reset à chaud (attente muette de 500 ms, cf. xone), puis martelée par les relances ; seul un débranchement physique la récupère.
- Fait : quiesce + keepalive (xone), `Unresponsive` → sortie 69 sans relance, 2 tentatives, LPM USB coupé (udev), hook systemd-sleep (stop/start). Détail : HISTORY « B01 ».
- Validation : 3 veilles + redémarrage à chaud + arrêt complet : 0 erreur USB, noyau 6,4 s (au lieu de 72 s), bureau rapide, manette reconnectée. Test de non-régression : `scripts/sleep-boot-test.sh`.
