import { readFileSync } from 'node:fs'
import { describe, expect, it, vi } from 'vitest'
import { generateSecretKey, getPublicKey } from 'nostr-tools/pure'
import { decode, npubEncode, nsecEncode } from 'nostr-tools/nip19'
import {
  applySharedLoginFlag,
  createSharedLoginAppHelper,
  isSharedLoginEnabled as isSharedLoginEnabledCore,
  SHARED_LOGIN_REMOTE_SIGNER_PERMISSIONS,
  SharedLoginUnavailableError,
  type SharedLoginAccount,
  type SharedLoginClient,
  type SharedLoginSession,
  type SharedLoginStorage,
} from '@iris/identity/sharedLogin'
import { getSharedLoginBackupUrl, getSharedLoginOrigin, setSharedLoginForTests } from '../src/lib/sharedLogin'

const requestBrowserSignerMock = vi.fn()
vi.mock('@iris/identity/browserSigner', () => ({
  requestBrowserSigner: requestBrowserSignerMock,
}))

vi.mock('../src/lib/social.svelte', () => ({
  social: {
    setViewer: vi.fn(),
  },
}))

const { accounts } = await import('../src/lib/accounts.svelte')

function makeStorage(): SharedLoginStorage & { map: Map<string, string> } {
  const data = new Map<string, string>()
  return {
    map: data,
    getItem: (key) => data.get(key) ?? null,
    setItem: (key, value) => {
      data.set(key, value)
    },
    removeItem: (key) => {
      data.delete(key)
    },
  }
}

