import { siteLinks } from './site-links'
export { HAPS_SOURCE_URL } from './site-links'

// One lookup for every read. Relays and Hashtree event indexes are both
// untrusted transport: Haps rules verify each event before it is shown.
// Relays: Haps defaults from hashtree-config plus the Iris public relays, which
// carry most current package heads.
export const DEFAULT_RELAYS = [
  'wss://temp.iris.to',
  'wss://vault.iris.to',
  'wss://relay.primal.net',
  'wss://relay.damus.io',
  'wss://relay.ditto.pub',
  'wss://nos.lol',
  'wss://relay.snort.social',
] as const

export const DEFAULT_BLOB_SERVERS = ['https://cdn.iris.to', 'https://blossom.primal.net'] as const

type EnvRecord = Record<string, unknown>

function parseConfiguredUrls(
  raw: unknown,
  defaults: readonly string[],
  allowedProtocols: readonly string[],
  stripTrailingSlash: boolean,
): string[] {
  // Undefined means unset: preserve public defaults. An explicit string
  // (including "") is honored verbatim and never falls back to defaults.
  if (typeof raw !== 'string') return [...defaults]
  const trimmed = raw.trim()
  if (trimmed.length === 0) return []
  const urls: string[] = []
  const seen = new Set<string>()
  for (const entry of trimmed.split(',')) {
    const candidate = entry.trim()
    if (!candidate) continue
    try {
      const parsed = new URL(candidate)
      if (!allowedProtocols.includes(parsed.protocol)) continue
      const normalized = stripTrailingSlash ? candidate.replace(/\/+$/, '') : candidate
      if (!seen.has(normalized)) {
        seen.add(normalized)
        urls.push(normalized)
      }
    } catch {
      // Ignore malformed URL entries.
    }
  }
  return urls
}

function readPublicEnv(): EnvRecord {
  const env = import.meta.env as EnvRecord | undefined
  return {
    VITE_NOSTR_RELAYS: env?.VITE_NOSTR_RELAYS,
    VITE_BLOSSOM_SERVERS: env?.VITE_BLOSSOM_SERVERS,
  }
}

export function resolveRelays(env: EnvRecord = readPublicEnv()): string[] {
  return parseConfiguredUrls(env.VITE_NOSTR_RELAYS, DEFAULT_RELAYS, ['wss:', 'ws:'], false)
}

export function resolveBlobServers(env: EnvRecord = readPublicEnv()): string[] {
  return parseConfiguredUrls(env.VITE_BLOSSOM_SERVERS, DEFAULT_BLOB_SERVERS, ['https:', 'http:'], true)
}

export const RELAYS = resolveRelays()
export const BLOB_SERVERS = resolveBlobServers()

/** Sirius Business Ltd: the social starting point of a fresh Haps install. */
export const DEFAULT_STARTING_POINT = '336f319763657d6b0e65a5b5876719e8c8dcdcf9396852be71ee26b73368b29b'
export const DEFAULT_STARTING_POINT_NAME = 'Sirius Business Ltd'

export const CATALOG_ORIGIN = 'https://appstore.iris.to'
const links = siteLinks(typeof location === 'undefined' ? new URL(CATALOG_ORIGIN) : location)
export const SPA_ENTRY = links.portable ? '/index.html' : '/'
export const INSTALL_PATH = links.install
export const SOCIAL_ORIGIN = 'https://social.iris.to'
export const HAPS_PUBLISH_URL = links.publish
export const ZAPSTORE_RELAY = 'wss://relay.zapstore.dev'
