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
import { matchesPointer, type Release, type ReleasePointer, type SourceInfo } from './model'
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

export interface SnapshotSelection {
  package?: string
  version?: Version | string
  platform?: string
}

export function nhashPath(nhash: string, selection?: SnapshotSelection) {
  ensure(SAFE_NHASH.test(nhash), 'immutable package hash must be an nhash')
  nhashDecode(nhash)
  const params = new URLSearchParams()
  if (selection?.package) {
    safeName(selection.package)
    params.set('package', selection.package)
  }
  if (selection?.version) {
    const raw = typeof selection.version === 'string' ? selection.version : selection.version.raw
    ensure(SAFE_VERSION.test(raw), 'version cannot be used in a snapshot link')
    params.set('version', raw)
  }
  if (selection?.platform) {
    params.set('platform', selection.platform)
  }
  const query = params.toString()
  return routeHref(query ? `/${nhash}?${query}` : `/${nhash}`)
}

export interface SourceLinks {
  repo?: string
  commit?: string
}

/** Web URLs for a verified release's Git repository and pinned commit. */
export function sourceLinks(source: Pick<SourceInfo, 'git' | 'rev'>): SourceLinks {
  const git = source.git.trim()
  const rev = source.rev.trim()
  if (git.startsWith('htree://')) {
    const rest = git.slice('htree://'.length).replace(/\/+$/, '')
    if (!rest) return {}
    const repo = `https://git.iris.to/#/${rest}`
    const segments = rest.split('/').filter(Boolean)
    // Iris Git's CommitView matches #/:npub/:treeName(...)?commit=<rev>.
    const commit =
      segments.length >= 2 && segments[0].startsWith('npub1') && rev
        ? `${repo}?commit=${encodeURIComponent(rev)}`
        : undefined
    return { repo, commit }
  }
  if (git.startsWith('https://')) {
    let url: URL
    try {
      url = new URL(git)
    } catch {
      return {}
    }
    const cleanPath = url.pathname.replace(/\/+$/, '').replace(/\.git$/i, '')
    const segments = cleanPath.split('/').filter(Boolean)
    const host = url.hostname.toLowerCase()
    let commit: string | undefined
    if (rev && segments.length >= 2) {
      if (host === 'github.com' || host === 'codeberg.org') {
        commit = `https://${url.host}${cleanPath}/commit/${encodeURIComponent(rev)}`
      } else if (host === 'gitlab.com') {
        commit = `https://${url.host}${cleanPath}/-/commit/${encodeURIComponent(rev)}`
      } else if (host === 'bitbucket.org') {
        commit = `https://${url.host}${cleanPath}/commits/${encodeURIComponent(rev)}`
      }
    }
    return { repo: git, commit }
  }
  return {}
}

// Open the verified publisher's game page on Iris Games (clean path on web,
// hash route on Drive gateways where static hosting has no path rewrites).
// A cached release may have been loaded for a different head, so recheck it here.
export function gamePlayUrl(publisher: string, name: string, pointer: ReleasePointer, release: Release, url: URL) {
  if (pointer.target !== GAME_TARGET || !matchesPointer(pointer, release, publisher, name)) return null
  ensure(/^[0-9a-f]{64}$/.test(publisher), 'publisher must be a hex public key')
  safeName(name)
  const links = siteLinks(url)
  const drive = url.hostname.endsWith('.iris.localhost')
  return `${links.gamesOrigin}${drive ? '/#' : ''}/${npubEncode(publisher)}/${name}`
}

/** Direct immutable / CHK-encrypted play link on Iris Games (zero Nostr relay lookup). */
export function directGamePlayUrl(release: Release, url: URL) {
  if (release.package.target !== GAME_TARGET) return null
  const pin = nhashEncode(toCid(release.manifest))
  return `${siteLinks(url).gamesOrigin}/#/${pin}`
}
