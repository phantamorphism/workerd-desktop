// The bucket answers by itself, so there's nothing for a worker to do.
export default { fetch: () => new Response(null, { status: 404 }) } satisfies ExportedHandler;
