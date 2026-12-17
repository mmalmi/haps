// Signed package heads (kind 32267) and releases (kind 30078), ported from
// src/model.rs, src/model/desktop_tag.rs, src/package_head.rs and src/discovery.rs.
import { verifyEvent, type Event } from 'nostr-tools/pure'
import { parseVersion, type Version } from './semver'
import {
  byteLength,
  ensure,
  HapsValidationError,
  hasControl,
  isCanonicalEventId,
  object,
  parseCid,
  parsePublicKey,
  safeName,
  safePath,
  string,
  tagValue,
  validateLocation,
} from './validate'

export const APP_KIND = 30078
export const SOFTWARE_KIND = 32267
export const MAX_METADATA = 8 * 1024 * 1024
export const MAX_SOFTWARE_CONTENT = 16_384
const MAX_RELEASE_POINTERS = 64
const WINDOWS_DESKTOP_TAG = 'haps/windows-desktop-v1'
const RELEASE_META_TAG = 'haps/release-meta-v1'
const MAX_RELEASE_META_BYTES = 16 * 1024
const MAX_RELEASE_ASSETS = 32
const MAX_NOTES_BYTES = 8 * 1024
const MAX_PACKAGE_BYTES = 8 * 1024 * 1024 * 1024
const VALID_ASSET_KINDS = new Set([
  'binary',
  'app-bundle',
  'appimage',
  'binary-archive',
  'deb',
  'rpm',
  'nsis',
  'msi',
  'archive',
])

export interface DesktopEntry {
  name: string
  command: string
  icon: string
  uri_schemes: string[]
}
export interface SourceInfo {
  git: string
  rev: string
}
export interface Dependency {
  package: string
  release: string
}
export interface PackageSpec {
  name: string
  version: Version
  target: string
  description: string
  commands: Record<string, string>
  dependencies: Dependency[]
  source?: SourceInfo
  app?: string
  desktop?: DesktopEntry
}
export interface ReleaseAsset {
  name: string
  cid: string
  size: number
  kind?: string
  targets: string[]
  executable?: string
}
export interface ReleaseMeta {
  tag?: string
  channel?: string
  notes?: string
  published_at?: number
  min_version?: string
  assets: ReleaseAsset[]
}
export interface Release {
  event: Event
  package: PackageSpec
  manifest: string
  meta?: ReleaseMeta
}
export interface ReleasePointer {
  id: string
  cid: string
  version: Version
  target: string
}
export interface PackageHead {
  description: string
  payload: string
  card: string
  releases: ReleasePointer[]
}
export interface Announcement {
  event: Event
  author: string
  name: string
  head: PackageHead
}

export function verifySigned(event: Event) {
  ensure(event && typeof event === 'object', 'event must be an object')
  ensure(verifyEvent(structuredCloneEvent(event)), 'invalid Nostr event signature or ID')
}

// nostr-tools caches verification on the object; verify a clean copy so a
// pre-marked object cannot skip the check.
function structuredCloneEvent(event: Event): Event {
  return {
    id: event.id,
    pubkey: event.pubkey,
    created_at: event.created_at,
    kind: event.kind,
    tags: event.tags,
    content: event.content,
    sig: event.sig,
  }
}

function parseDesktop(value: unknown): DesktopEntry {
  const record = object(value, ['name', 'command', 'icon', 'uri_schemes'], ['name', 'command', 'icon'], 'desktop entry')
  const schemes = record.uri_schemes === undefined ? [] : record.uri_schemes
  ensure(Array.isArray(schemes) && schemes.every((s) => typeof s === 'string'), 'uri_schemes must be strings')
  return {
    name: string(record.name, 'desktop name'),
    command: string(record.command, 'desktop command'),
    icon: string(record.icon, 'desktop icon'),
    uri_schemes: schemes as string[],
  }
}

