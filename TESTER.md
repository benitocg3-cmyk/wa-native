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

## Couleurs du partage d’écran

Le partage et son aperçu utilisent le même profil de capture, sélectionnable dans les réglages vidéo, le menu de partage ou l’aperçu agrandi de son propre écran. Le profil est mémorisé et modifiable pendant le partage. **Standard (sRGB)** préserve les valeurs du bureau capturées. Si les tons moyens sont trop sombres, essayer **Tons moyens plus clairs**. **Source linéaire → sRGB** est réservé à une source dont les valeurs sont effectivement linéaires ; il risque de surexposer une source déjà sRGB.

La transmission reste en SDR I420. Une source HDR écrêtée avant l’entrée dans le client ne peut pas être restaurée par ces profils. Comparer les couleurs de l’aperçu agrandi et celles reçues dans le client web, puis relever l’état HDR de l’écran si le problème persiste.
