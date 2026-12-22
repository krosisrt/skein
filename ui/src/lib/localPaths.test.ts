import { describe, expect, it } from 'vitest';
import { lineAt, menuPath, underHome } from './localPaths';

/** Rows of cells; '' is the second cell of a wide character. */
function rows(...r: { cells: string[]; wrapped?: boolean }[]) {
  return {
    getLine: (y: number) =>
      r[y] && {
        isWrapped: !!r[y].wrapped,
        translateToString: (trim?: boolean, a = 0, b = r[y].cells.length) => {
          const s = r[y].cells.slice(a, b).join('');
          return trim ? s.trimEnd() : s;
        },
      },
  };
}

describe('lineAt', () => {
  it('joins wrapped rows and counts from the first', () => {
    const b = rows({ cells: [...'other'] }, { cells: [...'src/m'] }, { cells: [...'ain.r'], wrapped: true }, { cells: [...'s    '], wrapped: true }, { cells: [...'next '] });
    expect(lineAt(b, 2, 1)).toEqual({ text: 'src/main.rs', col: 6 });
    expect(lineAt(b, 1, 0)).toEqual({ text: 'src/main.rs', col: 0 });
    expect(lineAt(b, 4, 2)).toEqual({ text: 'next', col: 2 });
  });
  it('counts characters, not cells', () => {
    expect(lineAt(rows({ cells: ['日', '', '本', '', ' ', 'a', '.', 'c'] }), 0, 5)).toEqual({ text: '日本 a.c', col: 3 });
  });
  it('is nothing past the text or the buffer', () => {
    expect(lineAt(rows({ cells: [...'ab   '] }), 0, 4)).toBeNull();
    expect(lineAt(rows({ cells: [...'ab'] }), 7, 0)).toBeNull();
  });
});

it('shows the home as ~', () => {
  expect(underHome('/Users/me', '/Users/me')).toBe('~');
  expect(underHome('/Users/me/a b', '/Users/me')).toBe('~/a b');
  expect(underHome('/Users/meg', '/Users/me')).toBe('/Users/meg');
  expect(underHome('/x', null)).toBe('/x');
});

it('keeps the end of a long path', () => {
  expect(menuPath('/a/b')).toBe('/a/b');
  expect(menuPath('/very/long/path/file.txt', 10)).toBe('…/file.txt');
});
