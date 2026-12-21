# WA Native

Client de bureau Rust indépendant, expérimental, conçu pour explorer une interopérabilité avec WorkAdventure sans Electron, Chromium, moteur WebView ni navigateur embarqué.

**Statut : prototype v0.3, pas un remplacement complet de WorkAdventure.** Le transport anonyme natif est expérimental et testé contre une fixture locale ; le serveur officiel, l’identité OIDC, les avatars complets, les zones et entités WAM, les scripts, le chat et l’audio/vidéo restent à valider ou implémenter. Aucun résultat RAM comparable n’a encore été mesuré.

## Tester

Installer Rust stable depuis rustup. Sur Debian/Ubuntu, installer les dépendances natives nécessaires à OpenGL et à X11/Wayland (p. ex. `libgl1-mesa-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev`).

```sh
cargo run --release
cargo test
```

- **Démonstration locale** : monde de tuiles original, déplacement avec les flèches et collisions locales. Aucun serveur requis.
- **Aperçu distant** : saisir l'URL de salon ; le pusher est détecté depuis la configuration HTTP de l’instance sans exécuter JavaScript. Un champ optionnel permet de corriger les installations atypiques. Le client résout la salle via GET `map?playUri=...`, puis tente de lire une carte Tiled JSON (orthogonale, finie, données de couches sous forme de tableaux). Les atlas PNG/JPEG/WebP intégrés ou référencés par JSON sont chargés si compatibles, avec rendu par lots et culling ; une couleur de remplacement apparaît pour une texture manquante. Couches Base64/zlib/gzip prises en charge. La carte de base des WAM peut être résolue, sans leurs entités et zones.
- **Rejoindre en natif (expérimental)** : après l’aperçu, demander une identité anonyme au pusher sélectionné, choisir un avatar par défaut autorisé et échanger des trames WebSocket/Protobuf natives. Présence, entrées/sorties, position et ping/pong sont implémentés ; pas d’audio/vidéo. Les déplacements restent expérimentaux ; les propriétés de collision simples sont traitées, pas toutes les règles serveur et zones.
- Aucun mot de passe, permission micro/caméra ni jeton personnel demandé. Le jeton anonyme temporaire reste en RAM. Les salles exigeant une connexion OIDC ne sont pas encore prises en charge.
- Protocole expérimental ciblé : `dev` et version amont `v1.36.1` (empreinte API dérivée des sources étiquetées ; à vérifier sur l’image officielle). Les autres versions sont explicitement refusées plutôt que de simuler la compatibilité.
- HTTPS obligatoire sauf loopback pour le développement; requêtes réseau sur un thread séparé, délais et taille des réponses bornés.

## Exécutable et mesure

Les builds release sont disponibles dans GitHub Actions sous les archives `wa-native-Windows`, `wa-native-Linux`, `wa-native-macOS`. Chaque archive contient l'exécutable et le guide [TESTER.md](TESTER.md). Le benchmark intégré relève la mémoire résidente durant 60 secondes (Windows/Linux/macOS), affiche médiane/pic et copie le CSV. Le script Windows optionnel permet de mesurer l'arbre de processus d'Electron avec la même métrique. Les textes, données de session et résultats ne sont pas envoyés.

## Objectif

Viser **moins de 400 Mo de RAM** en utilisation équivalente à une installation Electron rapportée à ~800 Mo. Cet objectif n'est pas une mesure ni une garantie. Le premier benchmark doit comparer les mêmes cartes, utilisateurs, fenêtres et états micro/caméra.

- Rendu natif OpenGL par egui/eframe, sans DOM ni JavaScript.
- Repaint piloté par les interactions et temporisé lors du déplacement.
- Pas de média actif en arrière-plan.
- Chargement des métadonnées et lecture de la configuration HTML sans exécuter ou rendre la page web.
- Le serveur WorkAdventure existant doit pouvoir rester en place; priorité à une compatibilité versionnée plutôt qu'à un fork du serveur.

Voir [architecture et feuille de route](docs/architecture.md) pour les étapes suivantes et [protocole de mesures](docs/benchmark.md).

Ce dépôt est indépendant et n'est pas affilié à WorkAdventure. Aucun code, sprite, carte, logo ou fichier proto amont n'est distribué ici. L'interopérabilité avec une future version du serveur reste à valider; vérifier les licences amont et des dépendances avant toute redistribution. Aucun choix de licence pour le présent dépôt n'a été arrêté.
