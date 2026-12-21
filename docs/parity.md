# Critères de livraison d'un client natif complet

Une compilation ou une connexion WebSocket seule ne constitue pas de parité.
Le client doit fonctionner sur des instances officielles, authentifiées et anonymes,
avec des cartes et utilisateurs de référence, sans demander à un utilisateur final de
valider des prototypes. Aucun de ces critères ne doit être déclaré réussi sans preuve.

| Domaine | Critère de validation |
|---|---|
| Connexion | Découverte, redirections, compte, invitations, expiration/reconnexion, déconnexion, droits et versions de serveur prises en charge |
| Cartes | Tiled/WAM complets, collections et marketplace, entités, collisions, animations, couches, zones et téléportations, mises à jour en temps réel |
| Avatars | Catalogue, choix et personnalisation, textures ordonnées, animations, mouvement/interpolation et présence |
| Interactions | Tous les types de propriétés de cartes et d'objets, accès, notifications, statuts, liens, fichiers, actions et scripting des cartes |
| Conversations | Chat privé/public, salons et historique, présence, pièces jointes, intégration Matrix et SSO selon la configuration |
| Médias | Micro, caméra, écran, audio spatial/proximité, conférences Jitsi/LiveKit selon le serveur, périphériques, mute, permissions et reconnexion |
| Édition | Modifications des cartes si autorisées, commandes, synchronisation, annulation et droits |
| Bureau | Paramètres, raccourcis, notifications système, liens externes, mises à jour et accessibilité |
| Mémoire | Comparaison avec le client officiel sur le même OS, salle, nombre de participants, état caméra/micro/partage et résolution; médiane et pic de l'arbre de processus au repos et en session de 30 min |
| Compatibilité | Scénarios reproductibles avec une instance officielle, plusieurs configurations et deux utilisateurs; compilation et exécution sur Windows, Linux et macOS |

## Situation de la branche

Le rendu et une partie du transport sont natifs. La reconnexion des déconnexions de transport utilise cinq tentatives et un délai exponentiel, conserve la carte et l’avatar, mais ne réactive pas automatiquement les périphériques. Les refus d’accès ne sont pas réessayés. Le déplacement local est continu en pixels, avec contrôles diagonaux normalisés, contrôle de collision à chaque sous-pas, caméra suivant le joueur et envoi de positions à environ 20 Hz. Le déplacement à la souris (clic droit ou double-clic), l’interpolation bornée des joueurs distants, le suivi volontaire d’un participant et le viewport synchronisé au zoom et au redimensionnement sont intégrés ; leur comportement en session réelle et l’équivalence physique restent à valider. Les groupes de proximité sont rendus et leur verrouillage dépend de l’état confirmé par le serveur. Les annonces, avertissements de capacité et invitations à suivre sont présentés nativement ; un suivi forcé nécessite volontairement une confirmation locale. L'identité desktop, le rendu des objets
WAM de collections de fichiers et marketplace, la sélection d'avatars dans le catalogue et leurs textures sont en cours de validation. Les zones avec
contrôle d'accès ne sont pas autorisées localement sans interprétation des droits.
Le transport des conversations de proximité, leurs messages, réactions/réponses, indicateurs de saisie et bulles d'avatar sont en cours de validation. Connexion et messagerie Matrix via le SDK Rust avec E2EE, invitations, conversations privées et pagination en cours de validation ; vérification d'appareils, restauration des clés et pièces jointes restent à intégrer. Le moteur média LiveKit natif, les permissions à la demande, les périphériques, la réception vidéo bornée, la caméra et le partage d'écran sont en cours de compilation et validation ; le mode P2P natif (SDP, ICE/TURN, pistes audio/vidéo, écran et demande de reconnexion) est aussi en cours de validation ; Les changements de transport ordonnés par le serveur arrêtent le moteur précédent avant de réactiver les périphériques déjà autorisés dans le même espace. La continuité sans coupure, Jitsi et les fonctions avancées de l’éditeur restent à valider ou intégrer.
Les zones WAM ordinaires déclenchent les réunions déclarées, le statut silencieux, l’accès Matrix soumis au serveur et la navigation avec point d’arrivée. La commande de verrouillage de zone est proposée aux personnes autorisées par les tags et l’état est confirmé par le serveur ; les quotas reçus bloquent localement l’entrée. La recherche d’objets et de zones respecte les droits, et le cadrage/surbrillance WAM sont rendus nativement avec transitions instantanées. Les droits personnels, zones mégaphone et variantes avancées restent à compléter.
Le client reçoit les commandes de modification WAM, actualise les collisions et propose la création, la modification et la suppression de zones et d’objets avec les droits globaux de la salle. Recherche, sélection et placement sur la carte, propriétés typées, catalogue personnalisé chargé à la demande et annulation/rétablissement de modifications géométriques confirmées sont intégrés. Les propriétés inconnues sont conservées ; les opérations destructives ne sont pas annulées automatiquement. Les téléversements, la gestion avancée des collections et les permissions d’édition par zone restent à compléter.
Le moteur de script de carte QuickJS isolé expose un sous-ensemble natif de l’API WA : état, événements de scripts, notifications de zones/couches, fenêtres d’interaction, timers, déplacement et contour. La couverture complète de l’API, les applications intégrées et l’interopérabilité des scripts réels restent à réaliser. Les scripts de carte n’ont pas accès au navigateur, aux fichiers ou aux jetons.
Les cartes Tiled historiques sont également interprétées : propriétés de couches/tuiles, zones rectangulaires, destinations, points d’apparition nommés, statut silencieux, liens, animations des atlas et couches devant l’avatar. Le modèle d’interaction reste partiel (polygones, décalages non alignés, scripts et applications plus complexes, audio déclenché par les entités, diffusion à tous et mégaphone à compléter).
Les sons de zone WAM/Tiled disposent d’un lecteur natif MP3/MP4/WAV/OGG-Vorbis/FLAC, avec volume, boucles Tiled, arrêt au départ de la zone et activation paresseuse de la sortie audio. Le téléchargement est borné à 16 Mio par piste ; le lecteur reste à valider sur les trois OS.
Le navigateur système n'est utilisé que pour les liens et l'authentification.
Les tests unitaires ne prouvent pas la parité, ni l'objectif de RAM.

