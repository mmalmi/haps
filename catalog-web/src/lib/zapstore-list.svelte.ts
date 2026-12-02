// Signed Android listings from Zapstore's relay, merged into the one app list.
import { readZapstore } from './net/nostr'
import { latestByAddress, parseApp, type ZapApp } from './zapstore'
import { SOFTWARE_KIND } from './haps/model'

const PAGE = 24
const MAX = 256

export class ZapstoreListing {
  apps = $state.raw<ZapApp[]>([])
  status = $state<'loading' | 'ready' | 'error'>('loading')
  more = $state(false)

  private limit = PAGE
  private term = ''
  private controller: AbortController | undefined
  private timer: ReturnType<typeof setTimeout> | undefined

  /** Searches on the relay; typing waits briefly before each query. */
  search(term: string) {
    term = term.trim()
    if (term === this.term && this.controller) return
    this.term = term
    this.limit = PAGE
    this.load(term ? 350 : 0)
  }

  showMore() {
    if (!this.more) return
    this.limit = Math.min(MAX, this.limit * 2)
    this.load(0)
  }

  retry() {
    this.load(0)
  }

  destroy() {
    clearTimeout(this.timer)
    this.controller?.abort()
  }

  private load(delay: number) {
    this.destroy()
    const controller = (this.controller = new AbortController())
    const term = this.term
    const size = this.limit
    this.status = 'loading'
    this.timer = setTimeout(async () => {
      try {
        const events = await readZapstore({ kinds: [SOFTWARE_KIND], ...(term ? { search: term } : {}), limit: size }, controller.signal)
        if (controller.signal.aborted) return
        const words = term.toLowerCase().split(/\s+/).filter(Boolean)
        this.apps = latestByAddress(events.map(parseApp)).filter((app) => {
          const tags = app.event.tags.filter((t) => t[0] === 't').map((t) => t[1])
          const text = [app.name, app.id, app.summary, app.event.content, ...tags].join(' ').toLowerCase()
          return words.every((word) => text.includes(word))
        })
        this.more = events.length === size && size < MAX
        this.status = 'ready'
      } catch {
        if (!controller.signal.aborted) {
          this.apps = []
          this.status = 'error'
        }
      }
    }, delay)
  }
}
