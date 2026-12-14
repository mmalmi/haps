import { siteLinks } from './site-links'
export { HAPS_SOURCE_URL } from './site-links'

// One lookup for every read. Relays and Hashtree event indexes are both
// untrusted transport: Haps rules verify each event before it is shown.
// Relays: Haps defaults from hashtree-config plus the Iris public relays, which
// carry most current package heads.
export const RELAYS = [
  'wss://temp.iris.to',
  'wss://vault.iris.to',
  'wss://relay.primal.net',
  'wss://relay.damus.io',
  'wss://relay.ditto.pub',
  'wss://nos.lol',
  'wss://relay.snort.social',
]
export const BLOB_SERVERS = ['https://cdn.iris.to', 'https://blossom.primal.net']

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
