# Architecture / ADR 001

## Décision

Un client natif indépendant, sans WebView, avec une UI et un rendu Rust dérivés de fonctionnalités de collaboration, pas une copie de l'interface ni des assets existants. eframe/egui + Glow est le choix de départ pour obtenir rapidement un exécutable petit et multiplateforme. Un renderer wgpu plus spécialisé pourra le remplacer si les mesures le justifient.

Le dépôt amont confirme que le desktop est une coque Electron avec un WebContentsView par onglet distant : [documentation desktop](https://github.com/workadventure/workadventure/blob/master/desktop/README.md). La web app combine notamment Svelte, Phaser, LiveKit, Matrix, XMPP et WebRTC : [package](https://github.com/workadventure/workadventure/blob/master/play/package.json). Éliminer Chromium ne suffit donc pas à garantir l'équivalence fonctionnelle.

## Composants cibles

- UI native : navigation, salle, présence, raccourcis et panneaux de réunion.
- Moteur de cartes : Tiled JSON/WAM, atlas de sprites, couches, caméra, collisions, animations ; chargement borné et éviction des textures.
- Transport : HTTP, WebSocket TLS, protocole binaire Protobuf ; version et compatibilité explicites.
- Auth : flux supporté par l'instance, navigateur système ponctuel, callback loopback, stockage OS sécurisé ; jamais conserver de mot de passe ou jeton dans un fichier de config.
- Média : WebRTC natif pour la proximité, SDK LiveKit Rust lorsque l'instance utilise LiveKit, capture audio et vidéo paresseuse. Isolation et quotas de buffers. Vérifier P2P, signaling, ICE/STUN/TURN, partage écran et appareils.
- Chat : adapter les services Matrix/XMPP pris en charge par l'instance.
- Extensions : ne jamais exécuter des scripts de cartes non fiables en dehors d'un moteur isolé. Les sites externes pourront être ouverts dans le navigateur système sur action explicite.

## Étapes vérifiables

1. **0.1 (ce dépôt)** : fenêtre native, démo locale, découverte HTTP anonyme, aperçu Tiled borné, tests modèle/URL.
2. **0.2 (en cours)** : découverte automatique du pusher, adaptateur binaire limité et transport anonyme, fixture WebSocket locale. Reste à valider sur l’image officielle auto-hébergée et avec un client officiel, puis la reconnexion, les autres versions et les permissions de salle. Sources : [Room.ts](https://github.com/workadventure/workadventure/blob/master/play/src/front/Connection/Room.ts), [RoomConnection.ts](https://github.com/workadventure/workadventure/blob/master/play/src/front/Connection/RoomConnection.ts), [WorkAdventureWebSocket.ts](https://github.com/workadventure/workadventure/blob/master/play/src/front/Connection/WorkAdventureWebSocket.ts), [contrat des messages](https://github.com/workadventure/workadventure/blob/master/messages/protos/messages.proto). À étudier : ws/room, paramètres de session et version, sous-protocole d'auth, enveloppes Protobuf et nonces, reconnexion. Ne pas traiter une connexion WebSocket seule comme une session valide.
3. **0.3 (en cours)** : rendu des tuiles par atlas sous budget mémoire, culling, maillages groupés par couche ; découverte WAM de base, collision simple, mesure RSS de 60 s. Reste à intégrer les avatars animés, zones et entités WAM, et à comparer au client officiel.
4. **0.4** : identité, voix de proximité, disponibilité, appels audio; tester les codecs et la mémoire.
5. **0.5** : vidéo, partage écran et chat; packaging, mises à jour, accès Windows/macOS/Linux.
6. **1.0** : mêmes scénarios que le client officiel, mesure répétée, sécurité du média, compatibilité de versions publiée.

## Choix non retenus

- Tauri : binaire de distribution plus léger, utilise encore la pile WebView de l'OS et le front web de l'instance. Bonne solution transitoire, pas notre objectif.
- Fork Electron : faible friction mais Chromium reste présent. Optimiser les fenêtres, le cache et le rendu serait utile si la réécriture s'avère trop coûteuse.
- Réécrire tout le backend : hors périmètre.

## Compatibilité fonctionnelle sans dépendre d’un salon personnel

La validation cible les versions officielles dans leur environnement de développement reproductible. Les suites incluront le serveur de test, deux clients, cartes Tiled/WAM autorisées, connexion OIDC, présence et médias. Aucun salon du développeur ni identifiant personnel n’est nécessaire. Les interfaces personnalisées et scripts de cartes qui supposent DOM/iframe ne sont pas directement portables : implémenter la WA scripting API dans un moteur isolé et prévoir l’ouverture explicite d’une page externe pour les intégrations web restantes. Le socle natif doit rester utilisable sans charger ce moteur. Ne pas annoncer une parité totale avant la matrice de compatibilité et le benchmark complet.

## Risques

Les contrats serveur sont évolutifs. Des cartes utilisent des scripts et des intégrations qui dépendent du DOM. Les transports médias natifs peuvent être les plus coûteux et complexes, notamment les appels de groupe. La version officielle et les serveurs auto-hébergés peuvent avoir des versions différentes. Les fonctionnalités non prises en charge doivent être explicites. Une revue des licences AGPL + Commons Clause du code amont et des composants doit précéder toute réutilisation de leur code ou redistribution.
