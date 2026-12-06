// Saved Nostr profiles, as in Iris Git: create a profile, or sign in with an
// extension (NIP-07), a remote signer (NIP-46) or a secret key. Reading the
// catalog never signs; signing is only invoked explicitly (e.g. posting comments).
import { finalizeEvent, generateSecretKey, getPublicKey, type Event, type EventTemplate } from 'nostr-tools/pure'
import { decode, nsecEncode } from 'nostr-tools/nip19'
import type { BrowserSignerSession } from '@iris/identity/browserSigner'
import { verifySigned } from './haps/model'
import { social } from './social.svelte'
import {
  initSharedLoginFlag,
  sharedLogin,
  SHARED_LOGIN_REMOTE_SIGNER_PERMISSIONS,
  type SharedLoginAccount,
} from './sharedLogin'

const STORAGE_KEY = 'haps-catalog:accounts:v1'
const LEGACY_KEY = 'haps-catalog:viewer:v1'
const HEX_KEY = /^[0-9a-f]{64}$/

export type AccountType = 'extension' | 'nip46' | 'nsec' | 'shared'
export interface Account {
  pubkey: string
  type: AccountType
  addedAt: number
  /** Optional display hint from Iris Login before Nostr profile metadata loads. */
  name?: string
  /** Kept on this device only, as Iris Git does, so the profile stays usable. */
  nsec?: string
  remoteSigner?: BrowserSignerSession
}

interface Nip07WindowSigner {
  getPublicKey(): Promise<string>
  signEvent(draft: EventTemplate): Promise<Event>
}

function validRemoteSignerSession(value: unknown, pubkey: string): value is BrowserSignerSession {
  if (!value || typeof value !== 'object') return false
  const session = value as Partial<BrowserSignerSession>
  if (
    typeof session.connection !== 'string' ||
    typeof session.clientKey !== 'string' ||
    session.pubkey !== pubkey ||
    !HEX_KEY.test(session.clientKey)
  ) {
    return false
  }
  try {
    const parsed = new URL(session.connection)
    return parsed.protocol === 'bunker:' && !parsed.searchParams.get('secret')
  } catch {
    return false
  }
}

function validAccount(value: unknown): value is Account {
  if (!value || typeof value !== 'object') return false
  const account = value as Partial<Account>
  if (typeof account.pubkey !== 'string' || !HEX_KEY.test(account.pubkey) || typeof account.addedAt !== 'number') return false
  if (account.type === 'extension') return true
  if (account.type === 'nip46') return validRemoteSignerSession(account.remoteSigner, account.pubkey)
  if (account.type === 'nsec') {
    try {
      const decoded = decode(account.nsec ?? '')
      return decoded.type === 'nsec' && getPublicKey(decoded.data) === account.pubkey
    } catch {
      return false
    }
  }
  return false
}

function nip07() {
  return (window as unknown as { nostr?: Nip07WindowSigner }).nostr
}

class Accounts {
  list = $state<Account[]>([])
  active = $state<string | null>(null)
  restored = $state(false)

  restore() {
    initSharedLoginFlag()
    try {
      localStorage.removeItem(LEGACY_KEY)
      const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null')
      if (saved && Array.isArray(saved.accounts)) {
        this.list = saved.accounts.filter(validAccount)
        this.active = this.list.some((a) => a.pubkey === saved.active) ? saved.active : null
      }
    } catch {
      // Unreadable storage starts signed out.
    }
    if (sharedLogin.isEnabled() && !this.active) {
      const selection = sharedLogin.readSelection()
      if (selection?.kind === 'shared') {
        if (!this.list.some((a) => a.pubkey === selection.pubkey)) {
          this.list = [
            ...this.list,
            {
              pubkey: selection.pubkey,
              type: 'shared',
              addedAt: Date.now(),
              name: selection.name,
            },
          ]
        }
        this.active = selection.pubkey
      }
    }
    this.restored = true
    social.setViewer(this.active)
    if (sharedLogin.isEnabled()) {
      void this.hydrateSharedLogin()
    }
  }

