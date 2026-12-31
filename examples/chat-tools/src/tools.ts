// Two commands for the chat example. LINES is all of the chat that this can reach.
export default {
  async fetch(req, env) {
    const { args, room } = await req.json<{ args: string; room: string }>();
    if (new URL(req.url).pathname === "/count") {
      const lines = await (await env.LINES.fetch(`http://chat/?room=${room}`)).json<string[]>();
      return new Response(`${room} has ${lines.length} lines`);
    }
    const [, count, sides] = /^(\d{1,2})d(\d{1,3})$/.exec(args) ?? [null, "1", "6"];
    const rolls = Array.from({ length: +count }, () => 1 + (crypto.getRandomValues(new Uint32Array(1))[0] % Math.max(+sides, 1)));
    return new Response(`${count}d${sides}: ${rolls.join(" + ")} = ${rolls.reduce((a, b) => a + b, 0)}`);
  },
} satisfies ExportedHandler<{ LINES: Fetcher }>;
