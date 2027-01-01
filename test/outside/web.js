// Says what reaches it, for test/outside.mjs.
let streams = 0;

const PAGE = `<!doctype html><title>Out</title><h1>in</h1><pre id="said"></pre><script>(async () => {
  const said = {};
  said.echo = (await (await fetch("/echo")).json()).headers["cell-caller"];
  said.cookie = document.cookie;
  const ws = new WebSocket("wss://" + location.host + "/ws");
  said.ws = await new Promise((done) => { ws.onopen = () => ws.send("hi"); ws.onmessage = (e) => done(e.data); ws.onerror = () => done("no"); });
  document.getElementById("said").textContent = JSON.stringify(said);
})()</script>`;

export default {
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname === "/page") return new Response(PAGE, { headers: { "content-type": "text/html" } });
    if (url.pathname === "/streams") return Response.json(streams);
    if (url.pathname === "/size") return new Response(req.body ? String((await req.arrayBuffer()).byteLength) : new Uint8Array(3_000_000));
    if (url.pathname === "/echo/slow") {
      streams++;
      req.signal.addEventListener("abort", () => streams--);
      await new Promise((done) => setTimeout(done, 20_000));
      return new Response("late");
    }
    if (url.pathname === "/echo/cookie") return new Response("", { headers: [["set-cookie", "a=b"], ["set-cookie", "__Host-cell-123456789012=x; Secure; Path=/"], ["Set-Cookie", "__host-cell-1=x"]] });
    if (url.pathname === "/ws") {
      const [theirs, ours] = Object.values(new WebSocketPair());
      ours.accept();
      ours.addEventListener("message", (e) => ours.send(`echo ${e.data}`));
      return new Response(null, { status: 101, webSocket: theirs });
    }
    if (url.pathname === "/stream") {
      let n = 0, timer;
      streams++;
      const body = new ReadableStream({
        start(c) { timer = setInterval(() => c.enqueue(new TextEncoder().encode(`data: ${n++}\n\n`)), 200); },
        cancel() { clearInterval(timer); streams--; },
      });
      return new Response(body, { headers: { "content-type": "text/event-stream" } });
    }
    return Response.json({ url: req.url, method: req.method, headers: Object.fromEntries(req.headers), body: req.body ? await req.text() : null });
  },
};
