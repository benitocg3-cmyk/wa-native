# WA Native

Client de bureau Rust indépendant, expérimental, conçu pour explorer une interopérabilité avec WorkAdventure sans Electron, Chromium, moteur WebView ni navigateur embarqué.

**Statut : développement interne, pas une livraison de parité.** L'objectif est un remplacement fonctionnel complet de WorkAdventure, sans navigateur embarqué et avec une mémoire inférieure à 400 Mo à charge identique. Une première observation utilisateur en salle réelle indique 160 Mo de RAM, connexion et objets présents ; la comparaison à charge identique, la parité et les médias restent à valider.

La branche de développement intègre un lecteur WAM avec collections de fichiers et marketplace, collisions d'entités et zones de départ, un cache borné de sprites chargés à la demande, les textures d'avatars de la session et un adaptateur de connexion desktop avec callback local. Ces fonctionnalités doivent être validées sur une instance de référence. Les zones de droits restent fermées par défaut en l'absence de droits interprétés. Ne pas considérer les artefacts CI comme une version finale.

Les critères de livraison sont recensés dans [docs/parity.md](docs/parity.md).

## Interface de bureau

Une fois connecté, la carte occupe toute la surface disponible sous une barre d’actions unique : conversations et participants à gauche, microphone, caméra, partage et réglages au centre, profil, carte et actions contextuelles à droite. Les panneaux de messagerie et participants se déploient à gauche. Les vidéos sont superposées à la carte, sans réduire sa hauteur ; cliquer sur une vignette ouvre une vidéo redimensionnable ou agrandie. Les commandes de groupe, de zone, de réunion et de destination sont accessibles dans Actions, et les annonces et invitations sont signalées séparément. Un clic sur un avatar distant ouvre sa fiche : déplacement vers sa position actuelle et message privé si Matrix est disponible. L’invitation copie le lien de la salle sans paramètres ni fragment. F2 ouvre/ferme la messagerie, F3 la recherche, F4 les participants et F11 le plein écran. Les autorisations `enableChat`, `enableMatrixChat`, `enableChatOnlineList`, `enableChatUpload` et `enableSay` sont lues des métadonnées du serveur ; les paramètres omis préservent la compatibilité avec les anciennes instances.

La qualité vidéo (360p à 2160p) se choisit indépendamment pour les caméras et écrans reçus/émis, dans Réglages, et se mémorise automatiquement. La qualité reçue peut également être modifiée dans la vidéo agrandie ; la qualité émise s’applique à la prochaine activation de la capture. L’affichage conserve les vignettes en résolution réduite et demande une couche LiveKit / une résolution WebRTC selon le choix pour la vidéo agrandie, sans pouvoir dépasser la source, le débit ni les capacités du périphérique. Les écrans et caméras reçus ont des limites distinctes de quatre flux chacun, de sorte que les caméras n’empêchent pas un partage d’écran. L’arrêt ou remplacement d’un flux invalide son ancienne tâche de décodage et supprime sa texture, y compris si elle est agrandie. Le cycle arrêt/reprise est à vérifier en salle réelle sur les deux transports.

Dans Matrix, les pièces jointes (fichiers, images, sons et vidéos) sont envoyées via le SDK avec chiffrement selon le salon. Téléchargement à la demande, vérification cryptographique avant aperçu/enregistrement, images natives jusqu’à 4 Mpx, 16 Mio par fichier et un seul transfert actif ; aucun préchargement. Le dépôt par glisser-déposer ou le chemin du fichier doivent être confirmés avant envoi. Les fichiers ne sont jamais ouverts automatiquement ni écrasés. Les redirections média et la lecture audio/vidéo intégrée restent à couvrir.

