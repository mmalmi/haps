import { sha256 } from '@hashtree/core'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cdnStore } from '../src/lib/net/hashtree'

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('download block transport', () => {
  it('allows sustained delivery past the idle interval and verifies the completed bytes', async () => {
    const bytes = Uint8Array.of(7, 1, 2, 4)
    const hash = await sha256(bytes)
    vi.useFakeTimers()
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => new Response(new ReadableStream({
      start(controller) {
        const onAbort = () => controller.error(new Error('Aborted'))
        init.signal?.addEventListener('abort', onAbort)
        bytes.forEach((value, i) => setTimeout(() => {
          controller.enqueue(Uint8Array.of(value))
          if (i === bytes.length - 1) {
            init.signal?.removeEventListener('abort', onAbort)
            controller.close()
          }
        }, (i + 1) * 7_000))
      },
    })))
    const result = cdnStore(['https://fixture.invalid']).get(hash)
    await vi.advanceTimersByTimeAsync(28_000)
    expect(await result).toEqual(bytes)
  })

  it('aborts an idle response', async () => {
    const hash = await sha256(Uint8Array.of(5))
    vi.useFakeTimers()
    const aborted = vi.fn()
    vi.stubGlobal('fetch', (_url: string, init: RequestInit) => new Promise((_resolve, reject) => {
      init.signal?.addEventListener('abort', () => { aborted(); reject(new Error('aborted')) })
    }))
    const result = cdnStore(['https://fixture.invalid']).get(hash)
    await vi.advanceTimersByTimeAsync(16_000)
    expect(await result).toBeNull()
    expect(aborted).toHaveBeenCalledOnce()
  })

  it('canceling one download leaves the catalog and another download of the same block active', async () => {
    const bytes = Uint8Array.of(7, 11)
    const hash = await sha256(bytes)
    const active: { signal: AbortSignal; deliver(): void }[] = []
    vi.stubGlobal('fetch', (_url: string, init: RequestInit) => new Promise<Response>((resolve, reject) => {
      const signal = init.signal!
      signal.addEventListener('abort', () => reject(new Error('aborted')), { once: true })
      active.push({ signal, deliver: () => resolve(new Response(bytes)) })
    }))
    const first = new AbortController(), second = new AbortController()
    const servers = ['https://fixture.invalid']
    const cancelled = cdnStore(servers, first.signal).get(hash)
    const catalog = cdnStore(servers).get(hash)
    const surviving = cdnStore(servers, second.signal).get(hash)
    await vi.waitFor(() => expect(active).toHaveLength(3))
    first.abort()
    expect(await cancelled).toBeNull()
    const others = active.filter(request => !request.signal.aborted)
    expect(others).toHaveLength(2)
    others.forEach(request => request.deliver())
    expect(await catalog).toEqual(bytes)
    expect(await surviving).toEqual(bytes)
  })
})
