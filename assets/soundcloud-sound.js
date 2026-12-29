/*
 * MoodWave, GPL-3.0-only. Runs in the frame of SoundCloud's player, before its own scripts and after
 * equalizer.js: keeps the media elements it plays, and puts their sound in mono when the page around
 * (soundcloud.html) says so.
 */
(() => {
  if (window === top || location.origin !== 'https://w.soundcloud.com' || window.__mwSound) return;
  window.__mwSound = true;
  const post = m => { if (window.__mwSoundCloud) window.__mwSoundCloud(JSON.stringify({ type: 'sound', ...m })); };
  const media = new Set();
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () {
    media.add(this);
    return play.apply(this, arguments);
  };
  let seq = 0, asked = false;
  addEventListener('message', e => {
    const m = e.source === parent && e.data && e.data.mwSound;
    if (!m) return;
    // Not for the player's own listeners.
    e.stopImmediatePropagation();
    if (!m.mono && !asked) return;
    asked = true;
    const routed = window.__mspEq.set({ mono: m.mono, seq: ++seq }, media, error => post({ error }));
    post({ mono: m.mono, routed, elements: media.size });
  }, true);
  parent.postMessage({ mwSound: 'ready' }, '*');
})();
