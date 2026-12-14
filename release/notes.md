## Potify 0.2.2

### Diagnostic
- Potify écrit un **journal** de ce qu'il demande au lecteur Spotify et de ce que Spotify répond : `%APPDATA%\PotifyDesktop\potify.log`. Clic droit sur l'icône Potify près de l'horloge → « Ouvrir le journal (diagnostic) ».

### Corrections de la 0.2.1
- **La fenêtre du lecteur ne gêne plus** : sur Windows, la fenêtre de Chrome qui joue le son est maintenant complètement cachée (ni à l'écran, ni dans la barre des tâches). Le bouton 🌐 l'affiche si besoin.
- **Fermer cette fenêtre ne casse plus Potify** : si elle se ferme quand même, Potify relance le lecteur tout seul et reprend la musique qui jouait.
- **Musique bloquée sur « -:-- »** : si la lecture ne démarre pas au bout de 12 secondes, Potify recharge le lecteur et relance le titre automatiquement.

### 💻 Windows — `Potify-Windows.zip`
Client Spotify pour PC, écrit en Rust, à l'allure de Spotify desktop.
1. Extraire le zip, lancer `Potify.exe` (si Windows avertit : « Informations complémentaires » → « Exécuter quand même »).
2. Google Chrome ou Microsoft Edge doit être installé : Potify s'en sert pour lire le son.
3. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

Nouveautés de la 0.2.0 : interface façon Spotify (police grasse, en-têtes colorés, raccourcis sur l'accueil), logo, playlists modifiables (créer, renommer, supprimer, ajouter/retirer des titres), lecture aléatoire corrigée, icône près de l'horloge (fermer la fenêtre ne coupe plus la musique ; « Quitter Potify » dans le menu de l'icône).

### 📱 Android — `Potify-Android.apk`
L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source (commit `447ac8f`), version de débogage. Ouvrir le fichier sur le téléphone et autoriser l'installation d'applications inconnues. Elle s'installe à côté d'une version officielle éventuelle.

---
Licence GPL-3.0. Code de la version PC : ce dépôt (tag `v0.2.2`). Code de la version Android : https://github.com/amorish/Potify/tree/447ac8f
