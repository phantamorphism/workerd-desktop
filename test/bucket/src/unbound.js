// It has no binding to a bucket, so it should reach none.
export default {
  async fetch(_, env) {
    const reached = [];
    for (const name of ["host/bucket/files", "host/files/files", "buckets"]) {
      try { if ((await fetch(`http://${name}/?list`)).ok) reached.push(name); } catch { /* as it should be */ }
    }
    return Response.json({ bindings: Object.keys(env), reached });
  },
};
