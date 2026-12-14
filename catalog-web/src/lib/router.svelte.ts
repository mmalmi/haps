// Client-side hash routes so publisher keys, app paths, search queries, and
// encrypted nhash links stay in the URL fragment and are never sent to servers:
//   /                       catalog (#/?q= search, &os= platform filter)
//   /publish/               publishing guide (also served as static HTML)
//   #/faq                   how Haps works, trust, publishers vs signers, comments
//   #/settings              browser settings (image proxy)
//   #/profiles              sign in and switch saved profiles
//   #/<npub>                publisher / listing signer (Haps + Zapstore apps)
//   #/<npub>/<name>         unified app page (Haps package and/or Zapstore Android app)
//   #/<npub>/<name>/<ver>   Haps release (?platform=<target> selects a platform)
//   #/<nhash>               direct immutable Haps catalog snapshot (zero Nostr relay lookup)
// Legacy path URLs (/npub…, /faq, /settings, /profiles, /index.html?route=…) remain readable.
import { nhashDecode } from '@hashtree/core'
import { INSTALL_PATH, SPA_ENTRY } from './config'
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
  | { page: 'nhash'; nhash: string }
  | { page: 'not-found' }

function isPublishPath(pathname: string) {
  return pathname === '/publish' || pathname === '/publish/' || pathname === '/publish/index.html'
}

/** Build a canonical href for an internal SPA route (`/` or `/#/...`, or `/index.html#/...` on Drive/Hashtree). */
export function routeHref(path: string, entry = SPA_ENTRY): string {
  if (!path || path === '/') return entry
  if (path.startsWith('#/')) return entry + path
  if (path.startsWith('/#/')) return entry + path.slice(1)
  return path.startsWith('/') ? `${entry}#${path}` : `${entry}#/${path}`
}