  async hydrateSharedLogin() {
    if (!sharedLogin.isEnabled()) return
    const current = this.current
    const resolution = await sharedLogin.resolveStartupSession({
      currentAccountKind: current ? (current.type === 'shared' ? 'shared' : 'local') : 'none',
      currentPubkey: current?.pubkey ?? null,
    })
    if (!sharedLogin.isEnabled()) return
    if (resolution.session) {
      this.mergeSharedAccounts(resolution.accounts)
    }

    if (resolution.action === 'activate') {
      if (!this.list.some((a) => a.pubkey === resolution.account.pubkey)) {
        this.list = [
          ...this.list,
          {
            pubkey: resolution.account.pubkey,
            type: 'shared',
            addedAt: resolution.account.createdAt || Date.now(),
            name: resolution.account.name,
          },
        ]
      }
      if (this.active !== resolution.account.pubkey) {
        this.active = resolution.account.pubkey
        social.setViewer(resolution.account.pubkey)
      }
      return
    }

    if (resolution.action === 'sign_out') {
      if (this.current?.type === 'shared' || (this.active && !this.list.some((a) => a.pubkey === this.active))) {
        this.active = null
        this.save()
        social.setViewer(null)
      }
    }
  }

  private mergeSharedAccounts(sharedAccounts: readonly SharedLoginAccount[]) {
    const localAccounts = this.list.filter((entry) => entry.type !== 'shared')
    const localPubkeys = new Set(localAccounts.map((entry) => entry.pubkey))
    const mergedShared: Account[] = []
    for (const item of sharedAccounts) {
      if (localPubkeys.has(item.pubkey)) continue
      const previous = this.list.find((entry) => entry.pubkey === item.pubkey && entry.type === 'shared')
      mergedShared.push({
        pubkey: item.pubkey,
        type: 'shared',
        addedAt: previous?.addedAt ?? (item.createdAt || Date.now()),
        name: item.name ?? previous?.name,
      })
    }
    this.list = [...localAccounts, ...mergedShared]
  }

  get current() {
    return this.list.find((account) => account.pubkey === this.active) ?? null
  }

  hasExtension() {
    return Boolean(nip07())
  }

  /** Extensions can inject window.nostr after the page loads. */
  async waitForExtension(timeoutMs = 5000) {
    const start = Date.now()
    while (!nip07() && Date.now() - start < timeoutMs) await new Promise((r) => setTimeout(r, 100))
    return Boolean(nip07())
  }

  activate(pubkey: string | null) {
    if (!pubkey) {
      this.signOut()
      return
    }
    this.active = pubkey
    this.save()
    if (sharedLogin.isEnabled()) {
      const target = this.list.find((account) => account.pubkey === pubkey)
      if (target?.type === 'shared') {
        void sharedLogin.selectSharedAccount(pubkey, target.name ? { name: target.name } : undefined)
      } else {
        sharedLogin.selectLocalAccount(pubkey)
      }
    } else {
      sharedLogin.bumpUserEpoch()
    }
    social.setViewer(pubkey)
  }

  signOut() {
    this.active = null
    this.save()
    if (sharedLogin.isEnabled()) {
      void sharedLogin.signOut()
    } else {
      sharedLogin.bumpUserEpoch()
    }
    social.setViewer(null)
  }

  remove(pubkey: string) {
    sharedLogin.bumpUserEpoch()
    const target = this.list.find((account) => account.pubkey === pubkey)
    if (target?.type === 'shared') {
      if (this.active === pubkey) this.signOut()
      return
    }
    this.list = this.list.filter((account) => account.pubkey !== pubkey)
    if (this.active === pubkey) this.signOut()
    else this.save()
  }

  async loginWithExtension() {
    const nostr = nip07()
    if (!nostr) throw new Error('No Nostr extension was found in this browser.')
    const raw = (await nostr.getPublicKey())?.trim().toLowerCase()
    if (!HEX_KEY.test(raw)) throw new Error('Extension returned an invalid public key.')
    if (sharedLogin.isEnabled()) {
      const shared = await sharedLogin.registerExtension({ pubkey: raw })
      if (shared) {
        this.addShared(shared)
        return
      }
    }
    this.add({ pubkey: raw, type: 'extension', addedAt: Date.now() })
  }

  /** Returns false when the visitor cancels the signer dialog. */
  async loginWithRemoteSigner() {
    const { requestBrowserSigner } = await import('@iris/identity/browserSigner')
    const session = await requestBrowserSigner({
      name: 'Iris App Store',
      permissions: SHARED_LOGIN_REMOTE_SIGNER_PERMISSIONS,
    })
    if (!session) return false
    if (sharedLogin.isEnabled()) {
      const shared = await sharedLogin.importRemoteSigner(session)
      if (shared) {
        this.addShared(shared)
        return true
      }
    }
    this.add({ pubkey: session.pubkey, type: 'nip46', addedAt: Date.now(), remoteSigner: session })
    return true
  }

