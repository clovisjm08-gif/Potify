## Potify 0.2.5

### Nouveau sur Windows : plus de navigateur externe
- Le lecteur Spotify tourne maintenant **dans Potify**, avec WebView2, le moteur web intégré à Windows (il contient déjà Widevine et PlayReady). Edge et Chrome ne sont plus lancés.
- Il faut se reconnecter à Spotify une fois, dans la fenêtre qui s'ouvre.
- Si WebView2 ne démarre pas, Potify revient tout seul à Edge ou Chrome.
- Lecteur caché plus léger : il ne charge plus les traqueurs, la bannière de cookies, Chromecast, les vidéos des titres ni les pochettes (Potify affiche les siennes).

### Nouveau : version Linux
- `Potify-Linux.tar.gz` : Potify pour PC Linux (64 bits). Google Chrome, Microsoft Edge ou Brave doit être installé (Chromium seul ne lit pas la musique de Spotify).

Tout ce que contient la 0.2.4 (lecteur web caché, lecture corrigée, relance du lecteur, navigateur fermé avec Potify) est dedans.

### 💻 Windows — `Potify-Windows.zip`
Client Spotify pour PC, écrit en Rust, à l'allure de Spotify desktop.
1. Extraire le zip, lancer `Potify.exe` (si Windows avertit : « Informations complémentaires » → « Exécuter quand même »).
2. Google Chrome ou Microsoft Edge doit être installé : Potify s'en sert pour lire le son.
3. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

Nouveautés de la 0.2.0 : interface façon Spotify (police grasse, en-têtes colorés, raccourcis sur l'accueil), logo, playlists modifiables (créer, renommer, supprimer, ajouter/retirer des titres), lecture aléatoire corrigée, icône près de l'horloge (fermer la fenêtre ne coupe plus la musique ; « Quitter Potify » dans le menu de l'icône).

### 🐧 Linux — `Potify-Linux.tar.gz`
1. Extraire : `tar xzf Potify-Linux.tar.gz`
2. Lancer : `./Potify/potify`
3. Google Chrome (ou Edge) doit être installé. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

### 📱 Android — `Potify-Android.apk`
L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source (commit `447ac8f`), version de débogage. Ouvrir le fichier sur le téléphone et autoriser l'installation d'applications inconnues. Elle s'installe à côté d'une version officielle éventuelle.

---
Licence GPL-3.0. Code de la version PC : ce dépôt (tag `v0.2.5`). Code de la version Android : https://github.com/amorish/Potify/tree/447ac8f