function parseSpec(value: unknown): PackageSpec {
  const record = object(
    value,
    ['name', 'version', 'target', 'description', 'commands', 'dependencies', 'source', 'app', 'desktop'],
    ['name', 'version', 'target', 'description'],
    'package',
  )
  // serde `default` applies only to a missing field; an explicit null is invalid.
  const commands = record.commands === undefined ? {} : record.commands
  ensure(commands !== null && typeof commands === 'object' && !Array.isArray(commands), 'commands must be a map')
  for (const path of Object.values(commands)) ensure(typeof path === 'string', 'command paths must be strings')
  const dependencies = record.dependencies === undefined ? [] : record.dependencies
  ensure(Array.isArray(dependencies), 'dependencies must be a list')
  let source: SourceInfo | undefined
  if (record.source !== undefined && record.source !== null) {
    const s = object(record.source, ['git', 'rev'], ['git', 'rev'], 'source')
    source = { git: string(s.git, 'source git'), rev: string(s.rev, 'source rev') }
  }
  return {
    name: string(record.name, 'name'),
    version: parseVersion(record.version),
    target: string(record.target, 'target'),
    description: string(record.description, 'description'),
    commands: commands as Record<string, string>,
    dependencies: dependencies.map((d) => {
      const dep = object(d, ['package', 'release'], ['package', 'release'], 'dependency')
      return { package: string(dep.package, 'dependency package'), release: string(dep.release, 'dependency release') }
    }),
    source,
    app: record.app === undefined || record.app === null ? undefined : string(record.app, 'app'),
    desktop: record.desktop === undefined || record.desktop === null ? undefined : parseDesktop(record.desktop),
  }
}

export function dependencyIdentity(dependency: Dependency) {
  const slash = dependency.package.indexOf('/')
  ensure(slash !== -1, 'dependency must use publisher/package')
  const name = dependency.package.slice(slash + 1)
  safeName(name)
  return `${parsePublicKey(dependency.package.slice(0, slash))}/${name}`
}

function validateSource(source: SourceInfo) {
  ensure(byteLength(source.git) <= 2048, 'source URL is too long')
  ensure(
    ['https://', 'htree://', 'file://'].some((prefix) => source.git.startsWith(prefix)),
    'source must use an https://, htree://, or file:// Git URL',
  )
  let url: URL
  try {
    url = new URL(source.git)
  } catch {
    throw new HapsValidationError('invalid source URL')
  }
  const scheme = url.protocol.slice(0, -1)
  ensure(
    scheme === 'file' || (!source.git.slice(scheme.length + 3).startsWith('/') && url.hostname !== ''),
    'source URL is missing a host',
  )
  ensure(
    url.username === '' && url.password === '' && !source.git.includes('?') && !source.git.includes('#'),
    'source URL cannot contain credentials, query, or fragment',
  )
  ensure(
    (source.rev.length === 40 || source.rev.length === 64) && /^[0-9a-fA-F]+$/.test(source.rev),
    'source revision must be a full Git commit hash',
  )
}

const RESERVED_SCHEMES = ['http', 'https', 'file', 'ftp', 'mailto', 'shell', 'ms-settings', 'javascript', 'data']

/** `PackageSpec::validate`. */
export function validateSpec(spec: PackageSpec) {
  safeName(spec.name)
  safeName(spec.target)
  ensure(spec.version.raw.length <= 100, 'version is too long')
  ensure(byteLength(spec.description) <= 4096, 'description is too long')
  ensure(Object.keys(spec.commands).length <= 100, 'too many commands')
  ensure(spec.dependencies.length <= 64, 'too many dependencies')
  const identities = new Set<string>()
  for (const dependency of spec.dependencies) {
    const identity = dependencyIdentity(dependency)
    ensure(isCanonicalEventId(dependency.release), 'dependency release must be a lowercase hexadecimal event ID')
    ensure(!identities.has(identity), 'duplicate dependency identity')
    identities.add(identity)
  }
  if (spec.source) validateSource(spec.source)
  if (spec.app !== undefined) {
    safePath(spec.app)
    ensure(spec.app.endsWith('.app') && spec.target.endsWith('apple-darwin'), 'app must identify a macOS .app bundle')
  }
  const windows = spec.target.endsWith('-windows-msvc')
  if (spec.desktop) {
    const desktop = spec.desktop
    ensure(spec.target.includes('-linux-') || windows, 'desktop entries require a Linux or Windows target')
    ensure(
      desktop.name.trim() !== '' && byteLength(desktop.name) <= 200 && !hasControl(desktop.name),
      'invalid desktop name',
    )
    ensure(Object.hasOwn(spec.commands, desktop.command), 'desktop command is not declared')
    ensure(desktop.uri_schemes.length === 0 || windows, 'URI schemes currently require Windows')
    if (windows) ensure(spec.commands[desktop.command].endsWith('.exe'), 'Windows desktop command must be an EXE')
    const schemes = new Set<string>()
    for (const scheme of desktop.uri_schemes) {
      ensure(
        scheme.length >= 2 && scheme.length <= 64 && /^[a-z][a-z0-9-]*$/.test(scheme) && !schemes.has(scheme),
        'invalid or duplicate URI scheme',
      )
      schemes.add(scheme)
      ensure(!RESERVED_SCHEMES.includes(scheme), 'reserved URI scheme')
    }
    safePath(desktop.icon)
    ensure(
      (spec.target.includes('-linux-') && (desktop.icon.endsWith('.png') || desktop.icon.endsWith('.svg'))) ||
        (windows && desktop.icon.endsWith('.ico')),
      'desktop icon must be PNG/SVG on Linux or ICO on Windows',
    )
  }
  for (const [name, path] of Object.entries(spec.commands)) {
    safeName(name)
    safePath(path)
  }
}

