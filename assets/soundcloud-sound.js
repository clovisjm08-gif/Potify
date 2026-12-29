/*
 * MoodWave, GPL-3.0-only. Runs in the frame of SoundCloud's player, before its own scripts. The
 * player sends its music through a Web Audio graph of its own: all that this graph sends to the
 * output goes through one more node here, which makes it mono when the page around
 * (soundcloud.html) says so, and changes nothing otherwise.
 */
(() => {
  if (window === top || location.origin !== 'https://w.soundcloud.com' || window.__mwGates) return;
  const gates = window.__mwGates = new Map(); // audio context -> its last node before the output
  let mono = false;
  const { connect, disconnect } = AudioNode.prototype;

  // Mono: one channel, half of each side, that the output then plays on both sides.
  const set = gate => {
    gate.channelCount = mono ? 1 : 2;
    gate.channelCountMode = mono ? 'explicit' : 'max';
  };
  const gateOf = ctx => {
    let gate = gates.get(ctx);
    if (!gate) {
      gate = new GainNode(ctx);
      set(gate);
      connect.call(gate, ctx.destination);
      gates.set(ctx, gate);
    }
    return gate;
  };
  const isOutput = (node, to) => node.context instanceof AudioContext && to === node.context.destination;

  AudioNode.prototype.connect = function (to, ...more) {
    if (!isOutput(this, to)) return connect.call(this, to, ...more);
    connect.call(this, gateOf(this.context), ...more);
    return to;
  };
  AudioNode.prototype.disconnect = function (...a) {
    if (isOutput(this, a[0])) a[0] = gateOf(this.context);
    return disconnect.apply(this, a);
  };

  addEventListener('message', e => {
    const m = e.source === parent && e.data && e.data.mwSound;
    if (!m) return;
    // Not for the player's own listeners.
    e.stopImmediatePropagation();
    mono = m.mono === true;
    gates.forEach(set);
  }, true);
  parent.postMessage({ mwSound: 'ready' }, '*');
})();
