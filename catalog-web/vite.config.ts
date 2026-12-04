/// <reference types="vitest/config" />
import { readFileSync } from 'node:fs'
import { defineConfig } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'

const installer = new URL('../website/public/install.sh', import.meta.url)

export default defineConfig({
  plugins: [
    svelte(),
    {
      name: 'haps-installer',
      configureServer(server) {
        server.middlewares.use((request, response, next) => {
          if (request.url?.split('?')[0] !== '/install.sh') return next()
          response.setHeader('Content-Type', 'text/plain; charset=utf-8')
          response.end(readFileSync(installer))
        })
      },
      generateBundle() {
        this.emitFile({ type: 'asset', fileName: 'install.sh', source: readFileSync(installer) })
      },
    },
  ],
  // Path routes (/npub…/name/version) need absolute asset URLs.
  base: '/',
  envPrefix: [],
  build: {
    target: 'es2022',
    outDir: 'dist',
    modulePreload: { polyfill: false },
    cssCodeSplit: false,
    sourcemap: false,
  },
  worker: {
    format: 'es',
  },
  server: { port: 5178, strictPort: true },
  preview: { port: 4178, strictPort: true },
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
  },
})
