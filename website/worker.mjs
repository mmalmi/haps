const canonical = 'haps.iris.to';

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // Serve the same release-owned script on both domains, including for
    // existing clients which download it without following redirects.
    if (url.pathname === '/install.sh') return env.ASSETS.fetch(request);
    if (url.hostname === canonical) return env.ASSETS.fetch(request);
    url.protocol = 'https:';
    url.host = canonical;
    return Response.redirect(url.href, 308);
  }
};
