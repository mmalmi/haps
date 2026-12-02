// Strict SemVer 2.0 parsing and ordering, matching the Rust `semver` crate used by
// Haps: no leading `v`, no leading zeros in numeric core or pre-release parts, and
// build metadata participates in ordering after pre-release.
import { HapsValidationError } from './validate'

export interface Version {
  major: bigint
  minor: bigint
  patch: bigint
  pre: string[]
  build: string[]
  raw: string
}

const NUMERIC = /^(0|[1-9][0-9]*)$/
const IDENT = /^[0-9A-Za-z-]+$/
const MAX = (1n << 64n) - 1n

function numeric(part: string) {
  if (!NUMERIC.test(part)) throw new HapsValidationError(`invalid version number: ${part}`)
  const value = BigInt(part)
  if (value > MAX) throw new HapsValidationError('version number overflows u64')
  return value
}

export function parseVersion(raw: unknown): Version {
  if (typeof raw !== 'string') throw new HapsValidationError('version must be a string')
  const plus = raw.indexOf('+')
  const withoutBuild = plus === -1 ? raw : raw.slice(0, plus)
  const buildText = plus === -1 ? '' : raw.slice(plus + 1)
  const dash = withoutBuild.indexOf('-')
  const core = dash === -1 ? withoutBuild : withoutBuild.slice(0, dash)
  const preText = dash === -1 ? '' : withoutBuild.slice(dash + 1)
  const parts = core.split('.')
  if (parts.length !== 3) throw new HapsValidationError(`invalid version: ${raw}`)
  const pre = dash === -1 ? [] : preText.split('.')
  for (const id of pre) {
    if (!IDENT.test(id)) throw new HapsValidationError(`invalid pre-release: ${raw}`)
    if (/^[0-9]+$/.test(id) && !NUMERIC.test(id)) throw new HapsValidationError(`leading zero in pre-release: ${raw}`)
  }
  const build = plus === -1 ? [] : buildText.split('.')
  for (const id of build) if (!IDENT.test(id)) throw new HapsValidationError(`invalid build metadata: ${raw}`)
  return { major: numeric(parts[0]), minor: numeric(parts[1]), patch: numeric(parts[2]), pre, build, raw }
}

const isNumber = (id: string) => /^[0-9]+$/.test(id)

function compareIdentifiers(a: string[], b: string[]) {
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    const x = a[i]
    const y = b[i]
    if (x === y) continue
    const xn = isNumber(x)
    const yn = isNumber(y)
    if (xn && yn) {
      const delta = BigInt(x) - BigInt(y)
      if (delta !== 0n) return delta < 0n ? -1 : 1
      // Build metadata may keep leading zeros; the semver crate orders by length next.
      return x.length < y.length ? -1 : 1
    }
    if (xn !== yn) return xn ? -1 : 1
    return x < y ? -1 : 1
  }
  return Math.sign(a.length - b.length)
}

export function compareVersions(a: Version, b: Version): number {
  for (const key of ['major', 'minor', 'patch'] as const) {
    if (a[key] !== b[key]) return a[key] < b[key] ? -1 : 1
  }
  if (a.pre.length === 0 && b.pre.length > 0) return 1
  if (a.pre.length > 0 && b.pre.length === 0) return -1
  const pre = compareIdentifiers(a.pre, b.pre)
  if (pre !== 0) return pre
  if (a.build.length === 0 || b.build.length === 0) return Math.sign(a.build.length - b.build.length)
  return compareIdentifiers(a.build, b.build)
}

export const isStable = (version: Version) => version.pre.length === 0
