## MoodWave 0.4.2

### Moins de mémoire
- **Lecteur Spotify caché** : toutes les 5 minutes, il libère ce qu'il n'utilise plus (mémoire JavaScript, caches, audio déjà joué), et rend cette mémoire à Windows. La musique continue sans coupure.
- **JavaScript plus économe** : le lecteur caché privilégie la mémoire à la vitesse, il ne fait que jouer la musique.
- **MoodWave caché** : quand la fenêtre est près de l'horloge ou réduite, MoodWave rend aussi à Windows la mémoire qu'il n'utilise pas.

### 💻 Windows — `MoodWave-Windows.zip`
1. Extraire le zip, lancer `MoodWave.exe` (si Windows avertit : « Informations complémentaires » → « Exécuter quand même »).
2. Au premier lancement, se connecter à Spotify dans la fenêtre qui s'ouvre.

### 🐧 Linux — `MoodWave-Linux.tar.gz`
1. Extraire : `tar xzf MoodWave-Linux.tar.gz`
2. Lancer : `./MoodWave/moodwave`
3. Google Chrome (ou Edge) doit être installé.

### 📱 Android — `Potify-Android.apk`
L'application Android [Potify](https://github.com/amorish/Potify) d'origine, compilée depuis son code source (commit `447ac8f`), version de débogage.

---
Licence GPL-3.0. MoodWave n'est ni affilié à Spotify ni approuvé par Spotify.
