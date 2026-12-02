/// <reference types="vitest/config" />
import { defineConfig } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'

export default defineConfig({
  plugins: [svelte()],
  // Path routes (/npub…/name/version) need absolute asset URLs.
  base: '/',
  envPrefix: [],
  build: {
    target: 'es2022',
    outDir: 'dist',
    modulePreload: false,
    sourcemap: false,
  },
  server: { port: 5178, strictPort: true },
  preview: { port: 4178, strictPort: true },
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
  },
})
