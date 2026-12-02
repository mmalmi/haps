// Install commands follow the Haps CLI contract (`haps install --help`):
// an explicit publisher selects the package without a chooser, `--version`
// selects the version, and `--release` requires that exact signed release event,
// which also fixes the platform. Haps still applies its signature, warning,
// mute and audit checks locally when the command runs.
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

export function installCommand({ publisher, name, version, releaseId }: InstallSelection) {
  ensure(/^[0-9a-f]{64}$/.test(publisher), 'publisher must be a hex public key')
  safeName(name)
  const raw = typeof version === 'string' ? version : version.raw
  // Strict SemVer has no shell metacharacters; refuse anything else outright.
  ensure(SAFE_VERSION.test(raw), 'version cannot be used in a command')
  ensure(isCanonicalEventId(releaseId), 'release must be a canonical event ID')
  return `haps install ${npubEncode(publisher)}/${name} --version ${raw} --release ${noteEncode(releaseId)}`
}

export function packagePath(publisher: string, name: string) {
  return `/${npubEncode(publisher)}/${name}`
}

export function releasePath(publisher: string, name: string, version: Version | string, target?: string) {
  const raw = typeof version === 'string' ? version : version.raw
  const base = `${packagePath(publisher, name)}/${encodeURIComponent(raw)}`
  return target ? `${base}?platform=${encodeURIComponent(target)}` : base
}