## Observation en session réelle

L’utilisateur a confirmé le 21 décembre 2026 la connexion à son salon, la présence des objets et une consommation rapportée de 160 Mo pour la version précédente. Cette mesure ne constitue pas un benchmark contrôlé ni une validation des médias ou des nouvelles interactions.

Les descriptions et interactions WAM d’objets (liens web, sons individuels et diffusés, avec atténuation selon la distance) sont intégrées, mais restent à valider en salle réelle. Les mises à jour WAM d’objets appliquent leurs propriétés confirmées par le serveur. La récupération autorisée des fichiers privés WAM et des fichiers publics déclarés est intégrée pour les zones et entités. Les images compatibles disposent d’un aperçu natif borné ; les PDF et SVG peuvent être enregistrés, sans rendu intégré ni exécution de contenu. Les conférences d’objets et applications web intégrées restent à couvrir.


## Interface native

La barre d’actions, le menu de profil, le lien d’invitation, la fiche du participant, les panneaux de messagerie/participants et les réglages sont maintenant distincts des outils de diagnostic. La carte ne comporte plus le panneau de connexion en salle. Les fonctions de chat, liste en ligne, bulles et Matrix respectent les indicateurs explicites de la salle. Le sélecteur d’avatars charge uniquement neuf vignettes visibles à la fois et les couches sélectionnées dans le cache existant. Le menu de profil permet une reconnexion pour changer le nom ou avatar. Recherche, réactions, zoom à la molette, plein écran et envoi de messages au clavier ne nécessitent aucun runtime web. La liste de participants suit uniquement les événements de visibilité du protocole ; les contacts du monde hors viewport, la sonnerie/notifications système, le contrôle du micro/caméra hors conversation, l’intégration des applications, l’enregistrement serveur et les commandes de prise de parole ne sont pas encore à parité. Les mesures de RAM et le comportement de la nouvelle interface en salle réelle restent à établir.
