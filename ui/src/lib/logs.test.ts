import { describe, expect, it } from 'vitest';
import {
  byDay,
  dayLabel,
  dueCount,
  durationText,
  endText,
  hostFolder,
  parseCast,
  playClock,
  playTimes,
  ranMs,
  resizeOf,
  type LogSession,
} from './logs';

const session = (o: Partial<LogSession>): LogSession => ({
  host: 'web1',
  stem: '2026-12-17_221034_web1',
  tab: 'web1',
  started: 0,
  ended: null,
  how: null,
  lastWrite: 0,
  userHost: null,
  bytes: 0,
  parts: 1,
  hasText: true,
  hasCast: true,
  hasDebug: false,
  open: false,
  ...o,
});

describe('the Logs panel', () => {
  it('finds the host folder of a tab’s log', () => {
    expect(hostFolder('/Users/x/Library/Application Support/skein/logs/web1/2026-12-17_221034_web1.log')).toBe('web1');
    expect(hostFolder(null)).toBeNull();
    expect(hostFolder('x.log')).toBeNull();
  });

  it('says how long a session ran: to its end, to now while open, to its last write', () => {
    expect(ranMs(session({ started: 1000, ended: 61_000 }), 999_999)).toBe(60_000);
    expect(ranMs(session({ started: 1000, open: true }), 31_000)).toBe(30_000);
    expect(ranMs(session({ started: 1000, lastWrite: 11_000 }), 999_999)).toBe(10_000);
    expect([45_000, 12 * 60_000, 64 * 60_000, 60 * 60_000, 51 * 3_600_000, 48 * 3_600_000].map(durationText)).toEqual([
      '45 s',
      '12 min',
      '1 h 4 min',
      '1 h',
      '2 d 3 h',
      '2 d',
    ]);
  });

  it('groups by day, newest first, in local time', () => {
    const now = new Date(2026, 11, 17, 23, 0).getTime();
    const at = (d: number, h: number) => new Date(2026, 11, d, h, 0).getTime();
    expect(dayLabel(at(17, 0), now)).toBe('Today');
    expect(dayLabel(at(16, 23), now)).toBe('Yesterday');
    expect(dayLabel(at(15, 9), now)).toBe('Tue 15 Dec');
    expect(dayLabel(new Date(2025, 11, 15).getTime(), now)).toBe('Mon 15 Dec 2025');
    const days = byDay([session({ started: at(17, 22) }), session({ started: at(17, 9) }), session({ started: at(15, 9) })], now);
    expect(days.map((d) => [d.day, d.sessions.length])).toEqual([
      ['Today', 2],
      ['Tue 15 Dec', 1],
    ]);
  });

  it('says how a session ended', () => {
    expect(endText(session({ open: true }))).toBe('Still open');
    expect(endText(session({ how: 'exit 0' }))).toBe('Ended normally');
    expect(endText(session({ how: 'signal HUP' }))).toBe('Ended: signal HUP');
    expect(endText(session({}))).toMatch(/without a closing line/);
  });
});

describe('replay', () => {
  const header = (w: number, h: number) => JSON.stringify({ version: 2, width: w, height: h, timestamp: 1797531034 });

  it('joins the parts: a later part’s times continue from the last event of the one before', () => {
    const p1 = [header(142, 28), '[0.5,"o","a"]', '[2.0,"r","100x28"]', '[3.0,"o","b"]', ''].join('\n');
    const p2 = [header(80, 24), '[0.25,"o","c"]', 'not json', '[1.0,"i","typed"]', '[0.75,"o","d"]'].join('\n');
    const r = parseCast([p1, p2]);
    expect([r.cols, r.rows]).toEqual([142, 28]);
    expect(r.events.map((e) => [e.t, e.kind, e.data])).toEqual([
      [0.5, 'o', 'a'],
      [2, 'r', '100x28'],
      [3, 'o', 'b'],
      [3.25, 'o', 'c'],
      [3.75, 'o', 'd'],
    ]);
    expect(r.duration).toBe(3.75);
    expect(parseCast([]).events).toEqual([]);
  });

  it('never input, and never backwards', () => {
    const r = parseCast([[header(80, 24), '[1,"o","x"]', '[0.5,"o","y"]', '[2,"i","secret"]'].join('\n')]);
    expect(r.events.map((e) => e.t)).toEqual([1, 1]);
    expect(r.events.some((e) => e.data === 'secret')).toBe(false);
  });

  it('shortens long pauses when asked, and finds what is due', () => {
    const events = [0.5, 1, 31, 32].map((t) => ({ t, kind: 'o' as const, data: '' }));
    expect(playTimes(events, null)).toEqual([0.5, 1, 31, 32]);
    expect(playTimes(events, 2)).toEqual([0.5, 1, 3, 4]);
    const times = [0.5, 1, 3, 4];
    expect([0, 0.5, 2, 4, 9].map((t) => dueCount(times, t))).toEqual([0, 1, 2, 4, 4]);
  });

  it('reads a resize and shows the clock', () => {
    expect(resizeOf('100x28')).toEqual({ cols: 100, rows: 28 });
    expect(resizeOf('0x5')).toBeNull();
    expect(resizeOf('wide')).toBeNull();
    expect([5, 65, 3725].map(playClock)).toEqual(['0:05', '1:05', '1:02:05']);
  });
});
