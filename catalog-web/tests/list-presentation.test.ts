import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FIRST_PAINT_MS, ListPresentation } from '../src/lib/list-presentation.svelte'

describe('ListPresentation', () => {
  let slots = 0
  let list: ListPresentation
  beforeEach(() => {
    vi.useFakeTimers()
    slots = 0
    list = new ListPresentation(() => slots)
  })
  afterEach(() => vi.useRealTimers())
  const settle = () => vi.advanceTimersByTime(500)

  it('holds the first paint until the sources finish', () => {
    list.update('', ['a'], true)
    list.update('', ['b', 'a'], true)
    expect(list.painted).toBe(false)
    list.update('', ['c', 'b', 'a'], false)
    expect(list.ids).toEqual(['c', 'b', 'a'])
  })

  it('paints what it has after the first-paint limit', () => {
    list.update('', ['a'], true)
    vi.advanceTimersByTime(FIRST_PAINT_MS)
    expect(list.ids).toEqual(['a'])
    expect(list.painted).toBe(true)
  })

  it('applies a new search or filter at once', () => {
    list.update('', ['a', 'b'], false)
    slots = 2
    list.update('q=x', ['b'], true)
    expect(list.ids).toEqual(['b'])
    expect(list.pending).toBe(false)
  })

  it('keeps cards on screen in place after the first paint, even at the top', () => {
    list.update('', ['a', 'b', 'c', 'd'], false)
    slots = 2
    list.update('', ['c', 'a', 'b', 'd'], true)
    settle()
    expect(list.ids).toEqual(['a', 'b', 'c', 'd'])
    expect(list.pending).toBe(true)
    list.reveal()
    expect(list.ids).toEqual(['c', 'a', 'b', 'd'])
    expect(list.pending).toBe(false)
  })

  it('reorders below the fold and adds new cards there quietly', () => {
    list.update('', ['a', 'b', 'c'], false)
    slots = 1
    list.update('', ['a', 'x', 'c', 'b'], false)
    settle()
    expect(list.ids).toEqual(['a', 'x', 'c', 'b'])
    expect(list.pending).toBe(false)
  })

  it('fills an empty first paint directly', () => {
    list.update('', [], true)
    vi.advanceTimersByTime(FIRST_PAINT_MS)
    list.update('', ['a', 'b'], true)
    settle()
    expect(list.ids).toEqual(['a', 'b'])
    expect(list.pending).toBe(false)
  })

  it('removes cards that leave the ranking at once', () => {
    list.update('', ['a', 'b'], false)
    slots = 2
    list.update('', ['b'], false)
    expect(list.ids).toEqual(['b'])
  })
})
