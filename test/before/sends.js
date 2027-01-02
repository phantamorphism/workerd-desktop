export const send = (url, key) => fetch(url, { headers: { authorization: key } }).then(async (r) => `${r.status} ${await r.text()}`, () => "nothing");

export default {
  async fetch(req) {
    const q = new URL(req.url).searchParams;
    return new Response(await send(q.get("url"), q.get("key")));
  },
};