export const releaseTag = (spec: Pick<PackageSpec, 'name' | 'version' | 'target'>) =>
  `haps/release/${spec.name}/${spec.version.raw}/${spec.target}`

function isValidReleaseVersion(raw: string): boolean {
  const trimmed = raw.startsWith('v') ? raw.slice(1) : raw
  try {
    parseVersion(trimmed)
    return true
  } catch {
    // Fall through to YYYY.M.D.N calendar revision syntax.
  }
  const match = /^(\d{4})\.(\d{1,2})\.(\d{1,2})\.([1-9]\d*)$/.exec(trimmed)
  if (!match) return false
  const year = Number(match[1])
  const month = Number(match[2])
  const day = Number(match[3])
  return year >= 2000 && year <= 9999 && month >= 1 && month <= 12 && day >= 1 && day <= 31
}

function parseReleaseMeta(event: Event): ReleaseMeta | undefined {
  const extensions = event.tags.filter((tag) => tag[0] === RELEASE_META_TAG)
  ensure(extensions.length <= 1, 'duplicate release metadata extension')
  if (extensions.length === 0) return undefined
  const fields = extensions[0]
  ensure(fields.length === 2, 'malformed release metadata extension')
  ensure(byteLength(fields[1]) <= MAX_RELEASE_META_BYTES, 'release metadata extension exceeds limit')
  let parsed: unknown
  try {
    parsed = JSON.parse(fields[1])
  } catch {
    throw new HapsValidationError('invalid release metadata extension')
  }
  const record = object(
    parsed,
    ['tag', 'channel', 'notes', 'published_at', 'min_version', 'assets'],
    [],
    'release metadata',
  )
  const meta: ReleaseMeta = { assets: [] }
  if (record.tag !== undefined) {
    const tag = string(record.tag, 'tag')
    ensure(
      tag !== '' && tag.trim() === tag && byteLength(tag) <= 100 && !hasControl(tag) && isValidReleaseVersion(tag),
      'invalid release metadata tag',
    )
    meta.tag = tag
  }
  if (record.channel !== undefined) {
    const channel = string(record.channel, 'channel')
    ensure(byteLength(channel) <= 64, 'release channel is too long')
    safeName(channel)
    meta.channel = channel
  }
  if (record.notes !== undefined) {
    const notes = string(record.notes, 'notes')
    ensure(
      byteLength(notes) <= MAX_NOTES_BYTES &&
        ![...notes].some((c) => hasControl(c) && c !== '\n' && c !== '\r' && c !== '\t'),
      'invalid release notes',
    )
    meta.notes = notes
  }
  if (record.published_at !== undefined) {
    ensure(
      typeof record.published_at === 'number' && Number.isSafeInteger(record.published_at) && record.published_at >= 0,
      'invalid release published_at timestamp',
    )
    meta.published_at = record.published_at
  }
  if (record.min_version !== undefined) {
    const minVersion = string(record.min_version, 'min_version')
    ensure(
      minVersion !== '' &&
        minVersion.trim() === minVersion &&
        byteLength(minVersion) <= 100 &&
        !hasControl(minVersion) &&
        isValidReleaseVersion(minVersion),
      'invalid release min_version',
    )
    meta.min_version = minVersion
  }
  if (record.assets !== undefined) {
    ensure(Array.isArray(record.assets), 'release assets must be a list')
    ensure(record.assets.length <= MAX_RELEASE_ASSETS, 'too many release metadata assets')
    const names = new Set<string>()
    for (const item of record.assets) {
      const asset = object(item, ['name', 'cid', 'size', 'kind', 'targets', 'executable'], ['name', 'cid', 'size'], 'release asset')
      const name = string(asset.name, 'asset name')
      ensure(!name.includes('/') && name.trim() === name, 'release asset name must be a single file name')
      safePath(name)
      const lower = name.toLowerCase()
      ensure(!names.has(lower), `duplicate release metadata asset: ${name}`)
      names.add(lower)
      const cid = string(asset.cid, 'asset cid')
      parseCid(cid)
      ensure(
        typeof asset.size === 'number' && Number.isSafeInteger(asset.size) && asset.size >= 0 && asset.size <= MAX_PACKAGE_BYTES,
        'release asset size invalid',
      )
      let kind: string | undefined
      if (asset.kind !== undefined) {
        kind = string(asset.kind, 'asset kind')
        ensure(VALID_ASSET_KINDS.has(kind), `unknown release asset kind: ${kind}`)
      }
      const targetsRaw = asset.targets === undefined ? [] : asset.targets
      ensure(Array.isArray(targetsRaw) && targetsRaw.length <= 16, 'invalid asset targets')
      const targets: string[] = []
      const seenTargets = new Set<string>()
      for (const target of targetsRaw) {
        const value = string(target, 'asset target')
        safeName(value)
        ensure(!seenTargets.has(value), 'duplicate asset target')
        seenTargets.add(value)
        targets.push(value)
      }
      let executable: string | undefined
      if (asset.executable !== undefined) {
        executable = string(asset.executable, 'asset executable')
        safePath(executable)
      }
      meta.assets.push({
        name,
        cid,
        size: asset.size,
        ...(kind !== undefined ? { kind } : {}),
        targets,
        ...(executable !== undefined ? { executable } : {}),
      })
    }
  }
  ensure(
    meta.tag !== undefined ||
      meta.channel !== undefined ||
      meta.notes !== undefined ||
      meta.published_at !== undefined ||
      meta.min_version !== undefined ||
      meta.assets.length > 0,
    'release metadata extension is empty',
  )
  return meta
}

