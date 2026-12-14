## Potify 0.2.4

### Le lecteur web reste caché, tout se passe dans Potify
- La fenêtre du lecteur web Spotify s'ouvre hors de l'écran, puis Potify la cache complètement : elle n'est plus ni à l'écran ni dans la barre des tâches. Potify demande maintenant au navigateur lui-même quel processus porte sa fenêtre : avant, elle pouvait rester affichée.
- Elle ne réapparaît que pour se connecter à Spotify, ou avec le bouton 🌐.
- Fermer la fenêtre de Potify la range près de l'horloge : la musique continue.

### Correction : Potify restait bloqué sur « Lecteur fermé : je le relance… »
- Si la fenêtre du lecteur web est fermée, Potify attend que le navigateur ait vraiment fini de se fermer avant de le relancer. Avant, il relançait trop tôt, le nouveau navigateur s'arrêtait aussitôt et Potify restait sur « Démarrage du lecteur… ».
- La musique en cours reprend une fois le lecteur relancé.

### Correction : le bouton Lecture ne relançait pas le dernier titre
- Au démarrage, le lecteur web affiche le dernier titre écouté, en pause, mais « reprendre » ne le jouait pas. Si rien ne démarre, Potify relance maintenant ce titre là où il s'était arrêté.
- La page du lecteur, cachée, n'est plus mise en veille par le navigateur (Edge) : les commandes ne restent plus sans réponse.
- Le journal note aussi ce que le lecteur demande aux serveurs de Spotify, pour trouver plus vite la cause d'un souci.
- Un titre que Spotify refuse (plus disponible) affiche maintenant un message clair, après un second essai.
- « Quitter Potify » ferme aussi le navigateur caché, même s'il venait d'un lancement précédent : la musique s'arrête vraiment.
- Le navigateur qui joue le son est rattaché à Potify : si Potify s'arrête, même depuis le Gestionnaire des tâches, la musique s'arrête avec lui. Le Gestionnaire des tâches le range sous Potify.

### Navigateur mieux trouvé
- Potify cherche aussi Chrome, Edge et Brave là où Windows les a enregistrés, pas seulement dans les dossiers habituels. S'il n'en trouve aucun, il dit quoi installer.

### 💻 Windows — `Potify-Windows.zip`
Client Spotify pour PC, écrit en Rust, à l'allure de Spotify desktop.
1. Extraire le zip, lancer `Potify.exe` (si Windows avertit : « Informations complémentaires » → « Exécuter quand même »).
2. Google Chrome ou Microsoft Edge doit être installé : Potify s'en sert pour lire le son.
3. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

Nouveautés de la 0.2.0 : interface façon Spotify (police grasse, en-têtes colorés, raccourcis sur l'accueil), logo, playlists modifiables (créer, renommer, supprimer, ajouter/retirer des titres), lecture aléatoire corrigée, icône près de l'horloge (fermer la fenêtre ne coupe plus la musique ; « Quitter Potify » dans le menu de l'icône).

### 📱 Android — `Potify-Android.apk`
L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source (commit `447ac8f`), version de débogage. Ouvrir le fichier sur le téléphone et autoriser l'installation d'applications inconnues. Elle s'installe à côté d'une version officielle éventuelle.

---
Licence GPL-3.0. Code de la version PC : ce dépôt (tag `v0.2.4`). Code de la version Android : https://github.com/amorish/Potify/tree/447ac8f
