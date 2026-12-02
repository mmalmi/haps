export type DownloadPlatform = 'macOS' | 'Linux' | 'Windows' | 'Android'
export type DownloadArch = 'aarch64' | 'x86_64'

interface ClientHints {
  platform?: string
  getHighEntropyValues?(keys: string[]): Promise<{ architecture?: string; bitness?: string }>
}

interface Device {
  platform?: DownloadPlatform
  arch?: DownloadArch
  unsupportedArchitecture?: boolean
}
type Browser = Pick<Navigator, 'userAgent' | 'platform' | 'maxTouchPoints'> & { userAgentData?: ClientHints }

export function downloadDevice(browser: Browser): Device {
  const hint = browser.userAgentData?.platform || browser.platform
  const text = hint + ' ' + browser.userAgent
  if (/iPad|iPhone|iPod|\biOS\b|CrOS|Chrome\s?OS/i.test(text) || (/Mac/i.test(hint) && browser.maxTouchPoints > 1)) return {}
  if (/Android/i.test(text)) return { platform: 'Android' }
  if (/Windows|Win32|Win64/i.test(text)) return { platform: 'Windows' }
  if (/Mac/i.test(text)) return { platform: 'macOS' }
  if (/Linux/i.test(text)) return { platform: 'Linux' }
  return {}
}

/** Reduced user agents can claim Intel on an Arm device. Ask for the actual chip only after a click. */
export async function downloadDeviceOnClick(browser: Browser): Promise<Device> {
  const device = downloadDevice(browser)
  if (!device.platform) return device
  try {
    const hints = await browser.userAgentData?.getHighEntropyValues?.(['architecture', 'bitness'])
    if (hints?.bitness === '32') return { ...device, unsupportedArchitecture: true }
    if (hints?.bitness === '64' && hints.architecture) {
      if (/^(arm|arm64|aarch64)$/i.test(hints.architecture)) return { ...device, arch: 'aarch64' }
      if (/^(x86|x86_64|amd64)$/i.test(hints.architecture)) return { ...device, arch: 'x86_64' }
      return { ...device, unsupportedArchitecture: true }
    }
  } catch { /* The visitor can still choose a download when the browser withholds its architecture. */ }
  return device
}
