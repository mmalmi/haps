// Install commands follow the Haps CLI contract (`haps install --help`):
// an explicit publisher selects the package without a chooser, `--version`
// selects the version, and `--release` requires that exact signed release event,
// which also fixes the platform. Haps still applies its signature, warning,
// mute and audit checks locally when the command runs.
import { nhashDecode, nhashEncode } from '@hashtree/core'
import { toCid } from '../net/hashtree'
import { routeHref } from '../router.svelte'
import { siteLinks } from '../site-links'
import { GAME_TARGET } from './platforms'
import { matchesPointer, type Release, type ReleasePointer } from './model'
import { noteEncode, npubEncode } from 'nostr-tools/nip19'
import type { Version } from './semver'
import { ensure, isCanonicalEventId, safeName } from './validate'

export interface InstallSelection {
  publisher: string // hex public key
  name: string
  version: Version | string
  releaseId: string
}

const SAFE_VERSION = /^[0-9A-Za-z.+-]{1,100}$/
const SAFE_NHASH = /^nhash1[a-z0-9]{1,220}$/

export function installCommand({ publisher, name, version, releaseId }: InstallSelection) {
  ensure(/^[0-9a-f]{64}$/.test(publisher), 'publisher must be a hex public key')
  safeName(name)
  const raw = typeof version === 'string' ? version : version.raw
  // Strict SemVer has no shell metacharacters; refuse anything else outright.
  ensure(SAFE_VERSION.test(raw), 'version cannot be used in a command')
  ensure(isCanonicalEventId(releaseId), 'release must be a canonical event ID')
  return `haps install ${npubEncode(publisher)}/${name} --version ${raw} --release ${noteEncode(releaseId)}`
}

export function immutableInstallCommand(
  nhash: string,
  selection: InstallSelection,
  includeSelect = true,
) {
  ensure(SAFE_NHASH.test(nhash), 'immutable package hash must be an nhash')
  nhashDecode(nhash)
  ensure(/^[0-9a-f]{64}$/.test(selection.publisher), 'publisher must be a hex public key')
  safeName(selection.name)
  const raw = typeof selection.version === 'string' ? selection.version : selection.version.raw
  ensure(SAFE_VERSION.test(raw), 'version cannot be used in a command')
  ensure(isCanonicalEventId(selection.releaseId), 'release must be a canonical event ID')
  const select = includeSelect ? ` --select ${npubEncode(selection.publisher)}/${selection.name}` : ''
  return `haps install ${nhash}${select} --version ${raw} --release ${noteEncode(selection.releaseId)}`
}

export function publisherPath(publisher: string) {
  return routeHref(`/${npubEncode(publisher)}`)
}

export function packagePath(publisher: string, name: string) {
  return routeHref(`/${npubEncode(publisher)}/${name}`)
}

export function releasePath(publisher: string, name: string, version: Version | string, target?: string) {
  const raw = typeof version === 'string' ? version : version.raw
  const base = `${packagePath(publisher, name)}/${encodeURIComponent(raw)}`
  return target ? `${base}?platform=${encodeURIComponent(target)}` : base
}

export function nhashPath(nhash: string) {
  ensure(SAFE_NHASH.test(nhash), 'immutable package hash must be an nhash')
  nhashDecode(nhash)
  return routeHref(`/${nhash}`)
}

// Match the CLI's game_play_tag. Only the signed manifest selects the file pin.
// A cached release may have been loaded for a different head, so recheck it here.
export function gamePlayUrl(publisher: string, name: string, pointer: ReleasePointer, release: Release, url: URL) {
  if (pointer.target !== GAME_TARGET || !matchesPointer(pointer, release, publisher, name)) return null
  safeName(name)
  const pin = nhashEncode(toCid(release.manifest))
  return `${siteLinks(url).gamesOrigin}/#/${npubEncode(publisher)}/${name}/play?nhash=${pin}`
}

/** Direct immutable / CHK-encrypted play link on Iris Games (zero Nostr relay lookup). */
export function directGamePlayUrl(release: Release, url: URL) {
  if (release.package.target !== GAME_TARGET) return null
  const pin = nhashEncode(toCid(release.manifest))
  return `${siteLinks(url).gamesOrigin}/#/${pin}`
}
