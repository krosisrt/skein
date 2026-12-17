import { describe, expect, it } from 'vitest';
import { blankDraft, draftProblems, forEdit, fromDraft, hasProblems, keysFromEvent, splitList, starterPicks, toDraft, whereText, type MacroData } from './macroEdit';
import { parseKeys, unescape } from './macros';

const PG: MacroData = {
  name: 'pg-activity',
  keys: 'Ctrl+Alt+P',
  bar: true,
  hosts: ['prod-db-*'],
  steps: [{ send: 'sudo -u postgres psql\r' }, { wait_for: 'postgres=#', timeout_s: 5 }, { sleep: 0.5 }],
};

describe('macro editor', () => {
  it('shows control characters as escapes the runner reads the same way', () => {
    expect(forEdit('psql\r')).toBe('psql\\r');
    expect(forEdit('a\tb\x1b[0m\x03')).toBe('a\\tb\\e[0m\\x03');
    expect(forEdit('grep \\d')).toBe('grep \\d');
    for (const raw of ['psql\r', 'a\tb\x1b[0m\x03', 'x\ny']) expect(unescape(forEdit(raw))).toBe(raw);
  });

  it('turns a macro into a draft and back', () => {
    const d = toDraft(PG);
    expect(d.steps.map((s) => s.kind)).toEqual(['send', 'wait', 'sleep']);
    expect(d.hosts).toBe('prod-db-*');
    const back = fromDraft(d);
    // The send text comes back escaped (as typed in an input); the runner reads it the same way.
    expect(back.steps[0]).toEqual({ send: 'sudo -u postgres psql\\r' });
    expect(back.steps.slice(1)).toEqual(PG.steps.slice(1));
    expect({ ...back, steps: [] }).toEqual({ ...PG, steps: [] });
    expect(fromDraft({ ...d, keys: ' ', groups: ' , ', hosts: '' })).not.toHaveProperty('keys');
  });

  it('says what is wrong before Save', () => {
    expect(hasProblems(draftProblems(toDraft(PG)))).toBe(false);
    const d = blankDraft();
    d.steps = [];
    const p = draftProblems(d);
    expect(p.name).toBeTruthy();
    expect(p.none).toBeTruthy();
    const bad = toDraft(PG);
    bad.keys = 'P';
    bad.steps[0]!.text = '{{password}}';
    bad.steps[1]!.pattern = '(';
    bad.steps[2]!.seconds = 90;
    const q = draftProblems(bad);
    expect(q.keys).toBeTruthy();
    expect(q.steps).toEqual([expect.stringContaining('{{password}}'), expect.stringContaining('regular expression'), expect.stringContaining('0 to 60')]);
    const ok = toDraft(PG);
    ok.steps[0]!.text = '{{ask:Ticket}} {{secret:prod-sudo}} {{host}}';
    expect(draftProblems(ok).steps[0]).toBeUndefined();
  });

  it('records a combination as keys the matcher takes', () => {
    const ev = (code: string, m: Partial<Record<'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey', boolean>> = {}) => ({
      code,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      metaKey: false,
      ...m,
    });
    expect(keysFromEvent(ev('KeyP', { ctrlKey: true, altKey: true }))).toBe('Ctrl+Alt+P');
    expect(keysFromEvent(ev('Digit1', { metaKey: true, shiftKey: true }))).toBe('Shift+Cmd+1');
    expect(keysFromEvent(ev('F5', { altKey: true }))).toBe('Alt+F5');
    expect(keysFromEvent(ev('ArrowUp', { ctrlKey: true }))).toBe('Ctrl+Up');
    expect(keysFromEvent(ev('KeyP'))).toBeNull();
    expect(keysFromEvent(ev('ShiftLeft', { shiftKey: true }))).toBeNull();
    expect(keysFromEvent(ev('Comma', { metaKey: true }))).toBeNull();
    for (const k of ['Ctrl+Alt+P', 'Shift+Cmd+1', 'Alt+F5', 'Ctrl+Up']) expect(parseKeys(k)).not.toBeNull();
  });

  it('says where a macro applies', () => {
    expect(whereText()).toBe('everywhere');
    expect(whereText(['prod'], [])).toBe('group prod');
    expect(whereText(['prod', 'lab'], ['web-*'])).toBe('groups prod, lab · web-*');
    expect(whereText([], [], 'remote')).toBe('ssh sessions only');
    expect(whereText(['prod'], [], 'local')).toBe('group prod · local shells only');
  });

  it('ticks the starter macros: all the first time, none later, the user\'s ticks kept after Add', () => {
    const none = [{ name: 'disk', present: false }, { name: 'tmux', present: false }];
    expect(starterPicks(none)).toEqual({ disk: true, tmux: true });
    const some = [{ name: 'disk', present: true }, { name: 'tmux', present: false }];
    expect(starterPicks(some)).toEqual({ disk: false, tmux: false });
    // After Add of disk with tmux unticked: tmux stays unticked; disk, now added, is not a pick.
    expect(starterPicks(some, { disk: true, tmux: false })).toEqual({ disk: false, tmux: false });
    expect(starterPicks(some, { tmux: true })).toEqual({ disk: false, tmux: true });
  });

  it('keeps where a macro runs (SKEIN-35)', () => {
    const ssh: MacroData = { name: 'tmux', bar: false, steps: [{ send: 'tmux new -A -s main\r' }], where: 'remote' };
    const d = toDraft(ssh);
    expect(d.place).toBe('remote');
    expect({ ...fromDraft(d), steps: [] }).toEqual({ ...ssh, steps: [] });
    expect(fromDraft({ ...d, place: '' })).not.toHaveProperty('where');
    expect(blankDraft().place).toBe('');
    expect(splitList(' a, b ,,c ')).toEqual(['a', 'b', 'c']);
  });

  it("keeps a macro's icon and colour, and leaves them out when unset (SKEIN-39)", () => {
    const tail: MacroData = { name: 'tail', bar: true, icon: 'scroll-text', color: '#6cc5ff', steps: [{ send: 'tail -f x' }] };
    const d = toDraft(tail);
    expect([d.icon, d.color]).toEqual(['scroll-text', '#6cc5ff']);
    expect(fromDraft(d)).toEqual(tail);
    const plain = fromDraft({ ...d, icon: '', color: '' });
    expect(plain).not.toHaveProperty('icon');
    expect(plain).not.toHaveProperty('color');
    expect([blankDraft().icon, blankDraft().color]).toEqual(['', '']);
  });
});
