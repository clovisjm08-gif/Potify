# Code repris d'autres projets

## Rustify

<https://github.com/Davidonchik/rustify>, commit `0aa2e567a0507b043552efdfedf47416cff47c20`.

Repris et adapté dans MoodWave :

- `src/covers.rs` : rangement des fichiers sur le disque (`crates/rustify-core/src/cache.rs`).

Le moteur audio de Rustify (PlayPlay) n'est pas repris.

```
MIT License

Copyright (c) 2026 Rustify contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## SongRec

<https://github.com/marin-m/SongRec>, version 0.6.6, GPL-3.0 (ou suivante), comme MoodWave (`LICENSE`).

Repris et réécrit dans `src/recognize.rs` : le calcul de l'empreinte d'une musique, son format et la
demande au service de Shazam.

## whisper.cpp et whisper-rs

<https://github.com/ggml-org/whisper.cpp> (licence MIT, Copyright (c) 2023-2026 The ggml authors) et
<https://codeberg.org/tazz4843/whisper-rs> (Unlicense), sans modification, dans le programme : ils écrivent les
paroles chantées au micro (`src/sing.rs`). Le modèle « small » de Whisper (OpenAI, licence MIT) est téléchargé
à la première utilisation depuis <https://huggingface.co/ggerganov/whisper.cpp>.

## libxkbcommon et libxcb-xkb (Linux seulement)

<https://xkbcommon.org> et <https://xcb.freedesktop.org>, sans modification, tirées des paquets
d'Ubuntu 22.04. Elles sont dans le programme (`src/linux.rs`) et ne servent que si le système n'a
pas `libxkbcommon-x11`. Leurs licences (de type MIT) sont à côté de `moodwave` dans
`MoodWave-Linux.tar.gz` : `LICENSE-libxkbcommon` et `LICENSE-libxcb`.
