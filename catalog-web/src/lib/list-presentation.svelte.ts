// A list that does not jump. Based on nostreddit's feed presentation: it keeps
// IDs only, so card content stays live while the order is held. The first
// paint waits until the sources finish, for at most FIRST_PAINT_MS. After it,
// cards that start above the bottom of the viewport never move. Cards below
// them take their new places quietly, and `pending` offers the rest.

export const FIRST_PAINT_MS = 1500

function sameOrder(a: string[], b: string[]) {
  return a === b || (a.length === b.length && a.every((id, i) => id === b[i]))
}

export class ListPresentation {
  ids = $state.raw<string[]>([])
  pending = $state(false)
  painted = $state(false)

  private latest: string[] = []
  private scope: string | undefined
  private timer: ReturnType<typeof setTimeout> | undefined
  private started = 0

  /** @param viewportSlots how many shown cards start above the bottom of the viewport */
  constructor(private viewportSlots: () => number) {}

  /** A new ranking. A new search or filter applies at once. */
  update(scope: string, ids: string[], loading: boolean) {
    this.latest = ids
    const first = this.scope === undefined
    if (scope !== this.scope) {
      this.scope = scope
      this.cancel()
      if (!first || this.painted) return this.set(ids, false)
    }
    if (!this.painted) {
      if (!loading) return this.set(ids, false)
      this.timer ??= setTimeout(() => this.reveal(), FIRST_PAINT_MS)
      return
    }
    const available = new Set(ids)
    const permitted = this.ids.filter((id) => available.has(id))
    if (permitted.length !== this.ids.length) this.set(permitted, this.pending)
    if (sameOrder(this.ids, ids)) {
      this.cancel()
      this.set(this.ids, false)
    } else {
      this.schedule()
    }
  }

  /** Call when the viewport or list size changes. */
  viewportChanged = () => {
    if (this.pending && this.timer === undefined) this.schedule()
  }

  reveal() {
    this.cancel()
    this.set(this.latest, false)
  }

  destroy() {
    this.cancel()
  }

  private schedule() {
    this.started ||= performance.now()
    clearTimeout(this.timer)
    // A bounded burst window: wait for 120 ms of quiet, at most 480 ms.
    this.timer = setTimeout(() => this.flush(), Math.max(0, Math.min(120, 480 - (performance.now() - this.started))))
  }

  private cancel() {
    clearTimeout(this.timer)
    this.timer = undefined
    this.started = 0
  }

  private flush() {
    this.cancel()
    const latest = this.latest
    const shown = this.ids
    const retained = shown.slice(0, shown.length ? this.viewportSlots() : 0)
    // New cards may appear below the fold; cards above it never move.
    if (retained.every((id, i) => latest[i] === id)) return this.set(latest, false)
    const kept = new Set(retained)
    this.set([...retained, ...latest.filter((id) => !kept.has(id))], true)
  }

  private set(ids: string[], pending: boolean) {
    this.painted = true
    if (sameOrder(ids, this.ids)) ids = this.ids
    if (ids !== this.ids) this.ids = ids
    if (pending !== this.pending) this.pending = pending
  }
}
