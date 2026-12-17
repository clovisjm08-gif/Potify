## MoodWave 0.4.1

### Plus léger
- **Carte graphique** : avec les paroles plein écran, le fond animé redessinait toute la fenêtre 60 à 144 fois par seconde, même en pause. Il ne bouge plus qu'à 20 images par seconde pendant la lecture, et plus du tout en pause.
- **Mémoire du lecteur** : le lecteur Spotify caché ne garde plus de copie de tout ce qu'il télécharge, soit environ 40 Mo de moins.
- **Programme plus petit** : les décodeurs d'images inutiles ont été retirés.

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
