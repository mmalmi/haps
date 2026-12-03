export default {
  fetch(request, env) {
    const url = new URL(request.url);
    // Older install commands expect the script body without a redirect.
    if (url.pathname === '/install.sh') {
      if (request.method !== 'GET' && request.method !== 'HEAD') {
        return new Response(null, { status: 405, headers: { Allow: 'GET, HEAD' } });
      }
      const headers = new Headers();
      for (const name of ['Range', 'If-Range', 'If-None-Match', 'If-Modified-Since']) {
        if (request.headers.has(name)) headers.set(name, request.headers.get(name));
      }
      return env.CATALOG.fetch('https://appstore.iris.to/install.sh', { method: request.method, headers });
    }
    return Response.redirect('https://appstore.iris.to' + url.pathname + url.search, 308);
  }
};