Les réglages permettent de mémoriser localement jusqu’à huit salles récentes, le nom du profil et les textures de huit profils de compte, sur activation explicite. Les profils sont isolés par une empreinte de l’instance et du compte ; aucun jeton, paramètre de lien ni identifiant de compte en clair n’est conservé. Aucune connexion au compte n’est automatique. Quitter la salle libère les cartes, textures, médias et la session Matrix au lieu de les garder en arrière-plan. Le design est indépendant, avec des commandes et une organisation adaptées aux mêmes usages. La liste ne couvre que les personnes reçues dans le viewport ; les annuaires mondiaux/hors ligne et les commandes média avancées restent à couvrir. Les bulles de proximité confirmées par le serveur sont rejointes automatiquement par défaut, y compris si un autre participant vient vers un avatar immobile. Le micro et la caméra restent coupés à chaque nouvel appel. La fermeture volontaire est respectée tant que la bulle reste présente ; les espaces de réunion hors proximité conservent leur réglage indépendant. En statut Occupé, un participant qui rejoint la bulle déclenche une demande de confirmation pour repasser Disponible. Les changements de roster et de transport sont traités dans l'ordre, avec un tampon borné pour les événements précédant l'adhésion, des reprises ICE limitées et deux tentatives média en cas d'échec inattendu. Dans les conversations ordinaires et les réunions compatibles, la commande Lever/Baisser la main utilise l'état confirmé par le serveur ; la file des mains levées et l'indication d'enregistrement sont affichées. Les hôtes autorisés peuvent gérer les mains levées et donner/reprendre la parole dans les mégaphones. Les contrôles d’enregistrement utilisent les autorisations et l’état du serveur. Le panneau Activités porte les sondages ouverts/fermés, choix multiples, votes et clôture par l’auteur, ainsi que les questions/réponses avec soutien, filtres et modération selon les droits serveur. Aucun vote ni résultat n’est simulé localement. Le catalogue d'avatars est paginé et recherchable avec un aperçu des calques, sans préchargement de tous les modèles. Les icônes de commande originales sont rasterisées dans de minuscules textures locales. Aucun nouveau moteur ni dépendance d'interface n'est ajouté.

## Développement et validation interne

Installer Rust stable depuis rustup. Sur Debian/Ubuntu, installer les dépendances natives nécessaires à OpenGL et à X11/Wayland (p. ex. `libgl1-mesa-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev`).

```sh
cargo run --release
cargo test
```

- **Démonstration locale** : monde de tuiles original, déplacement avec les flèches et collisions locales. Aucun serveur requis.
- **Aperçu distant** : saisir l'URL de salon ; le pusher est détecté depuis la configuration HTTP de l’instance sans exécuter JavaScript. Un champ optionnel permet de corriger les installations atypiques. Le client résout la salle via GET `map?playUri=...`, puis tente de lire une carte Tiled JSON (orthogonale, finie, données de couches sous forme de tableaux). Les atlas PNG/JPEG/WebP intégrés ou référencés par JSON sont chargés si compatibles, avec rendu par lots et culling ; une couleur de remplacement apparaît pour une texture manquante. Couches Base64/zlib/gzip prises en charge. Les cartes WAM chargent également les collections de fichiers, marketplace et les collections personnalisées implicites du map-storage, les entités résolues, leurs collisions et les zones de départ.
- **Rejoindre la salle** : après l’aperçu, demander une identité anonyme au pusher sélectionné, choisir un avatar par défaut autorisé et échanger des trames WebSocket/Protobuf natives. Présence, entrées/sorties, position, ping/pong, chat de proximité et transport audio/vidéo natif LiveKit et WebRTC direct sont intégrés dans la branche de développement ; la validation sur une vraie instance reste nécessaire. Les déplacements restent expérimentaux ; les propriétés de collision simples sont traitées, pas toutes les règles serveur et zones.
- Aucun mot de passe ni jeton personnel demandé. Les périphériques sont activés seulement à la demande. Le jeton anonyme temporaire reste en RAM. La connexion OIDC utilise le navigateur système. La mémorisation facultative conserve le jeton uniquement dans le coffre système (Credential Manager, Keychain ou Secret Service) : reconnexion explicite au dernier salon HTTPS et renouvellement via /me. Le chat Matrix peut nécessiter la connexion complète. Aucun mot de passe n’est stocké.
- Protocole : lecture de l’empreinte API publiée par le frontend (ou recherche bornée dans ses modules JavaScript statiques, sans exécution). Adaptation des connexions Protobuf brutes des séries 1.29–1.30 et des trames à nonce depuis 1.31. Une empreinte publiée ne garantit pas la compatibilité de chaque fonction ; validation sur instances réelles nécessaire.
- HTTPS obligatoire sauf loopback pour le développement; requêtes réseau sur un thread séparé, délais et taille des réponses bornés.

## Interactions multijoueurs

Déplacement clavier (flèches, WASD ou ZQSD) ou souris (clic droit/double-clic), interpolation des avatars, synchronisation du champ de vision, indication des groupes de proximité, verrouillage selon le serveur et invitations à suivre un participant. Le suivi peut être interrompu au clavier ou via son bouton ; même les invitations forcées demandent une confirmation locale. Les annonces du serveur s’affichent sans navigateur embarqué. Cette intégration reste à valider en session multijoueur réelle.

## Objets interactifs WAM

