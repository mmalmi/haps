import { nhashDecode, toHex } from '@hashtree/core'
import { npubEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import { directGamePlayUrl, gamePlayUrl } from '../src/lib/haps/install'
import type { Release } from '../src/lib/haps/model'
import { GAME_TARGET, platformName } from '../src/lib/haps/platforms'
import { parseVersion } from '../src/lib/haps/semver'

const publisher = 'a'.repeat(64)
const publisherNpub = npubEncode(publisher)
const pointer = { id: 'b'.repeat(64), target: GAME_TARGET, version: parseVersion('0.1.1'), cid: 'c'.repeat(64) }
const release = {
  event: { id: pointer.id, pubkey: publisher, tags: [['r', 'https://untrusted.invalid']] },
  package: { name: 'test-game', version: pointer.version, target: GAME_TARGET },
  manifest: 'd'.repeat(64) + ':02' + 'e'.repeat(64),
} as Release
const web = new URL('https://appstore.iris.to/')

describe('browser game actions', () => {
  it('opens the verified publisher game page on web and Drive, and keeps directGamePlayUrl for immutable snapshots', () => {
    expect(platformName(GAME_TARGET)).toBe('Browser game')
    const play = new URL(gamePlayUrl(publisher, 'test-game', pointer, release, web)!)
    expect(play.origin).toBe('https://games.iris.to')
    expect(play.pathname).toBe(`/${publisherNpub}/test-game`)
    expect(play.search).toBe('')
    expect(play.hash).toBe('')

    const drive = new URL('http://store.test.iris.localhost:19200/index.html')
    const local = new URL(gamePlayUrl(publisher, 'test-game', pointer, release, drive)!)
    expect(local.origin).toMatch(/^http:\/\/games\.npub1\w{58}\.iris\.localhost:19200$/)
    expect(local.pathname).toBe('/')
    expect(local.search).toBe('')
    expect(local.hash).toBe(`#/${publisherNpub}/test-game`)

    const direct = new URL(directGamePlayUrl(release, web)!)
    expect(direct.origin).toBe('https://games.iris.to')
    expect(direct.pathname).toBe('/')
    expect(direct.search).toBe('')
    expect(direct.hash).toMatch(/^#\/nhash1[a-z0-9]+$/)
    const cid = nhashDecode(direct.hash.slice(2))
    expect(toHex(cid.hash) + ':' + toHex(cid.key!)).toBe(release.manifest)
  })

  it('rejects mismatched releases and native targets', () => {
    expect(gamePlayUrl('c'.repeat(64), 'test-game', pointer, release, web)).toBeNull()
    expect(gamePlayUrl(publisher, 'another', pointer, release, web)).toBeNull()
    expect(gamePlayUrl(publisher, 'test-game', { ...pointer, id: 'e'.repeat(64) }, release, web)).toBeNull()
    const target = 'aarch64-apple-darwin'
    expect(gamePlayUrl(publisher, 'test-game', { ...pointer, target },
      { ...release, package: { ...release.package, target } }, web)).toBeNull()
    expect(directGamePlayUrl({ ...release, package: { ...release.package, target } }, web)).toBeNull()
  })
})
