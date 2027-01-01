import { asks } from "./asks.js";

export default {
  async fetch(req, env) {
    const url = new URL(req.url), from = url.searchParams.get("from");
    if (url.pathname === "/none") return env.NONE.fetch(`http://none/${url.searchParams.get("then")}?${url.searchParams}`);
    if (url.pathname === "/own") return Response.json(await asks(from));
    const code = `const asks = ${asks}; export default { async fetch(req) { return Response.json(await asks(new URL(req.url).searchParams.get("from"))); } };`;
    const its = { compatibilityDate: "2026-12-01", mainModule: "a.js", modules: { "a.js": code } };
    if (url.pathname === "/shut") its.globalOutbound = null;
    return env.LOADER.load(its).getEntrypoint().fetch(req);
  },
};
