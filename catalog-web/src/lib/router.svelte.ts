// Path routes so shared links are plain URLs:
//   /                      catalog (?q= search, ?os= platform filter)
//   /faq                   how Haps works, trust, publishers vs signers, comments
//   /profiles              sign in and switch saved profiles
//   /<npub>                publisher / listing signer (Haps + Zapstore apps)
//   /<npub>/<name>         unified app page (Haps package and/or Zapstore Android app)
//   /<npub>/<name>/<ver>   Haps release (?platform=<target> selects a platform)
//   /zapstore/<npub>/<id>  legacy alias redirected to /<npub>/<id>
import { decode, npubEncode } from 'nostr-tools/nip19'

export type Route =
  | { page: 'home' }
  | { page: 'faq' }
  | { page: 'profiles' }
  | { page: 'publisher'; publisher: string }
  | { page: 'package'; publisher: string; name: string }
  | { page: 'release'; publisher: string; name: string; version: string }
  | { page: 'not-found' }

export function parseRoute(pathname: string): Route {
  const parts = pathname
    .split('/')
    .filter(Boolean)
    .map((part) => {
      try {
        return decodeURIComponent(part)
      } catch {
        return part
      }
    })
  if (parts.length === 0) return { page: 'home' }
  if (parts.length === 1 && parts[0] === 'faq') return { page: 'faq' }
  if (parts.length === 1 && parts[0] === 'profiles') return { page: 'profiles' }
  // Legacy /zapstore/<npub>/<id> links map directly to the unified /<npub>/<id> item route.
  if (parts.length === 3 && parts[0] === 'zapstore') {
    try {
      const key = decode(parts[1])
      if (key.type === 'npub') return { page: 'package', publisher: key.data, name: parts[2] }
    } catch { /* Invalid pubkey falls through to the missing-page route. */ }
    return { page: 'not-found' }
  }
  let publisher: string
  try {
    const decoded = decode(parts[0])
    if (decoded.type !== 'npub') return { page: 'not-found' }
    publisher = decoded.data
  } catch {
    return { page: 'not-found' }
  }
  if (parts.length === 1) return { page: 'publisher', publisher }
  if (parts.length === 2) return { page: 'package', publisher, name: parts[1] }
  if (parts.length === 3) return { page: 'release', publisher, name: parts[1], version: parts[2] }
  return { page: 'not-found' }
}

class Router {
  url = $state(new URL(typeof window !== 'undefined' ? window.location.href : 'https://haps.iris.to/'))
  route = $derived(parseRoute(this.url.pathname))

  constructor() {
    if (typeof window === 'undefined') return
    // Older release notes linked to the installation section of the landing page.
    if (this.url.pathname === '/' && ['#install', '#downloads'].includes(this.url.hash)) {
      window.location.replace('/install/' + this.url.search)
      return
    }
    // Canonicalize legacy /zapstore/<npub>/<id> URLs to /<npub>/<id>.
    if (this.url.pathname.startsWith('/zapstore/')) {
      const parsed = parseRoute(this.url.pathname)
      if (parsed.page === 'package') {
        const canonical = `/${npubEncode(parsed.publisher)}/${encodeURIComponent(parsed.name)}${this.url.search}`
        history.replaceState(null, '', canonical)
        this.url = new URL(window.location.href)
      }
    }
    window.addEventListener('popstate', () => this.sync())
    document.addEventListener('click', (event) => this.intercept(event))
  }

  sync() {
    this.url = new URL(window.location.href)
  }

  navigate(href: string, { replace = false, keepScroll = false } = {}) {
    const next = new URL(href, window.location.href)
    if (next.origin !== window.location.origin) {
      window.location.assign(next)
      return
    }
    if (replace) history.replaceState(null, '', next)
    else history.pushState(null, '', next)
    const samePage = next.pathname === this.url.pathname
    this.sync()
    if (!keepScroll && !samePage) window.scrollTo(0, 0)
  }

  /** Update query parameters without adding history entries. */
  setParam(name: string, value: string | null) {
    const next = new URL(this.url)
    if (value) next.searchParams.set(name, value)
    else next.searchParams.delete(name)
    this.navigate(next.pathname + next.search, { replace: true, keepScroll: true })
  }

  private intercept(event: MouseEvent) {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    const anchor = (event.target as Element | null)?.closest?.('a')
    if (!anchor || anchor.target || anchor.hasAttribute('download')) return
    const href = anchor.getAttribute('href')
    if (!href || href.startsWith('#')) return
    const url = new URL(href, window.location.href)
    if (url.origin !== window.location.origin || url.pathname === '/install/') return
    event.preventDefault()
    this.navigate(url.pathname + url.search)
  }
}

export const router = new Router()
