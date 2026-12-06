import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  applySharedLoginFlag,
  isSharedLoginEnabled as isSharedLoginEnabledCore,
  type SharedLoginStorage,
} from '@iris/identity/sharedLogin'
import { getSharedLoginBackupUrl, getSharedLoginOrigin } from '../src/lib/sharedLogin'

function makeStorage(): SharedLoginStorage {
  const data = new Map<string, string>()
  return {
    getItem: (key) => data.get(key) ?? null,
    setItem: (key, value) => {
      data.set(key, value)
    },
    removeItem: (key) => {
      data.delete(key)
    },
  }
}

describe('shared login integration', () => {
  it('enables shared login by default on appstore.iris.to and keeps non-allowlisted origins off', () => {
    const storage = makeStorage()
    expect(isSharedLoginEnabledCore(storage, { origin: 'https://appstore.iris.to' })).toBe(true)
    expect(isSharedLoginEnabledCore(storage, { origin: 'http://localhost:5178' })).toBe(false)
    expect(isSharedLoginEnabledCore(storage, { origin: 'http://127.0.0.1:5178' })).toBe(false)
    expect(isSharedLoginEnabledCore(storage, { origin: 'https://appstore.hashtree.cc' })).toBe(false)
    expect(isSharedLoginEnabledCore(storage, { origin: 'https://example.com' })).toBe(false)

    const optedOut = applySharedLoginFlag({
      href: 'https://appstore.iris.to/?irisLogin=0',
      storage,
      stripParam: false,
    })
    expect(optedOut.enabled).toBe(false)
    expect(isSharedLoginEnabledCore(storage, { origin: 'https://appstore.iris.to' })).toBe(false)

    const localOptInStorage = makeStorage()
    const optedIn = applySharedLoginFlag({
      href: 'http://localhost:5178/?irisLogin=1',
      storage: localOptInStorage,
      stripParam: false,
    })
    expect(optedIn.enabled).toBe(true)
    expect(isSharedLoginEnabledCore(localOptInStorage, { origin: 'http://localhost:5178' })).toBe(true)
  })

  it('allows framing login.iris.to in public/_headers CSP', () => {
    const headers = readFileSync(new URL('../public/_headers', import.meta.url), 'utf8')
    const cspLine = headers.split('\n').find((line) => line.includes('Content-Security-Policy:'))
    expect(cspLine).toBeDefined()
    expect(cspLine).toMatch(/frame-src[^;]*'self'[^;]*https:\/\/login\.iris\.to/)
  })

  it('formats backup URLs on the configured shared login origin', () => {
    const origin = getSharedLoginOrigin()
    expect(origin).toBe('https://login.iris.to')
    expect(getSharedLoginBackupUrl('npub1example', origin)).toBe('https://login.iris.to/#backup=npub1example')
  })
})
