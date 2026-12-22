/// <reference types="vitest/config" />
import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { fileURLToPath } from 'url';
import { resolve, dirname } from 'path';

const __dirname = dirname(fileURLToPath(import.meta.url));

/**
 * A see-through terminal (theme-kit DESIGN §4b, requirement 4): two one-expression patches to
 * @xterm/addon-webgl 0.19.0, applied at build time. The anchors are the minified module's, so
 * the version is pinned in package.json and the build fails unless each is found exactly once.
 *
 * 1. `RectangleRenderer._updateRectangle` hard-codes alpha 1 and draws a default-background box
 *    behind dim, italic and underlined text: alpha 0 unless the cell is inverse or has a
 *    background colour of its own.
 * 2. The glyph renderer blends alpha with the colour's factors (`blendFunc`), so on a see-through
 *    canvas a half-transparent glyph leaves alpha² behind and the page shows through it twice:
 *    dim text (alpha .5) came out at a fifth of its strength on a light scheme, and every
 *    antialiased edge was thinner (Mac measure, 2026-12-12: 212 for 146 on a 251 ground).
 *    `blendFuncSeparate` keeps the colour factors and accumulates alpha properly.
 */
const WEBGL_FILE = /@xterm[\\/]addon-webgl[\\/]lib[\\/]addon-webgl\.mjs$/;
const WEBGL_PATCHES: { what: string; from: string; to: string }[] = [
  {
    what: 'rectangle alpha',
    from: 'Vn=1,this._addRectangle(',
    to: 'Vn=s&67108864||o&50331648?1:0,this._addRectangle(',
  },
  {
    what: 'alpha blending',
    from: 'r.blendFunc(r.SRC_ALPHA,r.ONE_MINUS_SRC_ALPHA)',
    to: 'r.blendFuncSeparate(r.SRC_ALPHA,r.ONE_MINUS_SRC_ALPHA,r.ONE,r.ONE_MINUS_SRC_ALPHA)',
  },
];
function patchWebglAlpha(): Plugin {
  let patched = false;
  return {
    name: 'skein:webgl-alpha',
    enforce: 'pre',
    transform(code, id) {
      if (!WEBGL_FILE.test(id.split('?')[0])) return null;
      if (!code.includes('_updateRectangle(t,n,s,o,r,a,l){')) {
        throw new Error(`skein:webgl-alpha: ${id} is not the @xterm/addon-webgl 0.19.0 the patches were written for`);
      }
      let out = code;
      for (const p of WEBGL_PATCHES) {
        const found = out.split(p.from).length - 1;
        if (found !== 1) {
          throw new Error(`skein:webgl-alpha: the ${p.what} anchor was found ${found} times in ${id}; @xterm/addon-webgl must be 0.19.0`);
        }
        out = out.replace(p.from, () => p.to);
      }
      patched = true;
      return { code: out, map: null };
    },
    buildEnd(error) {
      if (!error && this.meta.watchMode === false && !patched && process.env.VITEST === undefined) {
        throw new Error('skein:webgl-alpha: @xterm/addon-webgl was not in the build, so it was not patched');
      }
    },
  };
}

// As Oculus: a fixed dev port for Tauri, no Rust watching, a modern WebView baseline.
export default defineConfig({
  plugins: [patchWebglAlpha(), svelte()],
  // The dev server must not pre-bundle the addon past the patch above.
  optimizeDeps: { exclude: ['@xterm/addon-webgl'] },
  resolve: {
    alias: { $lib: resolve(__dirname, './src/lib') },
  },
  // Prevent Vite from obscuring Rust compile errors.
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  envPrefix: ['VITE_', 'TAURI_'],
  build: {
    // WKWebView on macOS 13+, WebKitGTK 4.1 on Linux.
    target: ['es2021', 'safari15'],
    minify: process.env.TAURI_DEBUG ? false : 'esbuild',
    sourcemap: !!process.env.TAURI_DEBUG,
    // xterm.js alone is ~500 kB (its own chunk below); the app is a desktop bundle, not a page
    // download, so warn only well past that. Lucide's whole set (~830 kB) is a chunk of its own,
    // loaded on first use (any icon name can be chosen for a host).
    chunkSizeWarningLimit: 900,
    rollupOptions: {
      // Two pages: the main window and the settings window (as Kairo).
      input: {
        main: resolve(__dirname, 'index.html'),
        settings: resolve(__dirname, 'settings.html'),
      },
      output: {
        // xterm.js is most of the bundle; its own chunk keeps the app's chunk small and cached.
        manualChunks: { xterm: ['@xterm/xterm', '@xterm/addon-fit', '@xterm/addon-search', '@xterm/addon-unicode11', '@xterm/addon-webgl'] },
      },
    },
  },
  test: {
    include: ['src/**/*.test.ts'],
    // Vitest empties stylesheets otherwise, ?raw included: accentText.test.ts reads them.
    css: true,
  },
});
