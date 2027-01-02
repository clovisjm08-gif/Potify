# MoodWave (Rust)

<p align="center">
  <a href="https://github.com/clovisjm08-gif/Potify/releases/latest/download/MoodWave-Setup.exe"><img alt="Télécharger pour Windows" src="screenshots/boutons/windows.svg"></a>
  &nbsp;
  <a href="https://github.com/clovisjm08-gif/Potify/releases/latest/download/MoodWave-Linux.tar.gz"><img alt="Télécharger pour Linux" src="screenshots/boutons/linux.svg"></a>
  &nbsp;
  <a href="https://github.com/clovisjm08-gif/Potify/releases/latest/download/Potify-Android.apk"><img alt="Télécharger pour Android" src="screenshots/boutons/android.svg"></a>
</p>
<p align="center">Toujours la dernière version. Windows : lancer <code>MoodWave-Setup.exe</code> et suivre l'assistant. Linux : <code>tar xzf MoodWave-Linux.tar.gz</code> puis <code>./MoodWave/moodwave</code>.</p>

Client Spotify et SoundCloud pour **PC (Windows, macOS, Linux)** écrit en **Rust**, avec une interface
inspirée de l'application Spotify desktop : bibliothèque à gauche, pages au centre, panneau
« En cours de lecture » / paroles / file d'attente à droite, barre de lecture en bas.

