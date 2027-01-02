// Stands in front of a worker that other apps may call, and says who does. The one who deploys an app writes its id into
// the binding, so the app can't claim another's.
export default {
  fetch(req, env, ctx) {
    const to = new Request(req);
    to.headers.set("x-called-by", ctx.props?.app ?? "");
    return env.TO.fetch(to);
  },
};
