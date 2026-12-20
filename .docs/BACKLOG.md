# Backlog

Source de travail des agents depuis la fin de `ROADMAP.md` (voir `WORKFLOW.md`). Une tâche = un agent.
Statuts : `À faire` / `En cours` / `Fait`. Priorités : haute / moyenne / basse.
Une tâche traitée → détail dans `HISTORY.md`, résumé court + statut ici.
Nouvelle tâche : `## BXX — titre` (numéro suivant), puis ligne `**Statut** · **Priorité** · **Signalé** (date)`, symptômes, pistes, validation.

---

## B01 — Dongle 02e6 bloqué : boot +65 s, sortie de veille +65 s, écrans noirs

**Statut** : À faire (codé 2026-12-20, **attente validation matérielle**) · **Priorité** : haute · **Signalé** : 2026-12-20 · **Modèle** : 02e6

- Symptômes : dongle absent de `lsusb`, noyau bloqué ~65 s sur `usb 1-7` (descriptor read -110) au boot et à chaque reprise ; débranché → normal.
- Cause probable : puce plantée le 15/12 au démarrage du firmware sur reset à chaud (attente muette de 500 ms, cf. xone), puis martelée par les relances ; seul un débranchement physique la récupère.
- Fait : quiesce + keepalive (xone), `Unresponsive` → sortie 69 sans relance, 2 tentatives, LPM USB coupé (udev), hook systemd-sleep (stop/start). Détail : HISTORY « B01 ».
- Reste : débrancher/rebrancher le dongle, `scripts/sleep-boot-test.sh` puis `--after-reboot` (à chaud + arrêt complet) ; critères : 0 erreur USB, service actif, bureau < 5 s. Puis statut `Fait`, suppression éventuelle du script.
