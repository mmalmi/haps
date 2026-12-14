// Path routes so shared links are plain URLs:
//   /                      catalog (?q= search, ?os= platform filter)
//   /publish/              publishing guide (also served as static HTML)
//   /faq                   how Haps works, trust, publishers vs signers, comments
//   /settings              browser settings (image proxy)
//   /profiles              sign in and switch saved profiles
//   /<npub>                publisher / listing signer (Haps + Zapstore apps)
//   /<npub>/<name>         unified app page (Haps package and/or Zapstore Android app)
//   /<npub>/<name>/<ver>   Haps release (?platform=<target> selects a platform)
import { INSTALL_PATH } from './config'
import { siteLinks } from './site-links'
import { decode } from 'nostr-tools/nip19'

export type Route =
  | { page: 'home' }
  | { page: 'publish' }
  | { page: 'faq' }
  | { page: 'settings' }
  | { page: 'profiles' }
  | { page: 'publisher'; publisher: string }
  | { page: 'package'; publisher: string; name: string }
  | { page: 'release'; publisher: string; name: string; version: string }
  | { page: 'not-found' }

function isPublishPath(pathname: string) {
  return pathname === '/publish' || pathname === '/publish/' || pathname === '/publish/index.html'
}

export function parseRoute(pathname: string): Route {
  if (isPublishPath(pathname)) return { page: 'publish' }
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
  if (parts.length === 0 || pathname === '/index.html') return { page: 'home' }
  if (parts.length === 1 && parts[0] === 'faq') return { page: 'faq' }
  if (parts.length === 1 && parts[0] === 'settings') return { page: 'settings' }
  if (parts.length === 1 && parts[0] === 'profiles') return { page: 'profiles' }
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

/** Resolve a same-origin post-login return path, rejecting off-origin or backslash-smuggled URLs. */
export function safeReturnPath(from: string | null | undefined, origin: string): string {
  if (!from || !from.startsWith('/') || from.startsWith('//') || from.startsWith('/\\')) {
    return '/'
  }
  try {
    const parsed = new URL(from, origin)
    if (parsed.origin !== origin) return '/'
    return parsed.pathname + parsed.search + parsed.hash
  } catch {
    return '/'
  }
}

// Keep dynamic routes reloadable on file-only gateways. Do not copy launcher
// transport parameters into catalog links or login return paths.
export function catalogUrl(url: URL) {
  const links = siteLinks(url)
  if (links.hosted && url.pathname.startsWith('/htree/') && url.pathname.endsWith('/index.html')) {
    url.pathname = '/index.html'
    url.searchParams.delete('htree_c')
    url.searchParams.delete('htree_r')
  }
  if (links.portable && url.pathname === '/index.html') {
    url.pathname = url.searchParams.get('route') || '/'
    url.searchParams.delete('route')
  }
  return url
}

export function browserUrl(url: URL) {
  const result = new URL(url)
  const links = siteLinks(url)
  if (isPublishPath(url.pathname)) {
    result.pathname = links.publish
  } else if (links.portable) {
    result.pathname = '/index.html'
    if (url.pathname !== '/') result.searchParams.set('route', url.pathname)
  }
  return result
}

class Router {
  url = $state(catalogUrl(new URL(typeof window !== 'undefined' ? window.location.href : 'https://appstore.iris.to/')))
  route = $derived(parseRoute(this.url.pathname))

  constructor() {
    if (typeof window === 'undefined') return
    // Older release notes linked to the installation section of the landing page.
    if (this.url.pathname === '/' && ['#install', '#downloads'].includes(this.url.hash)) {
      window.location.replace(INSTALL_PATH + this.url.search)
      return
    }
    window.addEventListener('popstate', () => this.sync())
    document.addEventListener('click', (event) => this.intercept(event))
  }

  sync() {
    this.url = catalogUrl(new URL(window.location.href))
  }

  navigate(href: string, { replace = false, keepScroll = false } = {}) {
    const next = new URL(href, window.location.href)
    if (next.protocol !== 'https:' && next.protocol !== 'http:') return
    if (next.origin !== window.location.origin) {
      window.location.assign(next)
      return
    }
    const address = browserUrl(next)
    if (replace) history.replaceState(null, '', address)
    else history.pushState(null, '', address)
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
    if (url.origin !== window.location.origin || url.pathname === INSTALL_PATH || url.pathname === '/publish.md') return
    event.preventDefault()
    this.navigate(url.pathname + url.search + url.hash)
  }
}

export const router = new Router()