Les objets dotés de descriptions, de liens web ou de sons peuvent être activés à proximité avec un clic ou la touche E. Les modifications de ces propriétés reçues du serveur actualisent le menu. Les sons partagés transitent par le protocole de salle et ne sont joués que s’ils correspondent exactement à une propriété autorisée de l’objet ; le rayon sonore est pris en compte sans mixer plusieurs téléchargements simultanés. Les sites s’ouvrent dans le navigateur système, sans moteur embarqué. Les fichiers de zones et d’objets sont récupérés après autorisation de la salle, avec un aperçu natif des images PNG/JPEG/WebP/GIF/BMP (première image pour les GIF) et un enregistrement explicite des documents PDF/SVG. Le jeton privé est limité à la racine de stockage annoncée par le serveur, sans redirection réseau ; un seul fichier est chargé à la fois, limité à 16 Mio et l’aperçu à 4 mégapixels. Les réunions d’objet et les applications intégrées restent à couvrir.

## Zones WAM et recherche

La recherche présente les descriptions d’objets et de zones déclarées recherchables et accessibles, avec déplacement local vers un point proche. Les propriétés WAM de cadrage et de surbrillance sont rendues nativement, sans framebuffer supplémentaire ; transitions instantanées et dégradé borné. Les zones verrouillables proposent une commande réservée aux participants autorisés par les tags, confirmée par la variable du serveur avant toute modification des collisions.

## Éditeur de carte natif

Avec les droits d'édition de la salle : création, déplacement, redimensionnement et suppression des zones, création et déplacement d’objets depuis les collections déjà disponibles ou le catalogue personnalisé chargé à la demande, sélection sur la carte, aperçu du modèle, recherche, édition des propriétés WAM. Les champs non interprétés et les données serveur sont préservés ; la copie compacte des propriétés d’objets est limitée à 4 Mio au total. Les commandes attendent leur confirmation serveur. Annulation/rétablissement des modifications géométriques et des noms, avec contrôle de conflit ; les suppressions et propriétés potentiellement destructives ne sont pas annulées automatiquement. Les nouveaux téléversements de modèles/fichiers, l’édition de leurs ressources et les autorisations d’édition limitées à une zone restent à couvrir.

## Scripts et interactions de carte

Le client exécute les scripts classiques ou modules déclarés dans Tiled sur un thread isolé, sans DOM, accès fichiers, API Node ni identifiants de connexion. Il traduit un sous-ensemble de l’API WA en commandes natives : état/variables de salle et joueur, événements de scripts, zones/couches, fenêtres d’interaction, timers, déplacement avec recherche de chemin, contour d’avatar et liens soumis à confirmation. L’API navigateur, les applications intégrées et les autres méthodes de scripting ne sont pas encore couvertes. Le moteur limite son tas à 24 Mio et borne les téléchargements et le temps CPU ; les scripts incompatibles sont signalés. Les modifications de variables sont acquittées après envoi, pas après acceptation serveur.

## Exécutable et mesure

Les builds release sont disponibles dans GitHub Actions sous les archives `wa-native-Windows`, `wa-native-Linux`, `wa-native-macOS`. Chaque archive contient l'exécutable et le guide [TESTER.md](TESTER.md). La CI Linux mesure aussi la mémoire au repos hors ligne sans intervention humaine ; cette référence ne mesure pas une réunion réelle. Le benchmark intégré relève la mémoire résidente durant 60 secondes (Windows/Linux/macOS), affiche médiane/pic et copie le CSV. Le script Windows optionnel permet de mesurer l'arbre de processus d'Electron avec la même métrique. Les textes, données de session et résultats ne sont pas envoyés.

## Objectif

Viser **moins de 400 Mo de RAM** en utilisation équivalente à une installation Electron rapportée à ~800 Mo. Cet objectif n'est pas une mesure ni une garantie. Le premier benchmark doit comparer les mêmes cartes, utilisateurs, fenêtres et états micro/caméra.

- Rendu natif OpenGL par egui/eframe, sans DOM. Les scripts de carte déclarés sont isolés dans un moteur QuickJS à mémoire et temps CPU limités ; pas de Chromium/WebView.
- Repaint piloté par les interactions et temporisé lors du déplacement.
- Pas de média actif en arrière-plan.
- Chargement des métadonnées et lecture de la configuration HTML sans exécuter ou rendre la page web.
- Le serveur WorkAdventure existant doit pouvoir rester en place; priorité à une compatibilité versionnée plutôt qu'à un fork du serveur.

Voir [architecture et feuille de route](docs/architecture.md) pour les étapes suivantes et [protocole de mesures](docs/benchmark.md).

