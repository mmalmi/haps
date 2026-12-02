export default {
  fetch(request, env) {
    const url = new URL(request.url);
    // Existing installers may fetch this file without following redirects.
    if (url.pathname === '/install.sh') return env.ASSETS.fetch(request);
    return Response.redirect('https://haps.iris.to' + url.pathname + url.search, 308);
  }
};
