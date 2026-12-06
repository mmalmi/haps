// Saved Nostr profiles, as in Iris Git: create a profile, or sign in with an
// extension (NIP-07), a remote signer (NIP-46) or a secret key. Reading the
// catalog never signs; signing is only invoked explicitly (e.g. posting comments).
import { finalizeEvent, generateSecretKey, getPublicKey, type Event, type EventTemplate } from 'nostr-tools/pure'
import { decode, nsecEncode } from 'nostr-tools/nip19'
import type { BrowserSignerSession } from '@iris/identity/browserSigner'
import { verifySigned } from './haps/model'
import { social } from './social.svelte'
import {
  bumpSharedLoginUserEpoch,
  getSharedLoginClient,
  getSharedLoginUserEpoch,
  initSharedLoginFlag,
  isSharedLoginEnabled,
  isSharedLoginUnavailableError,
  readSharedLoginSelection,
  writeSharedLoginSelection,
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
    if (isSharedLoginEnabled() && !this.active) {
      const selection = readSharedLoginSelection()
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
    if (isSharedLoginEnabled()) {
      void this.hydrateSharedLogin()
    }
  }

  async hydrateSharedLogin() {
    if (!isSharedLoginEnabled()) return
    const startupEpoch = getSharedLoginUserEpoch()

    let sharedAccounts: SharedLoginAccount[]
    try {
      sharedAccounts = await getSharedLoginClient().listAccounts()
    } catch {
      // Bridge blocked, offline, or slow: keep browsing and existing logins usable.
      return
    }
    if (!isSharedLoginEnabled()) return
    this.mergeSharedAccounts(sharedAccounts)

    // Respect any account the user already picked while the bridge was connecting.
    if (getSharedLoginUserEpoch() !== startupEpoch) return

    const selection = readSharedLoginSelection()
    if (selection?.kind === 'shared') {
      const match = sharedAccounts.find((item) => item.pubkey === selection.pubkey)
      if (match) {
        if (match.name && match.name !== selection.name) {
          writeSharedLoginSelection({ kind: 'shared', pubkey: match.pubkey, name: match.name })
        }
        if (this.active !== match.pubkey) {
          this.active = match.pubkey
          social.setViewer(match.pubkey)
        }
        return
      }
      writeSharedLoginSelection(null)
      if (this.active === selection.pubkey) {
        const fallback = this.list.find((a) => a.type !== 'shared')
          ?? this.list.find((a) => a.pubkey === sharedAccounts.at(-1)?.pubkey)
          ?? null
        this.active = fallback?.pubkey ?? null
        if (fallback?.type === 'shared') {
          writeSharedLoginSelection({ kind: 'shared', pubkey: fallback.pubkey, name: fallback.name })
        }
        this.save()
        social.setViewer(this.active)
      }
      return
    }

    if (selection?.kind === 'local' || selection?.kind === 'signed_out' || this.active) {
      return
    }

    const latestShared = sharedAccounts.at(-1)
    if (!latestShared || !isSharedLoginEnabled() || getSharedLoginUserEpoch() !== startupEpoch) {
      return
    }
    this.active = latestShared.pubkey
    writeSharedLoginSelection({
      kind: 'shared',
      pubkey: latestShared.pubkey,
      name: latestShared.name,
    })
    social.setViewer(latestShared.pubkey)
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
    bumpSharedLoginUserEpoch()
    this.active = pubkey
    this.save()
    if (isSharedLoginEnabled()) {
      if (!pubkey) {
        writeSharedLoginSelection({ kind: 'signed_out' })
      } else {
        const target = this.list.find((account) => account.pubkey === pubkey)
        if (target?.type === 'shared') {
          writeSharedLoginSelection({ kind: 'shared', pubkey, name: target.name })
        } else {
          writeSharedLoginSelection({ kind: 'local', pubkey })
        }
      }
    }
    social.setViewer(pubkey)
  }

  signOut() {
    this.activate(null)
  }

  remove(pubkey: string) {
    bumpSharedLoginUserEpoch()
    const target = this.list.find((account) => account.pubkey === pubkey)
    if (target?.type === 'shared') {
      if (this.active === pubkey) this.signOut()
      return
    }
    this.list = this.list.filter((account) => account.pubkey !== pubkey)
    if (this.active === pubkey) this.activate(null)
    else this.save()
  }

  async loginWithExtension() {
    bumpSharedLoginUserEpoch()
    const nostr = nip07()
    if (!nostr) throw new Error('No Nostr extension was found in this browser.')
    const raw = (await nostr.getPublicKey())?.trim().toLowerCase()
    if (!HEX_KEY.test(raw)) throw new Error('Extension returned an invalid public key.')
    this.add({ pubkey: raw, type: 'extension', addedAt: Date.now() })
  }

  /** Returns false when the visitor cancels the signer dialog. */
  async loginWithRemoteSigner() {
    bumpSharedLoginUserEpoch()
    const { requestBrowserSigner } = await import('@iris/identity/browserSigner')
    const session = await requestBrowserSigner({ name: 'Iris App Store' })
    if (!session) return false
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
      if (!isSharedLoginEnabled()) throw new Error('Shared login is disabled.')
      const signer = getSharedLoginClient().createEventSigner(account.pubkey)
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

  addSecretKey(input: string) {
    bumpSharedLoginUserEpoch()
    const nsec = input.trim()
    let pubkey: string
    try {
      const decoded = decode(nsec)
      if (decoded.type !== 'nsec') throw new Error()
      pubkey = getPublicKey(decoded.data)
    } catch {
      throw new Error('Invalid nsec')
    }
    if (this.list.some((account) => account.pubkey === pubkey && account.type !== 'shared')) {
      throw new Error('Profile already added')
    }
    this.add({ pubkey, type: 'nsec', addedAt: Date.now(), nsec })
  }

  async create() {
    bumpSharedLoginUserEpoch()
    if (isSharedLoginEnabled()) {
      try {
        const created = await getSharedLoginClient().createAccount()
        const existingLocal = this.list.find((a) => a.pubkey === created.pubkey && a.type !== 'shared')
        if (existingLocal) {
          this.activate(existingLocal.pubkey)
        } else {
          this.add({
            pubkey: created.pubkey,
            type: 'shared',
            addedAt: created.createdAt || Date.now(),
            name: created.name,
          })
        }
        return
      } catch (error) {
        if (!isSharedLoginUnavailableError(error)) {
          throw error
        }
        // Bridge unavailable or timed out: fall back to a local key on this device.
      }
    }
    const secret = generateSecretKey()
    this.add({ pubkey: getPublicKey(secret), type: 'nsec', addedAt: Date.now(), nsec: nsecEncode(secret) })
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
