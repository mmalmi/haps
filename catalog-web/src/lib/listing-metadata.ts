/** Display fields on signed kind-32267 events. Package and release identity comes from the original coordinate. */
export function isIrisScreenshot(url: string): boolean {
  return typeof url === 'string' && /^https:\/\/cdn\.iris\.to\/[a-f0-9]{64}\.png$/.exec(url)?.[0] === url
}

export function isIrisIcon(url: string): boolean {
  return typeof url === 'string' && /^https:\/\/cdn\.iris\.to\/[a-f0-9]{64}\.(?:png|webp|jpg|jpeg)$/.exec(url)?.[0] === url
}

export function listingImage(url: string, androidField?: 'icon' | 'image'): boolean {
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
    icon: icon && listingImage(icon) ? icon : undefined,
    images: [...new Set(tags.filter(t => t[0] === 'image' && listingImage(t[1])).map(t => t[1]))].slice(0, 8),
  }
}