export function parseRoute(input: string): Route {
  const withoutHash = input.startsWith('#/') ? input.slice(1) : input.startsWith('/#/') ? input.slice(2) : input
  const queryStart = withoutHash.indexOf('?')
  const pathname = queryStart === -1 ? withoutHash : withoutHash.slice(0, queryStart)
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
  if (parts.length === 1 && parts[0].startsWith('nhash1')) {
    try {
      nhashDecode(parts[0])
      return { page: 'nhash', nhash: parts[0] }
    } catch {
      return { page: 'not-found' }
    }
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

/** Resolve a same-origin post-login return path, rejecting off-origin or backslash-smuggled URLs. */
export function safeReturnPath(from: string | null | undefined, origin: string): string {
  if (!from) return '/'
  const candidate = from.startsWith('#/') ? '/' + from : from
  if (
    !candidate.startsWith('/') ||
    candidate.startsWith('//') ||
    candidate.startsWith('/\\') ||
    candidate.startsWith('/#//') ||
    candidate.startsWith('/#/\\')
  ) {
    return '/'
  }
  try {
    const parsed = new URL(candidate, origin)
    if (parsed.origin !== origin) return '/'
    return parsed.pathname + parsed.search + parsed.hash
  } catch {
    return '/'
  }
}

// Parse browser URLs (#/... hash routes, static /publish/, and legacy path or ?route= links)
// into a normalized catalog URL without launcher transport parameters.
export function catalogUrl(url: URL) {
  const links = siteLinks(url)
  if (links.hosted && url.pathname.startsWith('/htree/') && url.pathname.endsWith('/index.html')) {
    url.pathname = '/index.html'
    url.searchParams.delete('htree_c')
    url.searchParams.delete('htree_r')
  }
  if (url.hash.startsWith('#/')) {
    const raw = url.hash.slice(1)
    const queryIndex = raw.indexOf('?')
    const hashPath = queryIndex === -1 ? raw : raw.slice(0, queryIndex)
    const hashSearch = queryIndex === -1 ? '' : raw.slice(queryIndex)
    url.pathname = hashPath.startsWith('//') || hashPath.startsWith('/\\') ? '/not-found' : hashPath
    url.search = hashSearch
    url.hash = ''
    return url
  }
  if (links.portable && url.pathname === '/index.html') {
    url.pathname = url.searchParams.get('route') || '/'
    url.searchParams.delete('route')
  }
  return url
}

export function browserUrl(url: URL) {
  const canon = catalogUrl(new URL(url))
  const links = siteLinks(canon)
  const result = new URL(canon.origin + '/')
  if (isPublishPath(canon.pathname)) {
    result.pathname = links.publish
    result.search = canon.search
    result.hash = canon.hash
    return result
  }
  result.pathname = links.portable ? '/index.html' : '/'
  const normalizedPath = canon.pathname === '/index.html' ? '/' : canon.pathname
  if (normalizedPath === '/' && !canon.search) {
    result.hash = canon.hash
  } else {
    result.hash = '#' + normalizedPath + canon.search
  }
  return result
}

function internalAnchorUrl(anchor: HTMLAnchorElement): URL | null {
  if (anchor.target || anchor.hasAttribute('download')) return null
  const href = anchor.getAttribute('href')
  if (!href) return null
  // Keep plain in-page section anchors (#browser-games) native while routing #/... SPA links.
  if (href.startsWith('#') && !href.startsWith('#/')) return null
  const url = new URL(href.startsWith('#/') ? '/' + href : href, window.location.href)
  if (url.origin !== window.location.origin || url.pathname === INSTALL_PATH || url.pathname === '/publish.md') return null
  return url
}

export class Router {
  url = $state(catalogUrl(new URL(typeof window !== 'undefined' ? window.location.href : 'https://appstore.iris.to/')))
  route = $derived(parseRoute(this.url.pathname))
  currentRoute = $derived(
    this.url.pathname === '/' && !this.url.search ? '/' : '#' + this.url.pathname + this.url.search,
  )
  private beforeNavigate?: (route: Route) => Promise<void> | void
  private navToken = 0
  private lastPrefetched: HTMLAnchorElement | null = null

  constructor() {
    if (typeof window === 'undefined') return
    // Older release notes linked to the installation section of the landing page.
    if (this.url.pathname === '/' && ['#install', '#downloads'].includes(this.url.hash)) {
      window.location.replace(INSTALL_PATH + this.url.search)
      return
    }
    // Canonicalize legacy path/query SPA URLs to #/ hash routes without losing shared-login flags.
    const currentHref = window.location.href
    const current = new URL(currentHref)
    if (
      !current.searchParams.has('irisLogin') &&
      !isPublishPath(current.pathname) &&
      current.pathname !== INSTALL_PATH
    ) {
      const canonical = browserUrl(current)
      if (canonical.href !== currentHref) {
        history.replaceState(null, '', canonical)
        this.sync()
      }
    }
    window.addEventListener('popstate', () => {
      this.navToken++
      this.sync()
    })
    window.addEventListener('hashchange', () => {
      this.navToken++
      this.sync()
    })
    document.addEventListener('click', (event) => this.intercept(event))
    document.addEventListener('pointerover', (event) => {
      if (event.pointerType === 'mouse') this.prefetch(event)
    })
    document.addEventListener('pointerdown', (event) => this.prefetch(event))
    document.addEventListener('focusin', (event) => this.prefetch(event))
  }

  prepare(handler: ((route: Route) => Promise<void> | void) | undefined) {
    this.beforeNavigate = handler
  }

  sync() {
    this.lastPrefetched = null
    this.url = catalogUrl(new URL(window.location.href))
  }

  navigate(href: string, { replace = false, keepScroll = false } = {}) {
    const resolvedInput = href.startsWith('#/') ? '/' + href : href
    const next = new URL(resolvedInput, window.location.href)
    if (next.protocol !== 'https:' && next.protocol !== 'http:') return
    if (next.origin !== window.location.origin) {
      window.location.assign(next)
      return
    }
    const target = catalogUrl(new URL(next))
    const address = browserUrl(target)
    const commit = () => {
      if (replace) history.replaceState(null, '', address)
      else history.pushState(null, '', address)
      const samePage = target.pathname === this.url.pathname
      this.sync()
      if (!keepScroll && !samePage) window.scrollTo(0, 0)
    }
    const token = ++this.navToken
    const pending = this.beforeNavigate?.(parseRoute(target.pathname))
    if (pending) {
      const done = () => {
        if (this.navToken === token) commit()
      }
      void pending.then(done, done)
      return
    }
    commit()
  }

  /** Update query parameters inside the hash route without adding history entries. */
  setParam(name: string, value: string | null) {
    const next = new URL(this.url)
    if (value) next.searchParams.set(name, value)
    else next.searchParams.delete(name)
    this.navigate(next.pathname + next.search, { replace: true, keepScroll: true })
  }

  private prefetch(event: Event) {
    if (!this.beforeNavigate) return
    const anchor = (event.target as Element | null)?.closest?.('a')
    if (!anchor || anchor === this.lastPrefetched) return
    this.lastPrefetched = anchor
    const url = internalAnchorUrl(anchor)
    if (!url) return
    const target = catalogUrl(new URL(url))
    void this.beforeNavigate(parseRoute(target.pathname))?.catch(() => {})
  }

  private intercept(event: MouseEvent) {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    const anchor = (event.target as Element | null)?.closest?.('a')
    if (!anchor) return
    const url = internalAnchorUrl(anchor)
    if (!url) return
    event.preventDefault()
    this.navigate(url.pathname + url.search + url.hash)
  }
}

export const router = new Router()
