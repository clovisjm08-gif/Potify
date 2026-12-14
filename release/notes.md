## Potify 0.2.3

### Correction : aucune musique ne sortait
- Potify choisissait **Brave** avant **Microsoft Edge** quand Brave était installé dans `Program Files`. Or Brave n'active pas Widevine (le module qui déchiffre la musique de Spotify) dans le profil de Potify : le lecteur web échouait avec « No supported keysystem was found » et rien ne jouait.
- Ordre corrigé : Google Chrome, puis Microsoft Edge, puis Brave seulement en dernier recours.
- Chaque navigateur a maintenant son propre profil : il faudra se reconnecter à Spotify une fois, dans la fenêtre qui s'ouvre.
- Si le navigateur ne peut pas lire la musique, Potify l'affiche au lieu de rester silencieux.

### 💻 Windows — `Potify-Windows.zip`
Client Spotify pour PC, écrit en Rust, à l'allure de Spotify desktop.
1. Extraire le zip, lancer `Potify.exe` (si Windows avertit : « Informations complémentaires » → « Exécuter quand même »).
2. Google Chrome ou Microsoft Edge doit être installé : Potify s'en sert pour lire le son.
3. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

Nouveautés de la 0.2.0 : interface façon Spotify (police grasse, en-têtes colorés, raccourcis sur l'accueil), logo, playlists modifiables (créer, renommer, supprimer, ajouter/retirer des titres), lecture aléatoire corrigée, icône près de l'horloge (fermer la fenêtre ne coupe plus la musique ; « Quitter Potify » dans le menu de l'icône).

### 📱 Android — `Potify-Android.apk`
L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source (commit `447ac8f`), version de débogage. Ouvrir le fichier sur le téléphone et autoriser l'installation d'applications inconnues. Elle s'installe à côté d'une version officielle éventuelle.

---
Licence GPL-3.0. Code de la version PC : ce dépôt (tag `v0.2.3`). Code de la version Android : https://github.com/amorish/Potify/tree/447ac8f
