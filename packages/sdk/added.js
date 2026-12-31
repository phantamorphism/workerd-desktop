// What a binding of a kind that an extension adds is. The host passes the request on to the extension.
export default {
  fetch(req, env) {
    const url = new URL(req.url);
    return env.HOST.fetch(new Request(`http://host/added/${env.AT}${url.pathname}${url.search}`, req));
  },
};
