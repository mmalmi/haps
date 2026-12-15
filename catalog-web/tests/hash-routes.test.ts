import { nhashEncode } from '@hashtree/core'
import { finalizeEvent, generateSecretKey, getPublicKey } from 'nostr-tools/pure'
import { noteEncode, npubEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import { loadImmutableCatalog } from '../src/lib/haps/immutable'
import { immutableInstallCommand, nhashPath, packagePath, publisherPath, releasePath } from '../src/lib/haps/install'
import { browserUrl, catalogUrl, parseRoute, routeHref } from '../src/lib/router.svelte'

const sk = generateSecretKey()
const pk = getPublicKey(sk)
const npub = npubEncode(pk)
const otherSk = generateSecretKey()
const chkNhash = nhashEncode({
  hash: new Uint8Array(32).fill(0x11),
  key: new Uint8Array(32).fill(0x22),
})

describe('hash routes (#/) and immutable #/nhash1 snapshots', () => {
  it('parses #/ hash routes, #/nhash1 snapshots, and legacy paths cleanly', () => {
    expect(parseRoute('#/')).toEqual({ page: 'home' })
    expect(parseRoute('#/faq')).toEqual({ page: 'faq' })
    expect(parseRoute('#/settings')).toEqual({ page: 'settings' })
    expect(parseRoute('#/profiles?from=%23%2Ffaq')).toEqual({ page: 'profiles' })
    expect(parseRoute(`#/${npub}`)).toEqual({ page: 'publisher', publisher: pk })
    expect(parseRoute(`#/${npub}/iris-chat`)).toEqual({ page: 'package', publisher: pk, name: 'iris-chat' })
    expect(parseRoute(`#/${npub}/iris-chat/1.2.3?platform=aarch64-apple-darwin`)).toEqual({
      page: 'release',
      publisher: pk,
      name: 'iris-chat',
      version: '1.2.3',
    })
    expect(parseRoute(`#/${chkNhash}`)).toEqual({ page: 'nhash', nhash: chkNhash })
    expect(parseRoute('#/nhash1invalid')).toEqual({ page: 'not-found' })
    expect(parseRoute(`/${npub}/iris-chat`)).toEqual({ page: 'package', publisher: pk, name: 'iris-chat' })
  })

  it('generates #/ hrefs and keeps query parameters inside the fragment', () => {
    expect(routeHref('/')).toBe('/')
    expect(routeHref('/faq')).toBe('/#/faq')
    expect(routeHref('/faq', '/index.html')).toBe('/index.html#/faq')
    expect(publisherPath(pk)).toBe(`/#/${npub}`)
    expect(packagePath(pk, 'iris-chat')).toBe(`/#/${npub}/iris-chat`)
    expect(releasePath(pk, 'iris-chat', '1.2.3', 'aarch64-apple-darwin')).toBe(
      `/#/${npub}/iris-chat/1.2.3?platform=aarch64-apple-darwin`,
    )
    expect(nhashPath(chkNhash)).toBe(`/#/${chkNhash}`)
    expect(
      nhashPath(chkNhash, { package: 'iris-games', version: '0.1.3', platform: 'aarch64-apple-darwin' }),
    ).toBe(`/#/${chkNhash}?package=iris-games&version=0.1.3&platform=aarch64-apple-darwin`)
    expect(() => nhashPath(chkNhash, { package: '../bad' })).toThrow()
    expect(() => nhashPath(chkNhash, { version: '1.0.0 && rm' })).toThrow()

    const filtered = new URL('https://appstore.iris.to/?q=iris&os=Linux')
    const browser = browserUrl(filtered)
    expect(browser.pathname).toBe('/')
    expect(browser.search).toBe('')
    expect(browser.hash).toBe('#/?q=iris&os=Linux')
    expect(catalogUrl(browser).href).toBe('https://appstore.iris.to/?q=iris&os=Linux')

    const snap = new URL(`https://appstore.iris.to/#/${chkNhash}?platform=iris-game-v1`)
    expect(browserUrl(snap).href).toBe(snap.href)
    expect(catalogUrl(new URL(snap)).pathname).toBe(`/${chkNhash}`)
    expect(catalogUrl(new URL(snap)).searchParams.get('platform')).toBe('iris-game-v1')
  })

  it('builds safe haps install commands for immutable nhash snapshots', () => {
    const id = 'a'.repeat(64)
    expect(immutableInstallCommand(chkNhash, { publisher: pk, name: 'iris-chat', version: '1.2.3', releaseId: id }, false)).toBe(
      `haps install ${chkNhash} --version 1.2.3 --release ${noteEncode(id)}`,
    )
    expect(immutableInstallCommand(chkNhash, { publisher: pk, name: 'iris-chat', version: '1.2.3', releaseId: id }, true)).toBe(
      `haps install ${chkNhash} --select ${npub}/iris-chat --version 1.2.3 --release ${noteEncode(id)}`,
    )
    expect(() =>
      immutableInstallCommand('nhash1invalid', { publisher: pk, name: 'iris-chat', version: '1.2.3', releaseId: id }),
    ).toThrow()
  })

  it('loads and verifies signed catalog.json and releases directly from an immutable nhash without Nostr relays', async () => {
    const manifestCid = 'b'.repeat(64) + ':02' + 'c'.repeat(64)
    const releaseEvent = finalizeEvent(
      {
        kind: 30078,
        created_at: 1700000000,
        tags: [['d', 'haps/release/demo-app/1.0.0/aarch64-apple-darwin']],
        content: JSON.stringify({
          schema: 'haps.release.v1',
          package: {
            name: 'demo-app',
            version: '1.0.0',
            target: 'aarch64-apple-darwin',
            description: 'Demo binary',
            commands: { demo: 'bin/demo' },
          },
          manifest: manifestCid,
        }),
      },
      sk,
    )
    const releaseCid = 'd'.repeat(64)
    const rootCid = 'e'.repeat(64)
    const catalogEvent = finalizeEvent(
      {
        kind: 30078,
        created_at: 1700000000,
        tags: [['d', 'haps/catalog/v1']],
        content: JSON.stringify({
          schema: 'haps.catalog.v1',
          sequence: 3,
          root: rootCid,
        }),
      },
      sk,
    )
    const blobs: Record<string, unknown> = {
      [rootCid]: { releases: [releaseCid], packages: {} },
      [releaseCid]: releaseEvent,
    }
    const snapshot = await loadImmutableCatalog(chkNhash, undefined, {
      readRoot: async (path) =>
        path === 'catalog.json' ? new TextEncoder().encode(JSON.stringify(catalogEvent)) : null,
      readJson: async (cid) => blobs[cid] ?? null,
    })
    expect(snapshot.publisher).toBe(pk)
    expect(snapshot.sequence).toBe(3)
    expect(snapshot.releases).toHaveLength(1)
    expect(snapshot.releases[0].package.name).toBe('demo-app')
    expect(snapshot.releases[0].package.version.raw).toBe('1.0.0')

    // Reject a release signed by a different publisher than catalog.json.
    const foreignRelease = finalizeEvent(
      {
        kind: 30078,
        created_at: 1700000000,
        tags: [['d', 'haps/release/demo-app/1.0.0/aarch64-apple-darwin']],
        content: releaseEvent.content,
      },
      otherSk,
    )
    await expect(
      loadImmutableCatalog(chkNhash, undefined, {
        readRoot: async (path) =>
          path === 'catalog.json' ? new TextEncoder().encode(JSON.stringify(catalogEvent)) : null,
        readJson: async (cid) =>
          cid === rootCid ? { releases: [releaseCid] } : cid === releaseCid ? foreignRelease : null,
      }),
    ).rejects.toThrow(/does not match catalog publisher/)
  })

  it('keeps the newest releases when an immutable catalog exceeds the read bound', async () => {
    const manifestCid = 'b'.repeat(64) + ':02' + 'c'.repeat(64)
    const rootCid = 'e'.repeat(64)
    const catalogEvent = finalizeEvent(
      {
        kind: 30078,
        created_at: 1700000000,
        tags: [['d', 'haps/catalog/v1']],
        content: JSON.stringify({
          schema: 'haps.catalog.v1',
          sequence: 200,
          root: rootCid,
        }),
      },
      sk,
    )
    const releaseCids: string[] = []
    const blobs: Record<string, unknown> = {}
    for (let i = 0; i < 130; i++) {
      const cid = i.toString(16).padStart(64, '0')
      const pkgName = i === 0 ? 'glimmerfall' : i === 129 ? 'iris-games' : 'demo-app'
      const ver = i === 0 ? '1.0.0' : `0.1.${i}`
      releaseCids.push(cid)
      blobs[cid] = finalizeEvent(
        {
          kind: 30078,
          created_at: 1700000000 + i,
          tags: [['d', `haps/release/${pkgName}/${ver}/aarch64-apple-darwin`]],
          content: JSON.stringify({
            schema: 'haps.release.v1',
            package: {
              name: pkgName,
              version: ver,
              target: 'aarch64-apple-darwin',
              description: `Release ${i}`,
              commands: { app: 'bin/app' },
            },
            manifest: manifestCid,
          }),
        },
        sk,
      )
    }
    blobs[rootCid] = { releases: releaseCids, packages: {} }
    const snapshot = await loadImmutableCatalog(chkNhash, undefined, {
      readRoot: async (path) =>
        path === 'catalog.json' ? new TextEncoder().encode(JSON.stringify(catalogEvent)) : null,
      readJson: async (cid) => blobs[cid] ?? null,
    })
    expect(snapshot.truncated).toBe(true)
    expect(snapshot.releases).toHaveLength(128)
    expect(snapshot.releases.some((r) => r.package.name === 'iris-games')).toBe(true)
    expect(snapshot.releases.some((r) => r.package.name === 'glimmerfall')).toBe(false)
  })
})