/** `Release::verify`. */
export function verifyRelease(event: Event): Release {
  ensure(typeof event?.content === 'string' && byteLength(event.content) <= MAX_METADATA, 'event exceeds metadata limit')
  verifySigned(event)
  ensure(event.kind === APP_KIND, 'unexpected Nostr event kind')
  let content: unknown
  try {
    content = JSON.parse(event.content)
  } catch {
    throw new HapsValidationError('release content is not JSON')
  }
  const data = object(content, ['schema', 'package', 'manifest'], ['schema', 'package', 'manifest'], 'release')
  ensure(string(data.schema, 'schema') === 'haps.release.v1', 'unsupported release schema')
  const spec = parseSpec(data.package)
  // desktop_tag::hydrate
  const extensions = event.tags.filter((tag) => tag[0] === WINDOWS_DESKTOP_TAG)
  ensure(extensions.length <= 1, 'duplicate Windows desktop extension')
  if (extensions.length === 1) {
    const fields = extensions[0]
    ensure(fields.length === 2, 'malformed Windows desktop extension')
    ensure(byteLength(fields[1]) <= 16 * 1024, 'Windows desktop extension exceeds limit')
    ensure(spec.target.endsWith('-windows-msvc'), 'Windows desktop extension requires a Windows target')
    ensure(!spec.desktop, 'desktop metadata occurs in both release content and extension')
    try {
      spec.desktop = parseDesktop(JSON.parse(fields[1]))
    } catch {
      throw new HapsValidationError('invalid Windows desktop extension')
    }
  } else {
    ensure(!spec.target.endsWith('-windows-msvc') || !spec.desktop, 'Windows desktop metadata must use the signed extension')
  }
  validateSpec(spec)
  ensure(tagValue(event.tags, 'd') === releaseTag(spec), 'release tag does not match package')
  const manifest = string(data.manifest, 'manifest')
  parseCid(manifest)
  const meta = parseReleaseMeta(event)
  return { event, package: spec, manifest, ...(meta !== undefined ? { meta } : {}) }
}

