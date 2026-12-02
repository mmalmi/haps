import {
  DEFAULT_IMGPROXY_CONFIG,
  DEFAULT_IMGPROXY_SETTINGS,
  IMGPROXY_SETTINGS_STORAGE_KEY,
  loadImgProxySettings,
  normalizeImgProxySettings,
  resolveImgProxyUrl,
  saveImgProxySettings,
  type ImgProxyOptions,
  type ImgProxySettings,
  type ImgProxySettingsInput,
} from '@iris/svelte-ui/imgproxy'

const HEX = /^[0-9a-fA-F]+$/

export function validateImgProxyInput(input: ImgProxySettingsInput): { settings: ImgProxySettings; error?: string } {
  const rawUrl = typeof input?.url === 'string' ? input.url.trim() : ''
  if (rawUrl) {
    try {
      const parsed = new URL(rawUrl)
      const isLocal = parsed.hostname === 'localhost' || parsed.hostname === '127.0.0.1'
      if (parsed.protocol !== 'https:' && !(parsed.protocol === 'http:' && isLocal)) {
        return { settings: normalizeImgProxySettings(), error: 'Proxy URL must use https:// (or http://localhost).' }
      }
      if (parsed.username || parsed.password) {
        return { settings: normalizeImgProxySettings(), error: 'Proxy URL cannot contain credentials.' }
      }
    } catch {
      return { settings: normalizeImgProxySettings(), error: 'Enter a valid image proxy URL.' }
    }
  }
  const rawKey = typeof input?.key === 'string' ? input.key.trim() : ''
  if (rawKey && (rawKey.length % 2 !== 0 || !HEX.test(rawKey))) {
    return { settings: normalizeImgProxySettings(), error: 'Proxy key must be valid even-length hex.' }
  }
  const rawSalt = typeof input?.salt === 'string' ? input.salt.trim() : ''
  if (rawSalt && (rawSalt.length % 2 !== 0 || !HEX.test(rawSalt))) {
    return { settings: normalizeImgProxySettings(), error: 'Proxy salt must be valid even-length hex.' }
  }
  return {
    settings: normalizeImgProxySettings({
      ...input,
      url: rawUrl ? rawUrl.replace(/\/+$/, '') : DEFAULT_IMGPROXY_CONFIG.url,
      key: rawKey || DEFAULT_IMGPROXY_CONFIG.key,
      salt: rawSalt || DEFAULT_IMGPROXY_CONFIG.salt,
    }),
  }
}

function browserStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null
  } catch {
    return null
  }
}

class ImgProxyStore {
  settings = $state<ImgProxySettings>(loadImgProxySettings(browserStorage()))

  constructor() {
    if (typeof window === 'undefined') return
    window.addEventListener('storage', (event) => {
      if (event.key === IMGPROXY_SETTINGS_STORAGE_KEY) {
        this.settings = loadImgProxySettings(browserStorage())
      }
    })
  }

  /** Stable cache key for current proxy routing settings. */
  get cacheKey(): string {
    const s = this.settings
    return s.enabled ? `${s.url}|${s.key.slice(0, 8)}|${s.salt.slice(0, 8)}|${s.fallbackToOriginal ? '1' : '0'}` : 'direct'
  }

  update(patch: ImgProxySettingsInput): string | null {
    const merged: ImgProxySettingsInput = { ...this.settings, ...patch }
    const { settings, error } = validateImgProxyInput(merged)
    if (error) return error
    this.settings = saveImgProxySettings(settings, browserStorage())
    return null
  }

  reset() {
    this.settings = saveImgProxySettings(DEFAULT_IMGPROXY_SETTINGS, browserStorage())
  }

  resolve(src: string, options: ImgProxyOptions = {}): Promise<string> {
    return resolveImgProxyUrl(src, options, this.settings)
  }
}

export const imgproxy = new ImgProxyStore()
export { DEFAULT_IMGPROXY_CONFIG, DEFAULT_IMGPROXY_SETTINGS, IMGPROXY_SETTINGS_STORAGE_KEY, type ImgProxySettings }
