import { siteLinks } from './site-links'

export function enhanceGuide(root: HTMLElement) {
  const links = siteLinks(location)
  for (const link of root.querySelectorAll<HTMLAnchorElement>('a')) {
    if (link.href === 'https://games.iris.to/create') {
      link.href = links.games
      if (links.hosted) {
        link.target = '_top'
        link.rel = 'noopener noreferrer'
      }
    } else if (link.href === 'https://appstore.iris.to/install/' || link.getAttribute('href') === '/install/') {
      link.href = links.install
    }
  }

  const url = new URL(links.publish, location.href)
  const markdown = links.markdown || new URL('/publish.md', url)

  function updateSection() {
    const section = document.getElementById(location.hash.slice(1))
    if (section && root.contains(section)) {
      if (section instanceof HTMLDetailsElement) section.open = true
      section.scrollIntoView()
    }
    for (const link of root.querySelectorAll<HTMLAnchorElement>('nav a')) {
      if (link.hash === location.hash) link.setAttribute('aria-current', 'location')
      else link.removeAttribute('aria-current')
    }
  }
  updateSection()
  window.addEventListener('hashchange', updateSection)

  const message = root.querySelector('[role=status]')!
  function copyButton(id: string, value: string) {
    const button = root.querySelector<HTMLButtonElement>('#' + id)!
    button.hidden = false
    button.onclick = async () => {
      try {
        await navigator.clipboard.writeText(value)
        message.textContent = 'Copied'
      } catch {
        message.textContent = value
      }
    }
  }

  copyButton('link', links.guide || url.href)
  copyButton('prompt', `Follow ${markdown} to prepare a Haps package for my project. Check the existing publisher and release history. Test the staged files, pack locally and report the result. Publish only if I ask, then verify the release. For browser games, test the game page on Iris Games and give me that link first. For native apps, give me the install command.`)
  return () => window.removeEventListener('hashchange', updateSection)
}
