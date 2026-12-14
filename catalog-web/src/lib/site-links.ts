export const owner = 'npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm'
export const HAPS_SOURCE_URL = `https://git.iris.to/#/${owner}/haps`

// A Drive gateway serves files on separate origins, without the web server's redirects.
export function siteLinks({ hostname, protocol, port }: Pick<Location, 'hostname' | 'protocol' | 'port'>) {
  const drive = hostname.endsWith('.iris.localhost')
  const hosted = hostname.endsWith('.hashtree.cc')
  const file = drive || hosted ? 'index.html' : ''
  const gateway = (tree: string) => `${protocol}//${tree}.${owner}.iris.localhost${port ? ':' + port : ''}`
  const launcher = `https://apps.iris.to/#/${owner}`
  return {
    hosted,
    portable: drive || hosted,
    install: '/install/' + file,
    publish: '/publish/' + file,
    gamesOrigin: drive ? gateway('games') : 'https://games.iris.to',
    games: drive ? gateway('games') + '/create.html'
      : hosted ? launcher + '/games/create.html?htree=1' : 'https://games.iris.to/create',
    guide: hosted ? launcher + '/appstore/publish/index.html?htree=1' : '',
    markdown: hosted ? `htree://${owner}/appstore/publish.md` : '',
  }
}