  /** Sign an explicit user action (such as a NIP-22 comment) with the active profile. */
  async signEvent(draft: EventTemplate): Promise<Event> {
    const account = this.current
    if (!account) throw new Error('Sign in first to post.')
    let signed: Event
    if (account.type === 'nsec') {
      const decoded = decode(account.nsec ?? '')
      if (decoded.type !== 'nsec') throw new Error('Saved secret key is invalid.')
      signed = finalizeEvent(draft, decoded.data)
    } else if (account.type === 'extension') {
      const nostr = nip07()
      if (!nostr) throw new Error('Nostr extension is unavailable. Check your extension and try again.')
      signed = await nostr.signEvent(draft)
    } else if (account.type === 'shared') {
      if (!sharedLogin.isEnabled()) throw new Error('Shared login is disabled.')
      const signer = sharedLogin.createEventSigner(account.pubkey)
      signed = await signer.signEvent(draft)
    } else {
      if (!account.remoteSigner) throw new Error('Remote signer session is missing. Sign in again.')
      const { restoreBrowserSigner } = await import('@iris/identity/browserSigner')
      const signer = restoreBrowserSigner(account.remoteSigner, { name: 'Iris App Store' })
      signed = await signer.signEvent(draft)
    }
    try {
      verifySigned(signed)
    } catch {
      throw new Error('Signer returned an invalid signature.')
    }
    if (signed.pubkey !== account.pubkey) {
      throw new Error('Signer returned a mismatched account.')
    }
    return signed
  }

  async addSecretKey(input: string) {
    const trimmed = input.trim()
    let secretBytes: Uint8Array
    let pubkey: string
    try {
      if (HEX_KEY.test(trimmed.toLowerCase())) {
        const hex = trimmed.toLowerCase()
        secretBytes = new Uint8Array(32)
        for (let i = 0; i < 32; i += 1) {
          secretBytes[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16)
        }
        pubkey = getPublicKey(secretBytes)
      } else {
        const decoded = decode(trimmed)
        if (decoded.type !== 'nsec') throw new Error()
        secretBytes = decoded.data
        pubkey = getPublicKey(secretBytes)
      }
    } catch {
      throw new Error('Invalid nsec')
    }
    if (sharedLogin.isEnabled()) {
      try {
        const shared = await sharedLogin.importNsec(trimmed)
        if (shared) {
          secretBytes.fill(0)
          this.addShared(shared)
          return
        }
      } catch (error) {
        secretBytes.fill(0)
        throw error
      }
    }
    const nsec = nsecEncode(secretBytes)
    secretBytes.fill(0)
    if (this.list.some((account) => account.pubkey === pubkey && account.type !== 'shared')) {
      throw new Error('Profile already added')
    }
    this.add({ pubkey, type: 'nsec', addedAt: Date.now(), nsec })
  }

  async create() {
    if (sharedLogin.isEnabled()) {
      const created = await sharedLogin.createAccount()
      if (created) {
        this.addShared(created)
        return
      }
    }
    const secret = generateSecretKey()
    this.add({ pubkey: getPublicKey(secret), type: 'nsec', addedAt: Date.now(), nsec: nsecEncode(secret) })
  }

  private addShared(shared: SharedLoginAccount) {
    const next: Account = {
      pubkey: shared.pubkey,
      type: 'shared',
      addedAt: shared.createdAt || Date.now(),
      name: shared.name,
    }
    this.list = [...this.list.filter((a) => a.pubkey !== shared.pubkey), next]
    this.active = shared.pubkey
    this.save()
    social.setViewer(shared.pubkey)
  }

  private add(account: Account) {
    this.list = [...this.list.filter((a) => a.pubkey !== account.pubkey), account]
    this.activate(account.pubkey)
  }

  private save() {
    try {
      const localAccounts = this.list.filter((account) => account.type !== 'shared')
      const localActive = this.active && this.current?.type !== 'shared' ? this.active : null
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ accounts: localAccounts, active: localActive }))
    } catch {
      // Storage may be unavailable; the session still works.
    }
  }
}

export const accounts = new Accounts()
