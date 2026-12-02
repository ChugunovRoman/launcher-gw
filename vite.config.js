import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { viteStaticCopy } from 'vite-plugin-static-copy';
import { fileURLToPath } from 'node:url';

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

// `vite --mode mock`: the Tauri APIs are replaced by src/dev-mock (the UI runs in a plain browser, see src/dev-mock/README.md).
// Any other mode never resolves into src/dev-mock, so the mock stays out of the bundle.
const mock = (file) => fileURLToPath(new URL(`./src/dev-mock/${file}`, import.meta.url));
const mockAliases = [
  ['@tauri-apps/api/core', 'core.ts'],
  ['@tauri-apps/api/event', 'event.ts'],
  ['@tauri-apps/api/window', 'window.ts'],
  ['@tauri-apps/api/app', 'app.ts'],
  ['@tauri-apps/api/path', 'path.ts'],
  ['@tauri-apps/plugin-shell', 'plugins.ts'],
  ['@tauri-apps/plugin-dialog', 'plugins.ts'],
  ['@tauri-apps/plugin-clipboard-manager', 'plugins.ts'],
  ['@tauri-apps/plugin-window-state', 'plugins.ts'],
  ['tauri-plugin-window-state-api', 'plugins.ts'],
].map(([find, file]) => ({ find: new RegExp(`^${find}$`), replacement: mock(file) }));

export default defineConfig(({ mode }) => ({
  resolve: mode === 'mock' ? { alias: mockAliases } : undefined,
  plugins: [
    svelte(),
    viteStaticCopy({
      targets: [
        {
          src: 'static/bg.jpg',
          dest: '../build/static',
        },
        {
          src: 'static/lang',
          dest: '../build/static',
        },
        {
          src: 'static/g_3d_scopes',
          dest: '../build/static',
        },
        {
          src: 'static/ui',
          dest: '../build/static',
        },
      ],
    }),
  ],

  root: 'src',
  clearScreen: false,
  build: {
    assetsInlineLimit: 0,
    target: process.env.TAURI_PLATFORM == 'windows' ? 'edge108' : ['es2021', 'safari14'],
    outDir: "../build",
  },
  envPrefix: ['VITE_', 'TAURI_PLATFORM', 'TAURI_ARCH', 'TAURI_FAMILY', 'TAURI_PLATFORM_VERSION', 'TAURI_PLATFORM_TYPE', 'TAURI_DEBUG'],
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
        protocol: 'ws',
        host,
        port: 1421,
      }
      : undefined,
    watch: {
      ignored: ['**/src-tauri/**', '../build'],
    },
  },
}));