Ce dépôt est indépendant et n'est pas affilié à WorkAdventure. Aucun code, sprite, carte, logo ou fichier proto amont n'est distribué ici. L'interopérabilité avec une future version du serveur reste à valider; vérifier les licences amont et des dépendances avant toute redistribution. Aucun choix de licence pour le présent dépôt n'a été arrêté.

Dans l’éditeur WAM, les documents et sons peuvent être téléversés via le protocole de carte (1 Mio au maximum dans cette version). Le brouillon ne reçoit le lien vers le stockage privé ou public qu’après confirmation de la commande ; Enregistrer publie ensuite la propriété. Les modèles et fichiers ne sont pas préchargés.

Cliquer sur un partage d’écran local ou reçu ouvre une vue native agrandie. Les annotations peuvent être dessinées au stylo, en ligne, flèche ou rectangle, selon l’autorisation confirmée du présentateur. Les brouillons sont diffusés pendant le dessin et l’état final suit le serveur ; le présentateur peut autoriser les autres ou supprimer toutes les annotations. Un aperçu local de faible résolution n’est créé que durant le partage.

Les zones émetteur/auditeur et le mégaphone global WAM déclarent leurs espaces au serveur avec le filtre de diffusion approprié. Les auditeurs ne publient pas de micro ni d’écran sans attribution confirmée de la parole ; la caméra de retour n’est proposée que dans les espaces configurés à cet effet. Les commandes de démarrage et d’arrêt d’enregistrement côté serveur sont natives et respectent les indicateurs de droits. La lecture simultanée de plusieurs espaces média, les notifications de diffusion et le décodage vidéo intégré des enregistrements restent à couvrir.

La bibliothèque Mes enregistrements interroge le serveur pour le compte connecté, affiche les vignettes à la demande et permet la suppression après confirmation. Le téléchargement de MP4 se fait en flux directement vers un fichier non existant (8 Gio maximum, annulation et retrait des fichiers incomplets). La vidéo locale peut être ouverte dans le lecteur système ; le décodage vidéo intégré n’est pas encore porté. Les URLs signées ne sont pas conservées dans les préférences.

La messagerie Matrix native gère aussi les réponses liées à un événement, la modification de ses messages texte, les réactions et leur retrait, la suppression d’événements et les indicateurs de saisie. Les relations sont conservées dans un cache borné ; les modifications reçues ne remplacent un message que si elles proviennent de son auteur.

Les bureaux personnels dynamiques WAM disposent également d'une attribution/libération native avec confirmation serveur et contrôle des tags du compte (les bureaux fixes ne sont pas modifiés automatiquement).

Le menu Salons et la recherche de contacts du monde utilisent l'annuaire serveur à la demande ; accès aux fiches, cartes de visite et messages privés Matrix sans charger d'interface web.

Les caches de discussion sont bornés par taille (8 Mio pour les lignes Matrix, 512 Kio par conversation de proximité), en préservant la conversation Matrix sélectionnée et le chargement à la demande de l'historique.

Récupération Matrix native par clé/phrase de récupération existante et récupération ciblée des clés Megolm manquantes, sans stockage de la phrase ni réinitialisation de la sauvegarde.

Vérification de la session Matrix depuis un autre appareil du même compte par comparaison SAS (chiffres ou emojis), sans validation automatique.

Compteurs de messages et mentions Matrix, et synchronisation privée du marqueur de lecture lorsque les messages récents sont affichés.

Édition d'objets dans les bureaux personnels et zones à droits d'écriture, sans accès à l'édition globale ni aux objets hors de ces zones.

### Avatar associé au compte

La connexion au compte utilise les identifiants de textures renvoyés par `/me` (y compris les avatars privés). Si le serveur fournit un avatar utilisable, le client rejoint directement la salle sans télécharger le catalogue. Le nom public renvoyé par le pusher est également repris. Le sélecteur reste accessible via le profil et ne se déclenche automatiquement que si aucun avatar utilisable n’est déclaré ou si le serveur le refuse. Aucun identifiant de connexion n’est enregistré sur disque.

Lors d’une modification explicite du profil, le client enregistre le nom et les textures avant la connexion multijoueur, après validation du choix dans le catalogue et uniquement si les capacités `api/save-name` et `api/save-textures` sont déclarées. Sur les instances sans sauvegarde admin, la mémorisation locale facultative conserve les identifiants de textures par compte et pusher sous une empreinte SHA-256, et les soumet à `/me` pour validation après authentification. La préférence ne contient aucun jeton. L’option d’effacement supprime aussi ces avatars locaux.

