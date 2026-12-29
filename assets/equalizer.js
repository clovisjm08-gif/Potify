/*
 * MoodWave equalizer and mono sound (GPL-3.0-only). Runs in the Web Player page, before the player
 * bridge, and in SoundCloud's player (with soundcloud-sound.js).
 *
 * The page's media elements are routed through Web Audio filters. An element can never be taken
 * out of Web Audio again, so nothing at all is routed until a setting other than "Normal", or mono,
 * is chosen: with "Normal" in stereo from the start, the sound is exactly the page's own. Back to "Normal"
 * later, the elements already routed go straight to the output, past the filters.
 *
 * window.__mspEq.set({gains, mono, seq}, elements, report) -> number of elements routed
 * window.__mspEq.setSink(id) -> the sound output of what is routed
 * window.__mspEq.has(element) -> whether an element is routed
 * report(why): the sound cannot go through the filters; the page must be loaded again without them.
 */
(() => {
  if (window.__mspEq) return;

  // Spotify's own six bands: 60 Hz, 150 Hz, 400 Hz, 1 kHz, 2.4 kHz, 15 kHz. The ends are shelves,
  // which reach half their gain at the frequency given: set inwards, for 60 Hz and 15 kHz to get
  // nearly all of it, and everything beyond them too.
  const BANDS = [90, 150, 400, 1000, 2400, 10000];
  const Q = 0.9;
  const MAX_DB = 12;
  // Changes glide over about this long (seconds): no click.
  const GLIDE = 0.03;
  // Playing this long without a single sample getting through: the sound is withheld from Web Audio.
  const SILENT_LIMIT_MS = 10000;
  const CHECK_MS = 500;

  let ctx = null, input = null, filters = [], preamp = null;
  let gains = BANDS.map(() => 0), mono = false, seq = -1, report = () => {};
  let through = null; // whether the filters are in the way now
  let patched = false, suspendTimer = 0;
  const routed = new Map(); // element -> its source node

  const flat = () => gains.every(g => g === 0);
  const untouched = () => flat() && !mono;

  // The highest gain of the whole curve, in dB: neighbouring bands add up.
  const peakDb = () => {
    const n = 128;
    const freqs = new Float32Array(n), mag = new Float32Array(n), phase = new Float32Array(n);
    const top = Math.min(20000, ctx.sampleRate / 2 - 1);
    for (let i = 0; i < n; i++) freqs[i] = 20 * Math.pow(top / 20, i / (n - 1));
    const total = new Float32Array(n).fill(1);
    for (const [i, g] of gains.entries()) {
      // The gain asked for, not where a glide is now: read on a filter of its own.
      const f = new BiquadFilterNode(ctx, { type: filters[i].type, frequency: BANDS[i], Q, gain: g });
      f.getFrequencyResponse(freqs, mag, phase);
      for (let k = 0; k < n; k++) total[k] *= mag[k];
    }
    return 20 * Math.log10(Math.max(...total));
  };

  const apply = () => {
    if (!ctx) return;
    // One channel, half of each side: the output then plays it on both sides.
    input.channelCount = mono ? 1 : 2;
    input.channelCountMode = mono ? 'explicit' : 'max';
    const on = !flat();
    if (on !== through) {
      through = on;
      input.disconnect();
      input.connect(on ? filters[0] : ctx.destination);
    }
    const now = ctx.currentTime;
    filters.forEach((f, i) => f.gain.setTargetAtTime(gains[i], now, GLIDE));
    // Turned down by as much as the curve goes up: loud songs never saturate.
    preamp.gain.setTargetAtTime(Math.pow(10, -Math.max(0, peakDb()) / 20), now, GLIDE);
  };

  const build = () => {
    if (ctx) return;
    ctx = new AudioContext({ latencyHint: 'playback' });
    input = new GainNode(ctx);
    filters = BANDS.map((frequency, i) => new BiquadFilterNode(ctx, {
      type: i === 0 ? 'lowshelf' : i === BANDS.length - 1 ? 'highshelf' : 'peaking', frequency, Q, gain: 0,
    }));
    preamp = new GainNode(ctx);
    filters.reduce((a, b) => a.connect(b)).connect(preamp).connect(ctx.destination);
    // The output went away (headphones unplugged): started again, on the one Chromium falls back to.
    ctx.addEventListener('error', () => { if ([...routed.keys()].some(el => !el.paused)) run(); });
    setSink(window.__mspSink);
  };

  const setSink = async id => {
    const want = !id || id === 'default' ? '' : id;
    if (ctx && typeof ctx.setSinkId === 'function' && ctx.sinkId !== want) await ctx.setSinkId(want).catch(() => {});
  };

  // Paused, the audio engine stops too: no processor used, and the player can sleep.
  const rest = () => {
    clearTimeout(suspendTimer);
    suspendTimer = setTimeout(() => {
      if ([...routed.keys()].every(el => el.paused)) ctx.suspend().catch(() => {});
    }, 1000);
  };
  const run = () => {
    clearTimeout(suspendTimer);
    if (ctx.state !== 'running') ctx.resume().catch(() => {});
  };

  // Web Audio gets only silence from a sound served by another site (a podcast hosted elsewhere).
  // Spotify's own sound comes from the page itself (blob:).
  const own = el => {
    const src = el.currentSrc || el.src;
    return !src || /^(blob|data):/.test(src) || src.startsWith(location.origin + '/');
  };

  // Listens until the first sound gets through, then goes away.
  const watch = (el, source) => {
    const ear = new AnalyserNode(ctx, { fftSize: 2048 });
    source.connect(ear);
    const samples = new Float32Array(ear.fftSize);
    let silent = 0, last = el.currentTime;
    const timer = setInterval(() => {
      const moved = el.currentTime !== last;
      last = el.currentTime;
      if (el.paused || el.muted || el.volume === 0 || !moved || ctx.state !== 'running') return;
      ear.getFloatTimeDomainData(samples);
      const heard = samples.some(s => s !== 0);
      silent += CHECK_MS;
      if (!heard && silent < SILENT_LIMIT_MS) return;
      clearInterval(timer);
      source.disconnect(ear);
      if (!heard) report('silent');
    }, CHECK_MS);
  };

  const route = el => {
    if (routed.has(el)) {
      if (!own(el)) report('external');
      return;
    }
    if (untouched() || !(el.currentSrc || el.src) || !own(el)) return;
    let source;
    try {
      build();
      source = ctx.createMediaElementSource(el);
    } catch (e) {
      report(String(e && e.message || e));
      return;
    }
    routed.set(el, source);
    source.connect(input);
    apply();
    el.addEventListener('play', run);
    el.addEventListener('pause', rest);
    el.addEventListener('ended', rest);
    if (el.paused) rest(); else run();
    watch(el, source);
  };

  // The page makes new elements as it goes: each is routed when it starts.
  const patch = () => {
    if (patched) return;
    patched = true;
    const play = HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play = function () {
      try { route(this); if (routed.has(this)) run(); } catch (e) { /* plays without the filters */ }
      return play.apply(this, arguments);
    };
  };

  window.__mspEq = {
    set(a, elements, onProblem) {
      // Two changes made close together can arrive in the wrong order: the newest one wins.
      const n = Number(a.seq) || 0;
      if (n < seq) return routed.size;
      seq = n;
      report = onProblem || report;
      gains = BANDS.map((_, i) => Math.max(-MAX_DB, Math.min(MAX_DB, Number((a.gains || [])[i]) || 0)));
      mono = a.mono === true;
      if (!untouched()) {
        patch();
        for (const el of elements) route(el);
      }
      apply();
      return routed.size;
    },
    setSink,
    has: el => routed.has(el),
  };
})();