C'est un portage pour PC de [Potify](https://github.com/amorish/Potify) (Android), lui-même
dérivé de [Myspoti](https://github.com/kota-zo/myspoti), Orpheon et Revera.

![Accueil](screenshots/home.png)

## Télécharger

Tout est sur la page [**Releases**](https://github.com/clovisjm08-gif/Potify/releases/latest) :

| Fichier | Pour | Installation |
|---|---|---|
| `MoodWave-Setup.exe` | **PC Windows** 10 / 11 (64 bits) | Lancer l'installateur et suivre l'assistant (« Informations complémentaires » → « Exécuter quand même » si Windows avertit). Aucun droit d'administrateur demandé ; MoodWave arrive dans le menu Démarrer et se désinstalle depuis Paramètres → Applications. |
| `MoodWave-Windows.zip` | **PC Windows**, sans installation | Extraire, lancer `MoodWave.exe` (« Informations complémentaires » → « Exécuter quand même » si Windows avertit). Chrome ou Edge doit être installé. |
| `MoodWave-Linux.tar.gz` | **PC Linux** (64 bits) | `tar xzf MoodWave-Linux.tar.gz`, puis `./MoodWave/moodwave`. Google Chrome ou Edge doit être installé. |
| `Potify-Android.apk` | **Téléphone Android** | L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source. Ouvrir le fichier sur le téléphone et autoriser l'installation. |

Le dépôt contient le code de la version PC (Rust) ; le code de la version Android est celui de
[amorish/Potify](https://github.com/amorish/Potify), à la version indiquée dans chaque release.

| Page de playlist | Recherche |
|---|---|
| ![Playlist](screenshots/pl.png) | ![Recherche](screenshots/search.png) |

## Comment ça marche

Le son de Spotify est protégé par **Widevine**, que seul un vrai navigateur possède. MoodWave
reprend donc l'architecture « hôte CDP » du projet d'origine (`base/host-cdp`) :

1. Au lancement, MoodWave démarre **Google Chrome** (ou Microsoft Edge / Brave) avec un profil
   dédié et ouvre le lecteur web Spotify dedans. C'est cette fenêtre qui joue le son ; elle est
   réduite automatiquement.
2. MoodWave pilote cette page par le **Chrome DevTools Protocol** et y injecte le *player bridge*
   de Myspoti (`assets/player-bridge.js`, inchangé) : lecture, pause, saut, aléatoire, répétition,
   volume, file d'attente, titres likés…
3. Les lectures du catalogue (accueil, recherche, albums, playlists, artistes, bibliothèque)
   partent directement vers l'API GraphQL de Spotify avec les identifiants du lecteur web
   (portage de `SpotifyHttp` / `HttpGql`). La table des opérations GraphQL se met à jour seule
   quand Spotify publie une nouvelle version (portage de `GqlOpsUpdater`).
4. Les paroles viennent de Spotify (synchronisées) ou, à défaut, de **LRCLIB**. Quand il n'y en a pas,
   « Ajouter les paroles » ouvre la recherche de Genius et garde celles que tu colles, sur ton ordinateur.

## Fonctionnalités

- Interface calquée sur Spotify desktop : police grasse (Figtree), grande barre de recherche
  centrée, en-têtes teintés de la couleur de la pochette, grille de raccourcis sur l'accueil.
- Accueil avec les raccourcis récents et les étagères personnalisées (« Tout afficher »).
- Recherche instantanée : une grande barre sur la page Rechercher, le meilleur résultat en grand, puis titres,
  artistes, albums et playlists. Avant d'écrire : les dernières recherches et douze ambiances à explorer.
- Pages album, playlist, Titres likés (tableau « # / Titre / Album / Ajouté le / durée »),
  page artiste (bannière, populaires, discographie, artistes similaires, « À propos »).
- Bibliothèque avec filtres Playlists / Artistes / Albums et recherche intégrée.
- **Reconnaître une musique** : le micro dans la barre de recherche écoute ce qui passe autour de toi et donne le titre,
  prêt à lancer. Seule une empreinte du son est envoyée (au service de Shazam), jamais l'enregistrement.
- **Trouver une chanson en la chantant** : « Je chante » écrit les paroles que tu chantes, sur ton PC, et propose les titres
  de Spotify qui les contiennent. La première fois, un fichier de 190 Mo est téléchargé.
- **Trier et chercher dans une playlist** : par titre, artiste, album, date d'ajout ou durée (bouton « Trier » ou clic
  sur une colonne). La musique suit l'ordre affiché.
- **Playlists modifiables** : créer (bouton + de la bibliothèque), renommer, changer la
  description, supprimer ; clic droit sur un titre → « Ajouter à la playlist » / « Retirer
  de cette playlist ».
- **Ajouter à la playlist en cours** : un bouton sur chaque titre survolé (et dans le clic droit) l'ajoute à ta playlist
  qui joue, sans la choisir dans une liste ; un titre déjà dedans n'est pas ajouté deux fois.
- **Windows** : fermer la fenêtre la cache et la musique continue ; l'icône près de l'horloge
  propose Lecture/Pause, Suivant, Précédent, Afficher MoodWave et **Quitter MoodWave**.
- Barre de lecture : pochette, ⊕ (ajouter aux Titres likés), aléatoire, précédent, lecture/pause, suivant, répétition
  (off / contexte / titre), barre de progression cliquable, volume.
- **Canvas** : la courte vidéo en boucle de Spotify s'affiche à la place de la pochette dans le
  panneau « En cours de lecture », comme dans l'appli Spotify. Elle ne prend de la mémoire que
  pendant qu'elle est à l'écran (rien fenêtre réduite ou cachée), s'arrête avec la musique, et se
  masque d'un clic droit sur la vidéo.
- Panneau droit : vue « En cours de lecture », file d'attente (double-clic pour sauter à un titre, glisser pour
  le déplacer, croix pour le retirer).
- **Paroles façon Apple Music** (bouton micro de la barre de lecture) : grandes lignes qui défilent
  avec la chanson, la ligne chantée en avant, fond dégradé aux couleurs de la pochette. Cliquer une
  ligne pour s'y rendre, molette pour parcourir, bouton (ou F11) pour le plein écran, Échap pour sortir.
- **Paroles traduites en français** : le bouton « FR » des paroles affiche la traduction sous chaque ligne.
  Le texte des paroles est alors envoyé à Google Traduction (adresse gratuite, sans clé, non officielle) ;
  chaque chanson traduite est gardée sur l'ordinateur (dossier `translations`).
- **Aperçu des paroles** dans le panneau « En cours de lecture » : la ligne chantée et les suivantes,
  sur la couleur de la pochette. Un clic ouvre les paroles en grand.
- **Carte de paroles** : jusqu'à six lignes en image avec la pochette, à copier ou à enregistrer.
- **Minuterie** : la lune en bas à droite arrête la musique dans 15 minutes à 2 heures, ou à la fin du titre.
- **Statistiques d'écoute** : temps total, écoute jour par jour, artistes et titres les plus écoutés (7 jours, 30 jours, depuis
  le début), comptés sur l'ordinateur (`stats.json`), sans rien envoyer.
- Clic droit sur un titre : ajouter à la file d'attente, liker, aller à l'artiste / l'album,
  copier le lien.
- **Mood de la journée** (Réglages, désactivé au départ) : les titres ✦ ajoutés par l'aléatoire
  intelligent suivent ce que tu as écouté aujourd'hui, au lieu de la playlist seule.
- **Réglages** (roue dentée en haut à droite) : lancement à l'ouverture de Windows, reprise du dernier titre, mises à jour,
  vider le cache, se déconnecter.
- **Égaliseur** (dans les Réglages) : préréglages et six curseurs, pour la musique jouée sur ce PC.
  « Normal », le réglage par défaut, ne touche pas au son.
- **Son mono** (Réglages → Égaliseur) : le même son dans les deux oreilles.
- **SoundCloud** : le premier écran propose Spotify ou SoundCloud (à changer dans Réglages → Général → Service de musique). Avec un compte SoundCloud,
  même gratuit, les pages de MoodWave montrent ses playlists, ses titres likés, la recherche et l'accueil : la connexion se fait sur le site de
  SoundCloud, ouvert en fond comme le lecteur web de Spotify, et le son sort du lecteur officiel de SoundCloud. Sans compte, la page SoundCloud
  lit les liens qu'on y colle.
- **SoundCloud sur Discord** (Réglages → Général) : le profil Discord montre le titre, l'artiste et la pochette de la musique
  SoundCloud, avec un bouton pour l'ouvrir. Il faut l'appli Discord ouverte sur le même ordinateur. Rien n'est envoyé avec Spotify.
- **Mini-lecteur** : petite fenêtre toujours au-dessus (pochette, titre, boutons, progression),
  activable par le bouton à côté des paroles ou dans les Réglages.
- **Mise à jour automatique** : MoodWave voit qu'une nouvelle version est sortie, la télécharge et
  redémarre dessus (Windows et Linux).
- **Pochettes gardées sur l'ordinateur** (dossier `covers`, 120 Mo au maximum) : elles ne sont téléchargées qu'une fois.
- **Effets légers** (Réglages → Apparence → Effets) : fond flou de la pochette, panneaux de verre, petites animations.
  Le flou est calculé une fois par chanson, et rien ne bouge en continu.
- **Raccourcis clavier** (chacun modifiable ou désactivable dans les Réglages). Au départ : `Espace` lecture/pause, `Ctrl+←` / `Ctrl+→`
  titre précédent/suivant, `Maj+←` / `Maj+→` reculer/avancer de 5 s, `Ctrl+↑` / `Ctrl+↓` volume, `M` muet,
  `Ctrl+S` aléatoire, `Ctrl+R` répéter, `L` liker, `P` paroles, `F` file d'attente, `Ctrl+F` ou `Ctrl+L`
  recherche, `Alt+←` / `Alt+→` navigation. Sous Windows : touches multimédia du clavier, même fenêtre
  cachée, et un bouton « Partout » sur chaque raccourci pour qu'il marche dans toutes les applications.

## Prérequis

- **Rust** 1.85 ou plus récent (`rustup`, édition 2024).
- **Google Chrome**, **Microsoft Edge** ou **Brave** installé (avec Widevine — Chromium « nu »
  ne lit pas la musique). Un autre chemin peut être imposé par la variable `POTIFY_CHROME`.
- Linux : les bibliothèques de fenêtrage habituelles (`libxkbcommon-x11`, `libGL`/`libEGL`,
  ou Wayland).

## Compiler et lancer

```bash
cargo run --release
```

Le binaire se trouve ensuite dans `target/release/potify-desktop` (`.exe` sous Windows).

Au premier lancement, MoodWave demande Spotify ou SoundCloud. Avec Spotify, la fenêtre du navigateur
s'ouvre sur sa page de connexion : connecte-toi dedans, MoodWave continue tout seul. Le bouton 🌐 en haut à droite affiche ou réduit
cette fenêtre à tout moment. Les données (profil du navigateur, identifiant d'appareil, table
GraphQL) sont dans le dossier de données de l'utilisateur, sous-dossier `PotifyDesktop`.

## Organisation du code

| Fichier | Rôle | Origine Kotlin |
|---|---|---|
| `src/cdp.rs` | lancement du navigateur, connexion DevTools | `host-cdp/CdpHost.kt` |
| `src/bridge.rs` | appels / événements du bridge injecté | `api-spotify/bridge/Bridge.kt` |
| `src/spotify.rs` | jetons, GraphQL, catalogue, bibliothèque, paroles | `gql/Gql.kt`, `SpotifyContent.kt`, `SpotifyLibrary.kt`, `SpotifyMore.kt`, `GqlOpsUpdater.kt` |
| `src/models.rs` | modèles et lecture du JSON de Spotify | `Mappers.kt`, `api/Media.kt` |
| `src/json.rs` | lecture tolérante du JSON par chemin | `JsonPaths.kt` |
| `src/stats.rs` | statistiques d'écoute | |
| `src/soundcloud.rs`, `assets/soundcloud.html` | lecteur officiel de SoundCloud (son widget), sa liste de lecture, les liens collés | |
| `src/discord.rs` | statut Discord de la musique SoundCloud | |
| `src/scaccount.rs`, `src/scsite.rs` | compte SoundCloud : playlists, likes, recherche, lus dans la page de son site ouverte en fond | |
| `src/ui/share.rs` | carte de paroles en image | |
| `src/translate.rs` | traduction française des paroles, et son cache | |
| `src/mylyrics.rs` | paroles ajoutées par l'utilisateur | |
| `src/lyrics.rs` | paroles LRCLIB, lecture du format LRC | `catalog/LrcLib.kt` |
| `src/ui/` | interface egui (thème, icônes vectorielles, pages) | `app/…/ui` (réécrite) |
| `src/ui/effects.rs` | fond flou, verre, fondu des pochettes, cœur animé | |
| `src/covers.rs` | pochettes gardées sur le disque | adapté de Rustify |
| `src/icon.rs`, `build.rs` | logo de l'appli (dessiné en code), icône du `.exe` | — |
| `src/tray.rs` | icône de la zone de notification (Windows) | — |

Tests : `cargo test`.

### Publier une version

Changer `version` dans `Cargo.toml` (et les notes dans `release/notes.md`), puis pousser sur
`main` : le workflow **Release** (`.github/workflows/release.yml`) compile le `.exe` sur Windows
et l'APK depuis [amorish/Potify](https://github.com/amorish/Potify), puis crée la release
`vX.Y.Z` avec les deux fichiers. Il peut aussi être lancé à la main depuis l'onglet *Actions*.

## Licence et crédits

**GPL-3.0-only** (voir `LICENSE`), comme le projet d'origine. Toute redistribution doit rester
sous GPL-3.0 avec son code source complet et garder ces crédits :

- [Myspoti](https://github.com/kota-zo/myspoti) — origine du bridge, de la table GraphQL et du
  code porté ;
- [Orpheon](https://github.com/kota-zo/Orpheon), [Revera](https://github.com/caruno-git/Revera) ;
- [Potify](https://github.com/amorish/Potify) ;
- [Rustify](https://github.com/Davidonchik/rustify) (MIT) — rangement des pochettes sur le disque (voir `THIRD-PARTY.md`) ;
- police [Figtree](https://github.com/erikdkennedy/figtree) (SIL Open Font License 1.1,
  `assets/fonts/OFL.txt`) ;
- police des titres [Unbounded](https://github.com/googlefonts/unbounded) (SIL Open Font License 1.1,
  `assets/fonts/OFL-Unbounded.txt`) ;
- mise en page inspirée de [Wyner](https://source.nightcord.st/nightcord/wyner), sans reprise de son code.

MoodWave n'est ni affilié à Spotify ou SoundCloud ni approuvé par eux. Il faut un compte Spotify ou
SoundCloud ; respecte les conditions d'utilisation de chacun.
