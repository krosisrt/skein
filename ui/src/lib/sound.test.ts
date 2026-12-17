import { describe, expect, it } from 'vitest';
import { SOUNDS, isSound, playSound } from './sound';

describe('sounds', () => {
  it('are the names rules::SOUNDS accepts, and play nothing without Web Audio', () => {
    expect([...SOUNDS]).toEqual(['chime', 'ping', 'alert']);
    expect(isSound('chime')).toBe(true);
    expect(isSound('klaxon')).toBe(false);
    expect(isSound(undefined)).toBe(false);
    expect(() => playSound('chime')).not.toThrow();
    expect(() => playSound('klaxon')).not.toThrow();
  });
});
