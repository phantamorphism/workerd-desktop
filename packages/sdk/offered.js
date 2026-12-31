// What an extension's binding to something its app offers is. The host passes the request on.
export default {
  fetch(req, env) {
    const url = new URL(req.url);
    return env.HOST.fetch(new Request(`http://host/offered/${env.NAME}${url.pathname}${url.search}`, req));
  },
};
