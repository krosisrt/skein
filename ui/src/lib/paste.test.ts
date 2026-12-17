import { describe, expect, it } from 'vitest';
import { linesToConfirm, preview } from './paste';

describe('paste', () => {
  it('lets a single line through', () => {
    expect(linesToConfirm('ls -la')).toBe(0);
  });
  it('asks for anything with a newline, even one at the end (it would run)', () => {
    expect(linesToConfirm('rm -rf build\n')).toBe(1);
    expect(linesToConfirm('a\r\nb\r\nc')).toBe(3);
    expect(linesToConfirm('a\rb')).toBe(2);
  });
  it('previews the first lines', () => {
    expect(preview('1\n2\n3\n4\n5\n6\n7\n')).toEqual(['1', '2', '3', '4', '5', '… 2 more']);
  });
});
