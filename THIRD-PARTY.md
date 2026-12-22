# Code repris d'autres projets

## Rustify

<https://github.com/Davidonchik/rustify>, commit `0aa2e567a0507b043552efdfedf47416cff47c20`.

Repris et adapté dans MoodWave :

- `src/canvas_mf.rs` : décodage de la vidéo Canvas par Media Foundation (`crates/rustify/src/native.rs`) ;
- `src/covers.rs` : rangement des fichiers sur le disque (`crates/rustify-core/src/cache.rs`) ;
- `assets/canvas-test.mp4` : petite vidéo des tests (`crates/rustify/tests/fixtures/canvas_tiny.mp4`).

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
