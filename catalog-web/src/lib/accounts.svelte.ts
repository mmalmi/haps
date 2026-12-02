// Saved Nostr profiles, as in Iris Git: create a profile, or sign in with an
// extension (NIP-07), a remote signer (NIP-46) or a secret key. The catalog only
// reads the active profile's public key to explain social context. It signs and
// publishes nothing.
import { generateSecretKey, getPublicKey } from 'nostr-tools/pure'
import { decode, nsecEncode } from 'nostr-tools/nip19'
import { createNostrIdentitySignerFromNip07, type Nip07LikeSigner } from '@iris/identity/signers'
import { isBrowserSignerSession, requestBrowserSigner, type BrowserSignerSession } from '@iris/identity/browserSigner'
import { social } from './social.svelte'

const STORAGE_KEY = 'haps-catalog:accounts:v1'
const LEGACY_KEY = 'haps-catalog:viewer:v1'
const HEX_KEY = /^[0-9a-f]{64}$/

export type AccountType = 'extension' | 'nip46' | 'nsec'
export interface Account {
  pubkey: string
  type: AccountType
  addedAt: number
  /** Kept on this device only, as Iris Git does, so the profile stays usable. */
  nsec?: string
  remoteSigner?: BrowserSignerSession
}

function validAccount(value: unknown): value is Account {
  if (!value || typeof value !== 'object') return false
  const account = value as Partial<Account>
  if (typeof account.pubkey !== 'string' || !HEX_KEY.test(account.pubkey) || typeof account.addedAt !== 'number') return false
  if (account.type === 'extension') return true
  if (account.type === 'nip46') return isBrowserSignerSession(account.remoteSigner) && account.remoteSigner.pubkey === account.pubkey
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
  return (window as unknown as { nostr?: Nip07LikeSigner }).nostr
}

class Accounts {
  list = $state<Account[]>([])
  active = $state<string | null>(null)
  restored = $state(false)

  restore() {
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
    this.restored = true
    social.setViewer(this.active)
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
    this.active = pubkey
    this.save()
    social.setViewer(pubkey)
  }

  signOut() {
    this.activate(null)
  }

  remove(pubkey: string) {
    this.list = this.list.filter((account) => account.pubkey !== pubkey)
    if (this.active === pubkey) this.activate(null)
    else this.save()
  }

  async loginWithExtension() {
    const nostr = nip07()
    if (!nostr) throw new Error('No Nostr extension was found in this browser.')
    const pubkey = await createNostrIdentitySignerFromNip07(nostr).getPublicKey()
    this.add({ pubkey, type: 'extension', addedAt: Date.now() })
  }

  /** Returns false when the visitor cancels the signer dialog. */
  async loginWithRemoteSigner() {
    const session = await requestBrowserSigner({ name: 'Haps apps' })
    if (!session) return false
    this.add({ pubkey: session.pubkey, type: 'nip46', addedAt: Date.now(), remoteSigner: session })
    return true
  }

  addSecretKey(input: string) {
    const nsec = input.trim()
    let pubkey: string
    try {
      const decoded = decode(nsec)
      if (decoded.type !== 'nsec') throw new Error()
      pubkey = getPublicKey(decoded.data)
    } catch {
      throw new Error('Invalid nsec')
    }
    if (this.list.some((account) => account.pubkey === pubkey)) throw new Error('Profile already added')
    this.add({ pubkey, type: 'nsec', addedAt: Date.now(), nsec })
  }

  create() {
    const secret = generateSecretKey()
    this.add({ pubkey: getPublicKey(secret), type: 'nsec', addedAt: Date.now(), nsec: nsecEncode(secret) })
  }

  private add(account: Account) {
    this.list = [...this.list.filter((a) => a.pubkey !== account.pubkey), account]
    this.activate(account.pubkey)
  }

  private save() {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ accounts: this.list, active: this.active }))
    } catch {
      // Storage may be unavailable; the session still works.
    }
  }
}

export const accounts = new Accounts()