function makeFakeClient(initial: {
  accounts?: SharedLoginAccount[]
  status?: 'active' | 'signed_out'
  activePubkey?: string | null
  updatedAt?: number
  unavailable?: boolean
}) {
  const list: SharedLoginAccount[] = [...(initial.accounts ?? [])]
  let status: 'active' | 'signed_out' = initial.status ?? (list.length ? 'active' : 'signed_out')
  let activePubkey: string | null = initial.activePubkey ?? (status === 'active' ? list.at(-1)?.pubkey ?? null : null)
  let updatedAt = initial.updatedAt ?? 1000
  let unavailable = initial.unavailable ?? false
  const calls: string[] = []

  const failIfUnavailable = () => {
    if (unavailable) throw new SharedLoginUnavailableError('Bridge unavailable')
  }

  const buildSession = (): SharedLoginSession => ({
    status,
    activeAccount: status === 'active' ? list.find((a) => a.pubkey === activePubkey) ?? list.at(-1) ?? null : null,
    accounts: [...list],
    updatedAt,
  })

  const client = {
    async getSession() {
      calls.push('getSession')
      failIfUnavailable()
      return buildSession()
    },
    async listAccounts() {
      calls.push('listAccounts')
      failIfUnavailable()
      return [...list]
    },
    async createAccount(opts?: { name?: string }) {
      calls.push('createAccount')
      failIfUnavailable()
      const pubkey = getPublicKey(generateSecretKey())
      const entry: SharedLoginAccount = { pubkey, npub: npubEncode(pubkey), method: 'nsec', name: opts?.name, createdAt: Date.now() }
      list.push(entry)
      status = 'active'
      activePubkey = pubkey
      updatedAt += 100
      return entry
    },
    async importNsec(secret: string, opts?: { name?: string }) {
      calls.push('importNsec')
      failIfUnavailable()
      const pubkey = secret.startsWith('nsec1')
        ? getPublicKey(decode(secret).data as Uint8Array)
        : getPublicKey(Uint8Array.from(Buffer.from(secret, 'hex')))
      const entry: SharedLoginAccount = { pubkey, npub: npubEncode(pubkey), method: 'nsec', name: opts?.name, createdAt: Date.now() }
      list.push(entry)
      status = 'active'
      activePubkey = pubkey
      updatedAt += 100
      return entry
    },
    async importRemoteSignerSession(session: { pubkey: string; connection: string; clientKey: string }, opts?: { name?: string }) {
      calls.push(`importRemoteSignerSession:${session.pubkey}`)
      failIfUnavailable()
      const entry: SharedLoginAccount = { pubkey: session.pubkey, npub: npubEncode(session.pubkey), method: 'nip46', name: opts?.name, createdAt: Date.now() }
      list.push(entry)
      status = 'active'
      activePubkey = session.pubkey
      updatedAt += 100
      return entry
    },
    async registerExtensionAccount(input: { pubkey: string; name?: string }) {
      calls.push(`registerExtensionAccount:${input.pubkey}`)
      failIfUnavailable()
      const entry: SharedLoginAccount = { pubkey: input.pubkey, npub: npubEncode(input.pubkey), method: 'extension', name: input.name, createdAt: Date.now() }
      list.push(entry)
      status = 'active'
      activePubkey = input.pubkey
      updatedAt += 100
      return entry
    },
    async signOut() {
      calls.push('signOut')
      failIfUnavailable()
      status = 'signed_out'
      activePubkey = null
      updatedAt += 100
      return buildSession()
    },
    destroy() {
      calls.push('destroy')
    },
  } as unknown as SharedLoginClient

  return {
    client,
    calls,
    setState(next: { status?: 'active' | 'signed_out'; activePubkey?: string | null; updatedAt?: number; unavailable?: boolean }) {
      if (next.status !== undefined) status = next.status
      if (next.activePubkey !== undefined) activePubkey = next.activePubkey
      if (next.updatedAt !== undefined) updatedAt = next.updatedAt
      if (next.unavailable !== undefined) unavailable = next.unavailable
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

  it('wires nsec, extension, remote signer, create, switch, sign-out and startup session resolution', async () => {
    const storage = makeStorage()
    const fake = makeFakeClient({})
    const helper = createSharedLoginAppHelper({
      defaultEnabled: true,
      storage,
      createClient: () => fake.client,
    })

    Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: storage })
    setSharedLoginForTests(helper)
    accounts.list = []
    accounts.active = null
    try {
      // 1. nsec import stores in shared login, never raw nsec in app localStorage
      const sk = generateSecretKey()
      const nsecPubkey = getPublicKey(sk)
      await accounts.addSecretKey(nsecEncode(sk))
      expect(accounts.current?.type).toBe('shared')
      expect(accounts.active).toBe(nsecPubkey)
      expect(storage.getItem('haps-catalog:accounts:v1')).toBe('{"accounts":[],"active":null}')
      expect(fake.calls).toContain('importNsec')

      // 2. extension sign-in registers with shared login
      const extPubkey = getPublicKey(generateSecretKey())
      Object.defineProperty(globalThis, 'window', {
        configurable: true,
        value: {
          nostr: {
            getPublicKey: async () => extPubkey,
            signEvent: async () => { throw new Error('unused') },
          },
        },
      })
      await accounts.loginWithExtension()
      expect(accounts.current?.type).toBe('shared')
      expect(accounts.active).toBe(extPubkey)
      expect(fake.calls).toContain(`registerExtensionAccount:${extPubkey}`)

      // 3. remote signer requests full shared-login permissions and imports into shared login
      const remotePubkey = getPublicKey(generateSecretKey())
      const clientKey = 'a'.repeat(64)
      requestBrowserSignerMock.mockResolvedValueOnce({
        pubkey: remotePubkey,
        connection: `bunker://${remotePubkey}?relay=wss%3A%2F%2Frelay.example`,
        clientKey,
      })
      const connected = await accounts.loginWithRemoteSigner()
      expect(connected).toBe(true)
      expect(requestBrowserSignerMock).toHaveBeenCalledWith({
        name: 'Iris App Store',
        permissions: SHARED_LOGIN_REMOTE_SIGNER_PERMISSIONS,
      })
      expect(accounts.current?.type).toBe('shared')
      expect(accounts.active).toBe(remotePubkey)
      expect(fake.calls).toContain(`importRemoteSignerSession:${remotePubkey}`)

      // 4. create account delegates to shared login
      await accounts.create()
      expect(accounts.current?.type).toBe('shared')
      expect(fake.calls).toContain('createAccount')

      // 5. switching per-app shared account calls selectSharedAccount without global sign-out
      accounts.activate(nsecPubkey)
      expect(accounts.active).toBe(nsecPubkey)
      expect(helper.readSelection()).toEqual({ kind: 'shared', pubkey: nsecPubkey })

      // 6. signOut propagates to login.iris.to
      accounts.signOut()
      await new Promise((resolve) => setTimeout(resolve, 10))
      expect(accounts.active).toBeNull()
      expect(helper.readSelection()).toEqual({ kind: 'signed_out' })
      expect(fake.calls).toContain('signOut')

      // 7. startup resolution re-logs in when another app activates a newer session
      fake.setState({ status: 'active', activePubkey: extPubkey, updatedAt: Date.now() + 5_000 })
      await accounts.hydrateSharedLogin()
      expect(accounts.active).toBe(extPubkey)

      // 8. startup resolution signs out when another app signs out globally
      fake.setState({ status: 'signed_out', activePubkey: null, updatedAt: Date.now() + 10_000 })
      await accounts.hydrateSharedLogin()
      expect(accounts.active).toBeNull()

      // 9. bridge unavailable falls back to local nsec storage
      fake.setState({ unavailable: true })
      const localSk = generateSecretKey()
      const localPubkey = getPublicKey(localSk)
      await accounts.addSecretKey(nsecEncode(localSk))
      expect(accounts.current?.type).toBe('nsec')
      expect(accounts.active).toBe(localPubkey)
    } finally {
      setSharedLoginForTests(null)
    }
  })
})
