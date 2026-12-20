# Backlog

Source de travail des agents depuis la fin de `ROADMAP.md` (voir `WORKFLOW.md`). Une tâche = un agent.
Statuts : `À faire` / `En cours` / `Fait`. Priorités : haute / moyenne / basse.
Une tâche traitée → détail dans `HISTORY.md`, résumé court + statut ici.
Nouvelle tâche : `## BXX — titre` (numéro suivant), puis ligne `**Statut** · **Priorité** · **Signalé** (date)`, symptômes, pistes, validation.

---

## B01 — Dongle 02e6 bloqué : boot +65 s, sortie de veille +65 s, écrans noirs

**Statut** : En cours · **Priorité** : haute · **Signalé** : 2026-12-20 · **Modèle** : 02e6 (port `1-7`, `Bus 001`)

### Symptômes (poste de dev, Ubuntu/Kubuntu 26.10, noyau 7.3.0-15, KDE Wayland, NVIDIA 620 open)
- Démarrage : 1 min 51 s au total dont **1 min 12 s « kernel »** (`systemd-analyze`). Normal attendu : ~40 s.
- 3 écrans (NVIDIA) **noirs** jusqu'au bureau : `nvidia-drm` ne s'initialise qu'à ~76 s, après le blocage USB.
- Sortie de veille (S3 `deep`) : bureau affiché **~65 s** après `PM: suspend exit`.
- **Dongle débranché → sortie de veille normale** (confirmé par l'utilisateur le 2026-12-20).
- Dongle absent de `lsusb` : n'est plus énuméré du tout → `xdongled` jamais lancé (0 ligne de journal depuis le 16/12).

### Traces noyau (boot du 2026-12-20, horodatage noyau réel)
- `usb 1-7: device descriptor read/64, error -110` : 9,99 s → 47,4 s (4 essais, ~16 s chacun).
- `xhci_hcd 0000:00:14.0: Timeout while waiting for setup device command` + `usb 1-7: device not accepting address 6/7, error -62` : 53 s → 70,3 s.
- Démarrage du reste (NVIDIA, réseau) : à partir de ~73 s.
- Veille 2026-12-19 16:00:59 (`suspend exit`) → mêmes tentatives sur `1-7` (n° 12 → 15) jusqu'à 16:02:04 → `kwin_core: Applying output configuration failed!` puis bureau. Idem à 16:29:54.
- Extraction : `journalctl -b -k -o json` + `_SOURCE_MONOTONIC_TIMESTAMP` (`dmesg` refusé sans root ; `-o short-monotonic` trompeur : tout le noyau horodaté ~73 s à la lecture par journald).

### Chronologie (par boot)
| Boot | Période | Noyau | Erreurs `1-7` | `xdongled` |
|---|---|---|---|---|
| -5 | 13/12 → 15/12 00:42 | 7.3.0-15 | 0 | OK 7 h 21, veilles/reprises OK, arrêt propre 00:41 (`dongle stopped`) |
| -4 | 15/12 19:10 → 23:27 | 7.3.0-15 | 0 | **Échec** : voir ci-dessous, `start-limit-hit` |
| -3 → 0 | 16/12 → 20/12 | 7.3.0-15 | 6 à 18 par boot | jamais lancé (dongle non énuméré) |

Boot -4 (15/12 19:10), extrait `journalctl -u xdongled` :
- `a firmware is already running: resetting it` → **le firmware a survécu à l'arrêt du PC** (alimentation USB de veille maintenue).
- `dongle dropped off the bus while starting the firmware: reopening`
- puis `dongle initialisation failed (USB transfer timed out)` ×N → 5 redémarrages → `start-limit-hit`.
- Depuis le boot suivant : plus aucune énumération (`descriptor read -110`).

### Analyse
- **Pas une régression noyau** : 7.3.0-15 déjà actif les boots -5 et -4 sans erreur USB. Pas de mise à jour système pertinente le 15/12 (seulement dpkg, sudo, addr).
- **Hypothèse principale** : le dongle reste dans un état bloqué (MCU/firmware mt76 en RAM, alimenté en continu par l'USB de veille de la carte mère) :
  1. arrêt du 15/12 00:41 : `dongle.shutdown()` laisse le firmware actif (pas de coupure d'alimentation réelle) ;
  2. démarrage suivant : chemin « firmware déjà actif → reset » (`mt76::boot`) → le dongle quitte le bus puis ne répond plus correctement ;
  3. les redémarrages en boucle du service (5 × reset/upload) l'enfoncent dans un état où il ne répond même plus à l'énumération USB (descripteur), état qui persiste d'un boot et d'une veille à l'autre tant que l'alimentation n'est pas coupée.
- Conséquence système : l'énumération ratée sur le hub racine xHCI retarde le reste du démarrage (~65 s) et la reprise de veille (KWin attend la fin des tentatives).
- Hypothèses alternatives à écarter : dongle défaillant (matériel), port/hub USB. Test : coupure complète d'alimentation (PC débranché ~30 s) puis rebranchement → si énuméré et `xdongled` OK → hypothèse principale confirmée.

### Pistes de correction
- `mt76::boot` (chemin « firmware already running ») : vérifier la séquence de reset vs xone/xow (via `ref-reader`) ; reset plus doux ou attente de ré-énumération avant tout transfert ; ne pas enchaîner d'upload si le dongle vient de quitter le bus.
- `service` : limiter les essais (`init attempts` + `Restart=on-failure` + `StartLimitBurst=5`) ; après échec du reset, abandonner proprement (code 69 ?) plutôt que de marteler le dongle.
- Arrêt/veille : `dongle.shutdown()` doit laisser le MCU dans un état redémarrable (comparer à la séquence d'arrêt de xone : radio off, `MT_FCE`/reset MCU…). Envisager un reset USB (`USBDEVFS_RESET`) ou une mise en veille du port à l'arrêt.
- Option défensive : règle udev `power/persist` ou `authorized=0` si le dongle n'est pas énumérable ? (à étudier ; ne règle pas l'énumération noyau elle-même).
- Documenter dans `README.md` (Dépannage) : « boot/veille très lents + dongle absent de `lsusb` → couper l'alimentation du PC ou débrancher le dongle 30 s ».

### Validation (script matériel à prévoir, cf. WORKFLOW « Tests matériels »)
- Débrancher l'alimentation → boot : dongle énuméré, `xdongled` OK, `systemd-analyze` kernel < 5 s.
- Cycles : 3 × (manette connectée → veille → reprise) puis 3 × (arrêt → démarrage) : aucune erreur `usb 1-7` (`journalctl -k | grep -c 'usb 1-7.*error'` = 0), bureau < 5 s après reprise.
- Cas « firmware déjà actif » (redémarrage à chaud sans coupure) : init OK du premier coup.
