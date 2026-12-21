# Mémoire : protocole de comparaison

Objectif initial (à valider) : RAM totale sous 400 Mo en scénario équivalent au client officiel consommant environ 800 Mo selon le retour utilisateur. Aucun résultat n'est actuellement revendiqué.

Comparer les versions release et la même instance, même OS, matériel, carte/résolution, dimensions des fenêtres et nombre de personnes. Ne pas comparer la démo hors ligne à un appel vidéo Electron.

| Scénario | Mesures |
|---|---|
| Démarrage, au repos après 60 s | RAM totale, CPU |
| Même salle, cam/micro coupés, après 5 min | RAM, CPU, FPS |
| Déplacements pendant 2 min, mêmes participants | RAM p50/max, CPU, FPS |
| Appel audio à deux, 5 min | RAM, CPU, débit, latence |
| Appel vidéo à deux et partage écran | RAM, CPU, FPS, bitrate |
| 30 min avec entrée/sortie de salles répétée | RAM avant/après, stabilité |

Effectuer trois passages, mesurer à intervalles réguliers et relever médiane et pic. Sur Windows, mesurer l'arbre de processus (working set privé, noter la définition utilisée et comparer la même métrique). Sur Linux, préférer PSS de l'arbre de processus (smem ou /proc/<pid>/smaps_rollup) pour ne pas additionner deux fois les pages partagées. L'indicateur RSS de Linux dans ce prototype est informatif, pas un benchmark complet.

Collecter également la VRAM quand l'outillage le permet. Marquer explicitement N/A pour les fonctionnalités non implémentées et ne pas présenter celles-ci comme des économies comparables.
