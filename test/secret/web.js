export default { fetch: (req, env) => Response.json({ key: env.KEY, other: env.OTHER, names: Object.keys(env) }) };
