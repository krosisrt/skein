/**
 * Skein's own short sounds, for triggers (docs/next/triggers.md, choice 4a): made by Web Audio in
 * the page, so they are the same on macOS and Linux and need nothing installed. The names are
 * the ones `rules::SOUNDS` accepts.
 *
 * WebKit lets an AudioContext start only from a key press or a click: `unlockSound` is called
 * from one (typing in a terminal whose rules play sounds, the editor's ▶ button).
 */

export const SOUNDS = ['chime', 'ping', 'alert'] as const;
export type Sound = (typeof SOUNDS)[number];

interface Note {
  /** Hz. */
  f: number;
  /** Start and length, seconds. */
  at: number;
  len: number;
  wave: OscillatorType;
  /** Peak gain. */
  peak: number;
}

const NOTES: Record<Sound, Note[]> = {
  // Two rising sine notes, a fifth apart: something finished.
  chime: [
    { f: 880, at: 0, len: 0.35, wave: 'sine', peak: 0.22 },
    { f: 1318.5, at: 0.12, len: 0.55, wave: 'sine', peak: 0.22 },
  ],
  // One short high note: a heads-up.
  ping: [{ f: 1760, at: 0, len: 0.25, wave: 'sine', peak: 0.2 }],
  // Three short square beeps: something is wrong.
  alert: [
    { f: 660, at: 0, len: 0.12, wave: 'square', peak: 0.06 },
    { f: 660, at: 0.18, len: 0.12, wave: 'square', peak: 0.06 },
    { f: 660, at: 0.36, len: 0.12, wave: 'square', peak: 0.06 },
  ],
};

let ctx: AudioContext | undefined;

function audio(): AudioContext | undefined {
  try {
    ctx ??= new AudioContext();
    if (ctx.state === 'suspended') void ctx.resume().catch(() => {});
    return ctx;
  } catch {
    return undefined; // no Web Audio here (tests, an old WebKitGTK): triggers stay silent
  }
}

export function isSound(name: string | undefined): name is Sound {
  return !!name && (SOUNDS as readonly string[]).includes(name);
}

/** Plays a sound by name; an unknown name, or no Web Audio, plays nothing. */
export function playSound(name: string | undefined) {
  if (!isSound(name)) return;
  const a = audio();
  if (!a) return;
  const t0 = a.currentTime + 0.02;
  for (const n of NOTES[name]) {
    const osc = a.createOscillator();
    const gain = a.createGain();
    osc.type = n.wave;
    osc.frequency.value = n.f;
    gain.gain.setValueAtTime(0.0001, t0 + n.at);
    gain.gain.exponentialRampToValueAtTime(n.peak, t0 + n.at + 0.01);
    gain.gain.exponentialRampToValueAtTime(0.0001, t0 + n.at + n.len);
    osc.connect(gain).connect(a.destination);
    osc.start(t0 + n.at);
    osc.stop(t0 + n.at + n.len + 0.02);
  }
}

/** From a key press or click: lets the page's audio start (WebKit's rule). */
export function unlockSound() {
  audio();
}
