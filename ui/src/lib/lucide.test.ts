import { beforeAll, describe, expect, it } from 'vitest';
import { icons } from 'lucide';
import { iconNode, kebab, loadIcons, pascal, searchIcons } from './lucide.svelte';

beforeAll(loadIcons);

describe('lucide names', () => {
  it('maps between the two spellings', () => {
    expect(pascal('hard-drive')).toBe('HardDrive');
    expect(pascal('gamepad-2')).toBe('Gamepad2');
    expect(kebab('HardDrive')).toBe('hard-drive');
    expect(kebab('Gamepad2')).toBe('gamepad-2');
    expect(kebab('AArrowDown')).toBe('a-arrow-down');
    expect(kebab('ArrowDownAZ')).toBe('arrow-down-a-z');
  });
  it('every icon name round-trips', () => {
    expect(Object.keys(icons).filter((k) => pascal(kebab(k)) !== k)).toEqual([]);
  });
  it('finds icons by name', () => {
    expect(iconNode('server')).not.toBeNull();
    expect(iconNode('database')?.[0][0]).toBeTypeOf('string');
    expect(iconNode('no-such-icon')).toBeNull();
    expect(iconNode('')).toBeNull();
  });
  it('searches with prefix matches first', () => {
    const r = searchIcons('server');
    expect(r[0]).toBe('server');
    expect(r.every((n) => n.includes('server'))).toBe(true);
    expect(searchIcons('')).toEqual([]);
  });
});