### Compagnons

Les compagnons associés au compte sont restaurés eux aussi. Le profil et l’écran de connexion proposent un sélecteur natif facultatif (neuf vignettes par page), y compris le retrait du compagnon. Les identifiants sont transmis au pusher et les compagnons confirmés par le protocole suivent les avatars locaux et distants. Les textures réutilisent le cache borné existant ; aucune ressource compagnon n’est préchargée. La persistance serveur utilise `save-companion-texture` si la capacité correspondante est déclarée.

### Invitations de réunion et attention du bureau

Depuis la fiche d’un participant, tu peux lui demander de te rejoindre. Le destinataire dispose d’une notification native avec acceptation/refus ; l’acceptation envoie une demande de position au serveur, sans activer les périphériques média. Les réponses et limites du serveur sont affichées. L’annuaire propose aussi la demande si le contact est présent dans la salle (les invitations inter-salons dépendent du serveur). La barre des tâches ou le dock peut signaler les nouvelles invitations et les nouveaux non-lus quand la fenêtre est inactive, sans envoyer le texte des conversations au système. Ce signal est désactivable.

Le nom et l’avatar disposent de commandes distinctes : modifier le nom ne force pas la sélection d’un autre avatar, et le client respecte la politique de nom imposé par l’OpenID. Les nouvelles invitations à se rejoindre ou suivre sont signalées par un son, ainsi que l’entrée et la sortie des personnes dans une bulle. Les notifications s’appuient sur les identifiants Space confirmés, et non sur les seules coordonnées ni les changements de caméra/micro. Un message temporaire et une demande d’attention du système signalent les arrivées. Deux sons de bulle originaux, un volume, une option de désactivation et les invitations indépendantes sont mémorisés dans les réglages. La sortie audio sélectionnée est utilisée si elle est disponible, sinon la sortie système. Un seul worker transitoire et une petite file bornée suffisent, sans microphone, téléchargement ni écoute permanente. Une autre connexion au même compte déclenche désormais un avertissement non bloquant (formes directes et batch) ; continuer ne déconnecte pas l’autre instance. L’avertissement peut être masqué dans les préférences.

### Sélecteurs de fichiers natifs

Les pièces jointes Matrix, les documents de carte, les fichiers de l’éditeur et les enregistrements proposent désormais **Parcourir…** avec la boîte de dialogue du système (Win32, AppKit ou portail XDG). Le choix du chemin n’effectue aucune transmission ; les limites et vérifications existantes s’appliquent après confirmation. La saisie directe et le glisser-déposer existants restent possibles, notamment lorsque le portail XDG n’est pas installé. Un seul dialogue peut être actif et aucun worker dédié n’est lancé tant qu’aucun utilisateur ne le demande.

### Modération de participants

La fiche d’un participant expose les actions permises par l’instance : signalement si autorisé par la salle, expulsion pour un administrateur confirmé, et bannissement de compte si l’API dédiée est déclarée. Un motif et une confirmation utilisateur sont requis ; une demande envoyée n’est pas assimilée à une confirmation serveur. Le bannissement d’adresse IP n’est pas proposé par ce portage.

Les choix explicites de profil suivent désormais l’ordre de l’application web : sauvegarde côté serveur avant le join, puis mémorisation locale uniquement des textures effectivement confirmées dans la connexion multijoueur. La récupération automatique du profil ne provoque aucune écriture serveur.

### Réglages et vidéo native

- Réglages enregistrés automatiquement : périphériques audio par nom, indice caméra, résolutions vidéo d’émission et de réception, écoute automatique, volume et activation des sons de carte, zoom, notifications et sonnerie. Les anciens fichiers restent lisibles.
- L’aperçu local utilise la capture déjà ouverte, en miroir uniquement côté local. Les caméras et partages peuvent être agrandis dans une fenêtre redimensionnable ou maximisée ; un seul flux distant sélectionné peut demander une qualité supérieure (jusqu’à 2160p selon les réglages et la source), les vignettes restent légères. Les états micro/caméra proviennent des messages Space ; les personnes sans vidéo ont une tuile dédiée.
- Les pseudos sont affichés sur un fond contrasté avec un indicateur de disponibilité. Les boutons média ont des icônes avec états actifs/coupés. Le nombre de décodages distants est limité à quatre caméras et quatre écrans ; les aperçus locaux n’ajoutent aucun encodeur ni appareil de capture.
- La reconnexion rapide requiert un coffre système disponible et une session WA encore valide. Une nouvelle authentification complète reste disponible.
