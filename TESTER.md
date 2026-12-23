# Tester WA Native 0.3

**Prototype — ce build n'a pas encore la parité complète.** Les mesures audio/vidéo du client officiel ne sont pas comparables à ce prototype sans média.

## Démarrer

Décompresser l'archive GitHub Actions. Windows : lancer `wa-native.exe`. Linux : si nécessaire, `chmod +x wa-native` puis `./wa-native`. macOS : exécutable de développement non signé, compilé pour l'architecture du runner GitHub ; ne pas désactiver les protections du système.

1. Laisser la démo locale s'afficher et stabiliser 60 secondes.
2. Ouvrir **Réglages → Session et diagnostics**, puis cliquer **Mesurer pendant 60 s**. L'application affiche la médiane et le pic RSS.
3. Cliquer **Copier CSV** pour conserver les valeurs brutes en octets.
4. Si la carte de ton instance est compatible, saisir son URL dans le client, charger son aperçu, puis refaire 60 secondes. La connexion native et les médias sont encore en développement, ciblés sur la version officielle v1.36.1.
5. Pour comparer à l'application officielle, fermer le client testé et utiliser la même carte, le même nombre de personnes et les mêmes fonctionnalités actives. Comparer les mêmes unités et métriques.

## Comparer les arbres de processus sous Windows

Le script PowerShell `measure-process-tree.ps1` est optionnel. Il relève les processus que tu sélectionnes et leurs descendants, puis écrit un CSV local. Dans le Gestionnaire des tâches, identifier le PID du processus principal du client étudié. Depuis PowerShell, dans le dossier décompressé :

```powershell
.\measure-process-tree.ps1 -RootProcessId 1234 -Seconds 60 -Scenario "wa-native-room-no-media" -Output "native.csv"
```

Remplacer 1234 par le PID réel. Refaire le test avec le client officiel, son PID et un nom de sortie différent. Si l'application officielle a plusieurs processus racines, indiquer leurs PID séparés par des virgules.

Ne pas comparer le RSS intégré du seul processus natif au Working Set d'un seul renderer Electron : mesurer tout l'arbre. Le cumul peut doubler des pages partagées, et le commit privé n'est pas le RSS. Utiliser le même script et la même métrique pour chaque client. Ne pas modifier les réglages de sécurité de Windows pour lancer le script ou l'application.

Le relevé intégré ne mesure pas la VRAM. Aucune télémétrie n'est envoyée.

## Couleurs du partage et cycle caméra

Le partage conserve les valeurs sRGB du bureau capturé, sans filtre de luminosité. L’aperçu local utilise directement ces pixels ; la transmission utilise le format SDR I420 compatible WebRTC. Les anciennes préférences de correction sont ignorées.

Dans une conversation, l’activation de la caméra doit attendre la première image capturée. À l’arrêt, le client retire la piste vidéo WebRTC ou dépublie la piste LiveKit, sans interrompre le microphone, puis libère son aperçu. Une nouvelle activation doit recréer une piste vidéo fonctionnelle, y compris si un participant rejoint pendant que la caméra est coupée.

## Qualité adaptative et microphone P2P

En conversation directe, un participant utilisant le client web peut réduire/agrandir sa vignette vidéo sans imposer cette qualité aux autres participants. Le partage et la caméra doivent retrouver une qualité adaptée en grand format, dans la limite de la qualité d'envoi sélectionnée. Masquer complètement une vignette puis la rouvrir ; les autres spectateurs ne doivent pas être interrompus. Couper/rétablir le micro plusieurs fois pendant la vidéo, puis changer de microphone : ni la conversation ni les vidéos ne doivent être interrompues. Arrêter un partage, sélectionner une autre qualité dans les réglages, puis relancer : la nouvelle capture doit respecter cette sélection.

Réduire la fenêtre native pendant une conversation et vérifier que l'audio continue. Restaurer la fenêtre : toutes les vidéos doivent reprendre. En mode vidéo agrandie au maximum, seule la vidéo sélectionnée doit être reçue en continu ; quitter ce mode doit réactiver les autres vignettes. Les médias que tu émets restent volontairement actifs tant que leurs boutons sont activés.

## Conversations avec plus de quatre caméras

Entrer dans une conversation avec au moins six caméras actives, puis faire défiler le panneau : les cinquième et suivantes doivent charger lorsqu'elles deviennent visibles. Faire quitter puis rejoindre un participant, couper/rétablir sa caméra, et vérifier que les nouveaux flux restent accessibles. Faire glisser la poignée en bas à gauche du panneau pour ajuster ses dimensions et afficher plusieurs lignes, puis redémarrer l'application pour vérifier la mémorisation. Double-cliquer sur la poignée rétablit la taille automatique. Comparer les mesures de mémoire à nombre de vignettes visibles équivalent.
