// Ports of the Haps metadata rules in src/model.rs, src/discovery.rs and
// src/dependencies.rs. Conformance vectors in tests/vectors are checked by both
// this module (vitest) and the Rust implementation (tests/catalog_web_vectors.rs).
import { nhashDecode } from '@hashtree/core'
import { decode as nip19Decode } from 'nostr-tools/nip19'

export class HapsValidationError extends Error {
  override name = 'HapsValidationError'
}

export function ensure(condition: unknown, message: string): asserts condition {
  if (!condition) throw new HapsValidationError(message)
}

const encoder = new TextEncoder()
/** Rust `str::len` counts UTF-8 bytes. */
export const byteLength = (value: string) => encoder.encode(value).length

const RESERVED = new Set(['CON', 'PRN', 'AUX', 'NUL', 'CONIN$', 'CONOUT$'])
// Rust `char::is_control` is the Unicode Cc category.
const CONTROL = /\p{Cc}/u

export function hasControl(value: string) {
  return CONTROL.test(value)
}

/** `safe_path`: portable relative paths on every OS. */
export function safePath(path: string) {
  ensure(typeof path === 'string', 'path must be a string')
  ensure(path.length > 0 && byteLength(path) <= 4096, 'invalid path length')
  for (const part of path.split('/')) {
    ensure(part !== '' && part !== '.' && part !== '..', `unsafe path: ${path}`)
    ensure(!part.endsWith('.') && !part.endsWith(' '), `non-portable path: ${path}`)
    ensure(![...part].some((c) => CONTROL.test(c) || '\\:<>"|?*'.includes(c)), `unsafe path: ${path}`)
    const base = part.split('.')[0].replace(/ +$/, '').toUpperCase()
    const device = base.length === 4 && (base.startsWith('COM') || base.startsWith('LPT')) && /[0-9]/.test(base[3])
    ensure(!RESERVED.has(base) && !device, `reserved path: ${path}`)
  }
}

/** `safe_name`: package names, command names and targets. */
export function safeName(name: string) {
  ensure(typeof name === 'string', 'name must be a string')
  ensure(name.length > 0 && name.length <= 100, 'invalid name length')
  ensure(/^[a-z0-9_-]+$/.test(name), 'names must use lowercase letters, digits, hyphens or underscores')
  safePath(name)
}

const HEX = /^[0-9a-fA-F]*$/
function hexBytes(value: string) {
  return value.length % 2 === 0 && HEX.test(value) ? value.length / 2 : -1
}

/**
 * `hashtree_core::Cid::parse` (0.3): `hash` or `hash:key`. Hashes are 32 bytes;
 * keys are a legacy 32-byte CHK key or a 33-byte mode-prefixed object key.
 */
export function parseCid(value: string): { hash: string; key?: string } {
  ensure(typeof value === 'string', 'CID must be a string')
  const [hash, key, extra] = value.split(':')
  ensure(extra === undefined, 'invalid CID')
  ensure(hexBytes(hash) === 32, 'invalid CID hash')
  if (key === undefined) return { hash: hash.toLowerCase() }
  const size = hexBytes(key)
  ensure(size === 32 || (size === 33 && ['01', '02'].includes(key.slice(0, 2))), 'invalid CID key')
  return { hash: hash.toLowerCase(), key: key.toLowerCase() }
}

/** `EventId::from_hex(x)?.to_hex() == x`: canonical lowercase event hash. */
export function isCanonicalEventId(value: unknown): value is string {
  return typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)
}

/** `nostr::PublicKey::parse`: 64 hex characters or an npub. Returns hex. */
export function parsePublicKey(value: string): string {
  ensure(typeof value === 'string', 'public key must be a string')
  if (/^[0-9a-fA-F]{64}$/.test(value)) return value.toLowerCase()
  try {
    const decoded = nip19Decode(value)
    if (decoded.type === 'npub') return decoded.data
  } catch {
    // Fall through to the validation error.
  }
  throw new HapsValidationError('invalid public key')
}

function parseUrl(value: string) {
  try {
    return new URL(value)
  } catch {
    throw new HapsValidationError('invalid URL')
  }
}

/** `discovery::validate_location`. */
export function validateLocation(location: string) {
  ensure(typeof location === 'string' && byteLength(location) <= 2048, 'catalog location too long')
  if (location.startsWith('htree://')) {
    if (location.startsWith('htree://nhash')) {
      try {
        nhashDecode(location.slice('htree://'.length))
      } catch {
        throw new HapsValidationError('invalid nhash location')
      }
    } else {
      // hashtree_client::Reference: htree://<npub or hex>/<tree name>
      const [owner, ...name] = location.slice('htree://'.length).split('/')
      parsePublicKey(owner)
      ensure(name.length > 0 && name.every((part) => part !== ''), 'invalid Hashtree reference')
    }
    return
  }
  const url = parseUrl(location)
  ensure(
    (url.protocol === 'https:' || url.protocol === 'http:') &&
      url.username === '' &&
      url.password === '' &&
      !location.includes('?') &&
      !location.includes('#'),
    'discovered catalog must be an HTTP or Hashtree URL without credentials',
  )
}

/** Reject fields that `#[serde(deny_unknown_fields)]` would reject. */
export function object(value: unknown, allowed: readonly string[], required: readonly string[], label: string) {
  ensure(value !== null && typeof value === 'object' && !Array.isArray(value), `${label} must be an object`)
  const record = value as Record<string, unknown>
  for (const key of Object.keys(record)) ensure(allowed.includes(key), `unknown field in ${label}: ${key}`)
  for (const key of required) ensure(key in record, `missing field in ${label}: ${key}`)
  return record
}

export function string(value: unknown, label: string): string {
  ensure(typeof value === 'string', `${label} must be a string`)
  return value
}

export function boolean(value: unknown, label: string): boolean {
  ensure(typeof value === 'boolean', `${label} must be a boolean`)
  return value
}

/** Exactly one tag named `name`, with exactly one value (`model::tag_value`). */
export function tagValue(tags: string[][], name: string): string {
  const matches = tags.filter((tag) => tag[0] === name)
  ensure(matches.length === 1 && matches[0].length === 2, `expected exactly one ${name} tag`)
  return matches[0][1]
}
