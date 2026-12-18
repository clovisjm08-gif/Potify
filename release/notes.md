## MoodWave 0.4.3

### Démarrage plus rapide
- **Accueil et bibliothèque tout de suite** : MoodWave affiche dès l'ouverture l'accueil, la bibliothèque et le nom du compte du dernier lancement, pendant que le lecteur Spotify démarre. Ils sont mis à jour tout seuls dès qu'il est prêt (rien ne change au tout premier lancement).
- **Lecture pendant le démarrage** : un clic sur Lecture est gardé et la musique part dès que le lecteur est prêt.
- **Prêt plus tôt** : le lecteur n'attend plus le nom du compte pour être utilisable.

### Installateur Windows
- **`MoodWave-Setup.exe`** : un assistant en français installe MoodWave pour ton compte (sans droits d'administrateur), l'ajoute au menu Démarrer, propose un raccourci sur le Bureau et le lance à la fin. MoodWave apparaît dans Paramètres → Applications, d'où il se désinstalle proprement (tes données Spotify sont gardées, sauf si tu demandes de les supprimer). Les mises à jour automatiques continuent de fonctionner dans le dossier installé.

### Déjà dans la 0.4.2

#### Nouveauté
- **Mini-lecteur** : une petite fenêtre toujours au-dessus des autres, avec la pochette, le titre, les boutons Précédent / Lecture / Suivant et la progression. Il s'active et se désactive avec le nouveau bouton en bas à droite (à côté des paroles) ou dans les Réglages, et il reste ouvert même quand la fenêtre principale est cachée près de l'horloge.

#### Moins de mémoire
- **Lecteur Spotify caché** : toutes les 5 minutes, il libère ce qu'il n'utilise plus (mémoire JavaScript, caches, audio déjà joué), et rend cette mémoire à Windows. La musique continue sans coupure.
- **JavaScript plus économe** : le lecteur caché privilégie la mémoire à la vitesse, il ne fait que jouer la musique.
- **MoodWave caché** : quand la fenêtre est près de l'horloge ou réduite, MoodWave rend aussi à Windows la mémoire qu'il n'utilise pas.

### 💻 Windows — `MoodWave-Setup.exe` (recommandé)
1. Lancer `MoodWave-Setup.exe` (si Windows avertit : « Informations complémentaires » → « Exécuter quand même ») et suivre l'assistant.
2. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

Sans installation : `MoodWave-Windows.zip`, à extraire, puis lancer `MoodWave.exe`.

### 🐧 Linux — `MoodWave-Linux.tar.gz`
1. Extraire : `tar xzf MoodWave-Linux.tar.gz`
2. Lancer : `./MoodWave/moodwave`
3. Google Chrome (ou Edge) doit être installé.

### 📱 Android — `Potify-Android.apk`
L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source (commit `447ac8f`), version de débogage.

---
Licence GPL-3.0. MoodWave n'est ni affilié à Spotify ni approuvé par Spotify.
