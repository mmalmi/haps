import { describe, expect, it } from 'vitest'
import { iconUrlForBytes } from '../src/lib/icons'
import { safeReturnPath } from '../src/lib/router.svelte'

describe('catalog-web XSS and redirect hardening', () => {
  it('encodes untrusted SVG icons as opaque data URLs instead of same-origin blob URLs', () => {
    const bytes = new TextEncoder().encode('<svg xmlns="http://www.w3.org/2000/svg"></svg>')
    const url = iconUrlForBytes('image/svg+xml', bytes)
    expect(url.startsWith('data:image/svg+xml;base64,')).toBe(true)
    expect(url.startsWith('blob:')).toBe(false)
  })

  it('keeps post-login redirects strictly same-origin and blocks backslash smuggling', () => {
    const origin = 'https://appstore.iris.to'
    expect(safeReturnPath('/npub1abc/app?tab=1#top', origin)).toBe('/npub1abc/app?tab=1#top')
    expect(safeReturnPath('#/npub1abc/app?platform=linux', origin)).toBe('/#/npub1abc/app?platform=linux')
    expect(safeReturnPath('/#/npub1abc/app?platform=linux', origin)).toBe('/#/npub1abc/app?platform=linux')
    expect(safeReturnPath('#//evil.example/phish', origin)).toBe('/')
    expect(safeReturnPath('/#//evil.example/phish', origin)).toBe('/')
    expect(safeReturnPath('/\\evil.example/phish', origin)).toBe('/')
    expect(safeReturnPath('//evil.example/phish', origin)).toBe('/')
    expect(safeReturnPath('https://evil.example', origin)).toBe('/')
    expect(safeReturnPath('javascript:void(0)', origin)).toBe('/')
  })
})
