// Human names for Rust target triples, and a best-effort guess of the
// visitor's platform. The guess only preselects a tab; the command shown always
// names the exact release for the platform the visitor sees.

export const GAME_TARGET = 'iris-game-v1'

const OS_NAMES: [test: (t: string) => boolean, os: string][] = [
  [(t) => t.endsWith('-apple-darwin'), 'macOS'],
  [(t) => t.startsWith('android-') || /-linux-androideabi$|-linux-android$/.test(t), 'Android'],
  [(t) => t.includes('-linux-'), 'Linux'],
  [(t) => t.endsWith('-windows-msvc') || t.endsWith('-windows-gnu'), 'Windows'],
]

export type OsFamily = 'macOS' | 'Linux' | 'Windows' | 'Android' | 'Other'

export const PLATFORM_ICON = { macOS: 'apple', Linux: 'linux', Windows: 'windows', Android: 'android', Other: 'box' } as const

// Android ABIs as Zapstore lists them, such as android-arm64-v8a.
const ANDROID_ABI: Record<string, string> = { 'arm64-v8a': 'ARM64', 'armeabi-v7a': 'ARM', x86_64: 'x86-64', x86: 'x86' }

export function osFamily(target: string): OsFamily {
  return (OS_NAMES.find(([test]) => test(target))?.[1] as OsFamily | undefined) ?? 'Other'
}

export function architecture(target: string) {
  const os = osFamily(target)
  if (target.startsWith('android-')) return ANDROID_ABI[target.slice(8)] ?? target.slice(8)
  const arch = target.split('-')[0]
  if (os === 'Android') {
    if (/^armv[5-8]|^arm$|^thumbv7/.test(arch)) return 'ARM'
    if (/^i[3-6]86$/.test(arch)) return 'x86'
  }
  if (arch === 'aarch64') return os === 'macOS' ? 'Apple silicon' : 'ARM64'
  if (arch === 'x86_64') return os === 'macOS' ? 'Intel' : 'x86-64'
  return arch
}

export function platformName(target: string) {
  if (target === GAME_TARGET) return 'Browser game'
  const os = osFamily(target)
  if (os === 'Other') return target
  const libc = target.endsWith('-musl') ? ' (musl)' : ''
  return `${os} · ${architecture(target)}${libc}`
}

const ORDER: OsFamily[] = ['macOS', 'Linux', 'Windows', 'Android', 'Other']
export function comparePlatforms(a: string, b: string) {
  return ORDER.indexOf(osFamily(a)) - ORDER.indexOf(osFamily(b)) || a.localeCompare(b)
}

export interface VisitorPlatform {
  os: OsFamily
  arch?: 'aarch64' | 'x86_64'
}

/** Guess from the user agent; architecture is often unknown on desktop browsers. */
export function guessVisitorPlatform(userAgent: string, uaPlatform = ''): VisitorPlatform {
  const text = `${uaPlatform} ${userAgent}`
  if (/iPhone|iPad|iPod|CrOS/i.test(text)) return { os: 'Other' }
  const arch = /aarch64|arm64|armv8/i.test(text) ? 'aarch64' : /x86_64|x64|Win64|amd64/i.test(text) ? 'x86_64' : undefined
  if (/Android/i.test(text)) return { os: 'Android', arch }
  if (/Mac/i.test(text)) return { os: 'macOS', arch: arch === 'x86_64' ? 'x86_64' : 'aarch64' }
  if (/Windows/i.test(text)) return { os: 'Windows', arch: arch ?? 'x86_64' }
  if (/Linux|X11|CrOS/i.test(text)) return { os: 'Linux', arch: arch ?? 'x86_64' }
  return { os: 'Other' }
}

/** Pick the best matching target, preferring the visitor's OS and architecture. */
export function preferredTarget(targets: string[], visitor: VisitorPlatform): string | undefined {
  const sorted = [...targets].sort(comparePlatforms)
  const sameOs = sorted.filter((t) => osFamily(t) === visitor.os)
  return (
    sameOs.find((t) => visitor.arch && t.startsWith(`${visitor.arch}-`) && !t.endsWith('-musl')) ??
    sameOs.find((t) => !t.endsWith('-musl')) ??
    sameOs[0] ??
    sorted[0]
  )
}
