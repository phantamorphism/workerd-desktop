// Says who asks for what.
export default {
  async fetch(req) {
    const url = new URL(req.url);
    return new Response(`${req.headers.get("x-called-by")} ${req.method} ${url.pathname}${url.search} ${await req.text()}`.trim());
  },
};
