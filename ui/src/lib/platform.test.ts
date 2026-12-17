import { describe, expect, it } from 'vitest';
import { modKey, platform } from './platform';

describe('platform', () => {
  it('detects macOS WKWebView', () => {
    expect(platform('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15')).toBe('mac');
  });
  it('treats WebKitGTK on Linux as linux', () => {
    expect(platform('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)')).toBe('linux');
  });
  it('labels shortcuts per platform', () => {
    expect(modKey('mac') + 'K').toBe('⌘K');
    expect(modKey('linux') + 'K').toBe('Ctrl+Shift+K');
  });
});
