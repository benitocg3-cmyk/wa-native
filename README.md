# WA Native

Client de bureau Rust indépendant, expérimental, conçu pour explorer une interopérabilité avec WorkAdventure sans Electron, Chromium, moteur WebView ni navigateur embarqué.

**Statut : prototype v0.1, pas un remplacement fonctionnel de WorkAdventure.** Aucun résultat RAM n'a encore été mesuré. Les communications temps réel, l'authentification et l'audio/vidéo ne sont pas implémentés.

## Tester

Installer Rust stable depuis rustup. Sur Debian/Ubuntu, installer les dépendances natives nécessaires à OpenGL et à X11/Wayland (p. ex. `libgl1-mesa-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev`).

```sh
cargo run --release
cargo test
```

- **Démonstration locale** : monde de tuiles original, déplacement avec les flèches et collisions locales. Aucun serveur requis.
- **Aperçu distant** : saisir l'URL de salon et l'adresse de base du pusher correspondant. Le client résout la salle via GET `map?playUri=...`, puis tente de lire une carte Tiled JSON (orthogonale, finie, données de couches sous forme de tableaux). Les couleurs sont un aperçu des identifiants de tuiles, pas les textures réelles.
- Aucune authentification, permission micro/caméra ni jeton de session demandé. Si une instance exige une authentification ou fournit seulement du WAM, le client signale que ce cas n'est pas encore implémenté.
- HTTPS obligatoire sauf loopback pour le développement; requêtes réseau sur un thread séparé, délais et taille des réponses bornés.

## Objectif

Viser **moins de 400 Mo de RAM** en utilisation équivalente à une installation Electron rapportée à ~800 Mo. Cet objectif n'est pas une mesure ni une garantie. Le premier benchmark doit comparer les mêmes cartes, utilisateurs, fenêtres et états micro/caméra.

- Rendu natif OpenGL par egui/eframe, sans DOM ni JavaScript.
- Repaint piloté par les interactions et temporisé lors du déplacement.
- Pas de média actif en arrière-plan.
- Pas de duplication des textures ni de chargement automatique de pages web.
- Le serveur WorkAdventure existant doit pouvoir rester en place; priorité à une compatibilité versionnée plutôt qu'à un fork du serveur.

Voir [architecture et feuille de route](docs/architecture.md) pour les étapes suivantes et [protocole de mesures](docs/benchmark.md).

Ce dépôt est indépendant et n'est pas affilié à WorkAdventure. Aucun code, sprite, carte, logo ou fichier proto amont n'est distribué ici. L'interopérabilité avec une future version du serveur reste à valider; vérifier les licences amont et des dépendances avant toute redistribution. Aucun choix de licence pour le présent dépôt n'a été arrêté.
