// Path routes so shared links are plain URLs:
//   /                      catalog (?q= search, ?os= platform filter)
//   /profiles              sign in and switch saved profiles
//   /<npub>                publisher
//   /<npub>/<name>         package
//   /<npub>/<name>/<ver>   release (?platform=<target> selects a platform)
import { decode } from 'nostr-tools/nip19'

export type Route =
  | { page: 'home' }
  | { page: 'profiles' }
  | { page: 'zapstore'; signer: string; id: string }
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
  if (parts.length === 1 && parts[0] === 'profiles') return { page: 'profiles' }
  if (parts.length === 3 && parts[0] === 'zapstore') {
    try {
      const key = decode(parts[1])
      if (key.type === 'npub') return { page: 'zapstore', signer: key.data, id: parts[2] }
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
  url = $state(new URL(window.location.href))
  route = $derived(parseRoute(this.url.pathname))

  constructor() {
    // Older release notes linked to the installation section of the landing page.
    if (this.url.pathname === '/' && ['#install', '#downloads'].includes(this.url.hash)) {
      window.location.replace('/install/' + this.url.search)
      return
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
