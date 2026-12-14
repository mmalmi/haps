/// <reference types="vitest/config" />
import { fileURLToPath } from 'node:url'
import { readFileSync } from 'node:fs'
import { defineConfig } from 'vite'
import { publishingFiles, publishingGuide } from './scripts/publishing'
import { svelte } from '@sveltejs/vite-plugin-svelte'

const installer = new URL('../website/public/install.sh', import.meta.url)
const publishCss = new URL('./src/publish.css', import.meta.url)

export default defineConfig({
  plugins: [
    svelte(),
    {
      name: 'haps-public-files',
      resolveId(id) {
        if (id === 'virtual:publishing-guide') return '\0' + id
      },
      load(id) {
        if (id !== '\0virtual:publishing-guide') return
        this.addWatchFile(fileURLToPath(new URL('../PUBLISHING.md', import.meta.url)))
        const { title, content } = publishingGuide()
        return `export default ${JSON.stringify({ title, content })}`
      },
      buildStart() {
        if (this.environment.mode !== 'build') return
        this.emitFile({ type: 'chunk', id: fileURLToPath(new URL('./src/publish.ts', import.meta.url)), fileName: 'publish.js' })
      },
      configureServer(server) {
        server.middlewares.use((request, response, next) => {
          const path = request.url?.split('?')[0]
          if (path === '/publish.js') {
            request.url = '/src/publish.ts'
            return next()
          }
          if (path === '/publish.css') {
            response.setHeader('Content-Type', 'text/css; charset=utf-8')
            return response.end(readFileSync(publishCss))
          }
          if (path === '/install.sh') {
            response.setHeader('Content-Type', 'text/plain; charset=utf-8')
            return response.end(readFileSync(installer))
          }
          if (!path || !/^\/(publish(?:\/index\.html|\/|\.md)?|llms\.txt|sitemap\.xml)$/.test(path)) return next()
          const files = publishingFiles()
          const name = path === '/publish' || path === '/publish/' ? 'publish/index.html' : path.slice(1)
          const type = name.endsWith('.html') ? 'text/html' : name.endsWith('.md') ? 'text/markdown'
            : name.endsWith('.xml') ? 'application/xml' : 'text/plain'
          response.setHeader('Content-Type', type + '; charset=utf-8')
          response.end(files[name as keyof typeof files])
        })
      },
      generateBundle() {
        for (const [fileName, source] of Object.entries(publishingFiles())) {
          this.emitFile({ type: 'asset', fileName, source })
        }
        this.emitFile({ type: 'asset', fileName: 'publish.css', source: readFileSync(publishCss) })
        this.emitFile({ type: 'asset', fileName: 'install.sh', source: readFileSync(installer) })
      },
    },
  ],
  // Path routes (/npub…/name/version) need absolute asset URLs.
  base: '/',
  envPrefix: ['VITE_NOSTR_RELAYS', 'VITE_BLOSSOM_SERVERS', 'VITE_IRIS_LOGIN_ORIGIN'],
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
