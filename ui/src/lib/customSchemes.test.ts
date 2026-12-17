import { describe, expect, it } from 'vitest';
import { type Scheme, builtinScheme, formatScheme, schemeGroups } from '@krosis/theme-kit';
import { readCustomSchemes } from './customSchemes.svelte';
import { resolveTerminal, terminalOptions } from './theme';

const nord = builtinScheme('nord') as Scheme;
const mine: Scheme = { ...nord, id: 'my-nord', name: 'My Nord', background: '#102030' };

describe('the schemes folder', () => {
  it('reads scheme files by their file name', () => {
    const r = readCustomSchemes([{ id: 'my-nord', text: formatScheme(mine) }]);
    expect(r.problems).toEqual({});
    expect(r.byId['my-nord']).toMatchObject({ id: 'my-nord', name: 'My Nord', background: '#102030' });
  });

  it('leaves out a file that is not a scheme, or is named as a built-in, and says why', () => {
    const r = readCustomSchemes([
      { id: 'broken', text: 'name = "x"\n' },
      { id: 'nord', text: formatScheme(mine) },
      { id: 'my-nord', text: formatScheme(mine) },
    ]);
    expect(Object.keys(r.byId)).toEqual(['my-nord']);
    expect(r.problems.broken).toBeTruthy();
    expect(r.problems.nord).toMatch(/built-in/);
  });
});

describe('a custom scheme in the terminal', () => {
  // A host fixed on the user's scheme, as hosts.toml spells it.
  const setting = { follow: 'fixed', fixed: 'my-nord' };

  it('is drawn when the folder has it', () => {
    const r = resolveTerminal(setting, 'dark', { 'my-nord': mine });
    expect(r.missing).toBe(false);
    expect(r.background).toBe('#102030');
    expect(terminalOptions(setting, 'dark', undefined, undefined, 100, { custom: { 'my-nord': mine } }).theme?.background).toBe(
      '#102030',
    );
  });

  it('falls back to Graphite, marked missing, when the file is gone', () => {
    const r = resolveTerminal(setting, 'dark');
    expect(r.missing).toBe(true);
    expect(r.id).toBe('graphite-dark');
  });

  it('is offered in the scheme pickers, after the built-ins', () => {
    const groups = schemeGroups([mine], {});
    expect(groups.at(-1)?.options.map((o) => o.id)).toContain('my-nord');
  });
});