function parseHead(content: string): PackageHead {
  let value: unknown
  try {
    value = JSON.parse(content)
  } catch {
    throw new HapsValidationError('package head is not JSON')
  }
  const record = object(value, ['schema', 'description', 'payload', 'card', 'releases'], ['schema', 'description', 'payload', 'card', 'releases'], 'package head')
  ensure(string(record.schema, 'schema') === 'haps.package-head.v1', 'unsupported package head')
  ensure(Array.isArray(record.releases), 'releases must be a list')
  const head: PackageHead = {
    description: string(record.description, 'description'),
    payload: string(record.payload, 'payload'),
    card: string(record.card, 'card'),
    releases: record.releases.map((item) => {
      const pointer = object(item, ['id', 'cid', 'version', 'target'], ['id', 'cid', 'version', 'target'], 'release pointer')
      return {
        id: string(pointer.id, 'release id'),
        cid: string(pointer.cid, 'release cid'),
        version: parseVersion(pointer.version),
        target: string(pointer.target, 'release target'),
      }
    }),
  }
  // PackageHead::validate
  validateLocation(head.payload)
  if (head.payload.startsWith('htree://')) {
    ensure(head.payload.startsWith('htree://nhash'), 'package payload must use an immutable Hashtree hash')
  }
  parseCid(head.card)
  ensure(head.releases.length > 0 && head.releases.length <= MAX_RELEASE_POINTERS, 'package head requires 1–64 release pointers')
  const coordinates = new Set<string>()
  for (const release of head.releases) {
    ensure(isCanonicalEventId(release.id), 'invalid release event ID')
    parseCid(release.cid)
    const coordinate = `${release.version.raw}#${release.target}`
    ensure(!coordinates.has(coordinate), 'duplicate release coordinate')
    coordinates.add(coordinate)
    ensure(release.target.length > 0 && byteLength(release.target) <= 128, 'invalid release target')
  }
  return head
}

/**
 * `Announcement::verify` for direct package heads. Legacy catalog-location
 * announcements carry no release list and are not shown in the web catalog.
 */
export function verifyAnnouncement(event: Event): Announcement {
  verifySigned(event)
  ensure(
    event.kind === SOFTWARE_KIND && typeof event.content === 'string' && byteLength(event.content) <= MAX_SOFTWARE_CONTENT,
    'invalid software announcement',
  )
  const name = tagValue(event.tags, 'd')
  safeName(name)
  ensure(event.tags.some((tag) => tag[0] === 'haps_head'), 'not a direct Haps package head')
  ensure(tagValue(event.tags, 'haps_head') === '1', 'unsupported package head tag')
  const head = parseHead(event.content)
  ensure(tagValue(event.tags, 'name') !== '', 'missing software name')
  return { event, author: event.pubkey, name, head }
}

/** Kind-32267 events from other software ecosystems share the kind. */
export const isHapsHeadEvent = (event: Event) =>
  event.kind === SOFTWARE_KIND && event.tags.some((tag) => tag[0] === 'haps_head')

/** True when a kind-32267 replaceable event explicitly represents a null/deleted tombstone. */
export function isDeletedSoftwareEvent(event: Event): boolean {
  if (
    event.kind !== SOFTWARE_KIND ||
    typeof event.content !== 'string' ||
    byteLength(event.content) > MAX_SOFTWARE_CONTENT ||
    !Array.isArray(event.tags) ||
    event.tags.length > 100
  ) {
    return false
  }
  const dTags = event.tags.filter((tag) => tag[0] === 'd')
  if (dTags.length !== 1 || typeof dTags[0][1] !== 'string' || !dTags[0][1]) return false
  if (event.tags.some((t) => t[0] === 'deleted' && t[1] !== '0' && t[1] !== 'false')) return true
  const trimmed = event.content.trim()
  if (!trimmed || trimmed === '{}') {
    const hasAndroidApp =
      event.tags.some((t) => t[0] === 'name' && typeof t[1] === 'string' && t[1].trim() !== '') &&
      event.tags.some((t) => t[0] === 'f' && typeof t[1] === 'string' && t[1].startsWith('android-'))
    const hasLegacyCatalog = event.tags.some(
      (t) => t[0] === 'haps_catalog' && typeof t[1] === 'string' && t[1].trim() !== '',
    )
    return !hasAndroidApp && !hasLegacyCatalog
  }
  if (trimmed === 'null') return true
  try {
    const parsed = JSON.parse(trimmed)
    if (parsed === null) return true
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      const rec = parsed as Record<string, unknown>
      if (rec.deleted === true) return true
      if (rec.schema === 'haps.package-head.v1' && Array.isArray(rec.releases) && rec.releases.length === 0) {
        return true
      }
    }
  } catch {
    return false
  }
  return false
}

/** `PackageHead::matches_verified_release`. */
export function matchesPointer(pointer: ReleasePointer, release: Release, author: string, name: string) {
  return (
    release.event.id === pointer.id &&
    release.event.pubkey === author &&
    release.package.name === name &&
    release.package.version.raw === pointer.version.raw &&
    release.package.target === pointer.target
  )
}

/** Discovery ordering for addressable events: newest timestamp, then lowest ID. */
export const newerEvent = (a: Event, b: Event) =>
  a.created_at > b.created_at || (a.created_at === b.created_at && a.id < b.id)
