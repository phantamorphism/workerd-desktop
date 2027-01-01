// What a binding to something that another app offers is. The host passes the request on.
export default {
  fetch(req, env) {
    const url = new URL(req.url);
    return env.HOST.fetch(new Request(`http://host/app/${env.TO}${url.pathname}${url.search}`, req));
  },
};
