import { artworkCid, artworkSource } from './artwork.ts'

/** Display fields on signed kind-32267 events. Package and release identity comes from the original coordinate. */
export function isIrisScreenshot(url: string): boolean {
  return typeof url === 'string' && /^https:\/\/cdn\.iris\.to\/[a-f0-9]{64}\.png$/.exec(url)?.[0] === url
}

export function isIrisIcon(url: string): boolean {
  return typeof url === 'string' && /^https:\/\/cdn\.iris\.to\/[a-f0-9]{64}\.(?:png|webp|jpg|jpeg)$/.exec(url)?.[0] === url
}

export function listingImage(url: string, androidField?: 'icon' | 'image'): boolean {
  if (!androidField && artworkCid(url)) return true
  const match = /^https:\/\/(cdn\.zapstore\.dev|cdn\.iris\.to|upload\.iris\.to)\/[a-f0-9]{64}(?:\.(?:png|webp|jpg|jpeg))?$/.exec(url)
  return !!match && match[0] === url &&
    (!androidField || match[1] === 'cdn.zapstore.dev' ||
      (androidField === 'image' && isIrisScreenshot(url)) ||
      (androidField === 'icon' && isIrisIcon(url)))
}

export function nativeListingMetadata(tags: string[][]) {
  function one(key: string, limit: number) {
    const matches = tags.filter(t => t[0] === key)
    const value = matches[0]?.[1]
    return matches.length === 1 && value && value.length <= limit ? value : undefined
  }
  const icon = one('icon', 256)
  return {
    name: one('name', 200),
    summary: one('summary', 360),
    description: one('description', 4096),
    icon: icon && listingImage(icon) ? artworkSource(icon) : undefined,
    images: [...new Set(tags.filter(t => t[0] === 'image' && listingImage(t[1])).map(t => t[1]))].slice(0, 8).map(artworkSource),
  }
}

export function hasMarkdownSyntax(text: string): boolean {
  return (
    /\r?\n/.test(text) ||
    /(?:^|\s)(?:#{1,6}\s|[-*+]\s|\d+\.\s|>\s)/.test(text) ||
    /(?:\*\*|__|~~|`[^`]+`|\[[^\]]+\]\([^)]+\)|https?:\/\/)/.test(text) ||
    /(?:^|[\s(])(?:\*[^*\s]|_[^_\s])/.test(text)
  )
}

export function resolvePackageDescriptions(
  input: {
    nativeSummary?: string
    nativeDescription?: string
    headDescription?: string
    zapSummary?: string
    zapDescription?: string
  },
  summarize: (raw: string, max?: number) => string,
): { summaryText: string; longDescription?: string } {
  const zapSummaryIsTruncatedDesc = Boolean(
    input.zapDescription && input.zapSummary && input.zapDescription.startsWith(input.zapSummary.slice(0, 120)),
  )
  const head = input.headDescription?.trim() || undefined
  const nativeSummary = input.nativeSummary?.trim() || undefined
  const nativeDescription = input.nativeDescription?.trim() || undefined
  const zapDescription = input.zapDescription?.trim() || undefined
  const zapSummary = input.zapSummary?.trim() || undefined

  if (nativeDescription) {
    const rawSummary = nativeSummary ?? (head && !nativeDescription.startsWith(head.slice(0, 120)) ? head : '')
    const summaryText = rawSummary ? summarize(rawSummary, 360) : ''
    return {
      summaryText,
      longDescription: nativeDescription !== summaryText ? nativeDescription : undefined,
    }
  }

  if (head) {
    if (!nativeSummary && hasMarkdownSyntax(head)) {
      return { summaryText: '', longDescription: head }
    }
    if (nativeSummary) {
      const summaryText = summarize(nativeSummary, 360)
      const longDescription = head !== nativeSummary && !head.startsWith(nativeSummary.slice(0, 120)) ? head : undefined
      return { summaryText, longDescription }
    }
    return { summaryText: head, longDescription: undefined }
  }

  if (nativeSummary) {
    return { summaryText: summarize(nativeSummary, 360), longDescription: zapDescription }
  }

  const summaryText = zapSummary && !zapSummaryIsTruncatedDesc ? summarize(zapSummary, 360) : ''
  const longDescription =
    zapDescription && (zapSummaryIsTruncatedDesc || zapDescription !== zapSummary) ? zapDescription : undefined
  return {
    summaryText,
    longDescription: longDescription && longDescription !== summaryText ? longDescription : undefined,
  }
}
