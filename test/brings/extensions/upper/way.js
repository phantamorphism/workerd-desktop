export default { fetch: (req) => new Response(`${new URL(req.url).pathname.slice(1).toUpperCase()} 1`) };
