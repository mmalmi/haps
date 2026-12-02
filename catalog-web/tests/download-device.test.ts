import { describe, expect, it, vi } from 'vitest'
import { downloadDevice, downloadDeviceOnClick } from '../src/lib/download-device'
import { guessVisitorPlatform, osFamily, platformName, preferredTarget } from '../src/lib/haps/platforms'

const mac = { userAgent: 'Macintosh; Intel Mac OS X 10_15_7', platform: 'MacIntel', maxTouchPoints: 0 }
const linux = { userAgent: 'X11; Linux x86_64', platform: 'Linux x86_64', maxTouchPoints: 0 }
const windows = { userAgent: 'Windows NT 10.0; Win64; x64', platform: 'Win32', maxTouchPoints: 0 }
const android = { userAgent: 'Linux; Android 10; K', platform: 'Linux armv81', maxTouchPoints: 5 }
describe('Hapstore device selection', () => {
  it.each([[mac, 'macOS'], [linux, 'Linux'], [windows, 'Windows'], [android, 'Android']] as const)(
    'detects %o as %s and leaves the CPU undecided when reduced hints are absent', async (browser, platform) => {
      expect(downloadDevice(browser)).toEqual({ platform })
      expect(await downloadDeviceOnClick(browser)).toEqual({ platform })
    })
  it.each([{ ...mac, maxTouchPoints: 5 }, { ...mac, userAgent: 'iPhone; CPU iPhone OS like Mac' },
    { ...linux, userAgent: 'X11; CrOS x86_64' }, { ...linux, userAgentData: { platform: 'Chrome OS' } }])(
    'keeps handheld Apple devices and Chromebooks in the manual chooser %o', async browser => {
      expect(await downloadDeviceOnClick(browser)).toEqual({})
    })
  it.each([['arm', '64', 'aarch64'], ['x86', '64', 'x86_64'], ['arm', '', undefined],
    ['', '64', undefined]])('uses on-click chip hints %s/%s', async (architecture, bitness, expected) => {
    const getHighEntropyValues = vi.fn(async () => ({ architecture, bitness }))
    const browser = { ...mac, userAgentData: { getHighEntropyValues } }
    expect(downloadDevice(browser)).toEqual({ platform: 'macOS' })
    expect(getHighEntropyValues).not.toHaveBeenCalled()
    expect((await downloadDeviceOnClick(browser)).arch).toBe(expected)
    expect(getHighEntropyValues).toHaveBeenCalledWith(['architecture', 'bitness'])
  })
  it('keeps an explicitly unsupported machine out of automatic and native-edition selection', async () => {
    for (const hints of [{ architecture: 'x86', bitness: '32' }, { architecture: 'riscv', bitness: '64' }]) {
      const browser = { ...windows, userAgentData: { getHighEntropyValues: async () => hints } }
      expect(await downloadDeviceOnClick(browser)).toEqual({ platform: 'Windows', unsupportedArchitecture: true })
    }
  })
  it('returns a choice if the browser denies chip hints', async () => {
    const getHighEntropyValues = async () => { throw new Error('Hints denied') }
    expect(await downloadDeviceOnClick({ ...linux, userAgentData: { getHighEntropyValues } })).toEqual({ platform: 'Linux' })
  })
})

describe('Android release targets in the catalog', () => {
  it.each([
    ['aarch64-linux-android', 'ARM64'], ['armv7-linux-androideabi', 'ARM'],
    ['i686-linux-android', 'x86'], ['x86_64-linux-android', 'x86-64'],
    ['android-arm64-v8a', 'ARM64'], ['android-armeabi-v7a', 'ARM'],
  ])('classifies %s as Android %s', (target, arch) => {
    expect(osFamily(target)).toBe('Android')
    expect(platformName(target)).toBe('Android · ' + arch)
  })
  it('selects the native Android target ahead of the GNU/Linux target on Android', () => {
    const visitor = guessVisitorPlatform(android.userAgent, android.platform)
    expect(visitor.os).toBe('Android')
    expect(preferredTarget(['aarch64-unknown-linux-gnu', 'aarch64-linux-android'], visitor)).toBe('aarch64-linux-android')
  })
})
