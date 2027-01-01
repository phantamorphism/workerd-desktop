# Containers, a trial

`npm run manager trials/containers` opens **Boxes**, an app that runs commands in Linux containers. It
needs a running Docker engine: OrbStack, Docker Desktop, Colima or Docker on Linux. It isn't in the
marketplace, and nothing here is final.

An object asks for a container in `app.json`, and its class finds it as `ctx.container`:

```json
"objects": {
  "Box": { "container": { "images": { "base": { "dockerfile": "container/Dockerfile" } } } }
}
```

```ts
this.ctx.container.start({ image: this.ctx.container.images.base, enableInternet: false });
await this.ctx.container.getTcpPort(8080).fetch("http://box/");
await this.ctx.container.exec(["sh", "-c", "ls"]);
```

This is [Cloudflare's own API](https://developers.cloudflare.com/containers/), and workerd carries it out
with Docker by itself. `npm run cloudflare trials/containers` makes the Wrangler project for the same
code. It passes a dry run and works under `wrangler dev`. It hasn't been deployed.

## What Cell adds

`crates/host/src/engine.rs` has all of it.

- **Images:** it finds Docker, builds the images when the app starts, and says what to do if Docker is off.
- **A gate:** workerd talks to a socket of Cell's, which passes everything on to Docker but changes one
  thing. workerd's helper container publishes a port on every address of the computer and asks for no
  password, so anyone on the same network could call a container. The gate opens it to this computer only.
- **Cleanup:** each run of an app has a label of its own. When the app stops, however it stops, the
  supervisor removes what has that label. If the supervisor itself is killed, Cell's next start does it.

`npm run test:containers` tests this against real containers.

## What it doesn't do

- **Files are gone when a container stops,** as on Cloudflare. A snapshot keeps them, as an image in Docker.
  Nothing removes old snapshots yet, or an app's images when you remove the app.
- **A container can reach servers on this computer** through `host.docker.internal`, with
  `enableInternet: false` too.
- **`instance`** sets no memory or CPU limit here.
- **Folders** of this computer can't be mounted.
- **A published app** can't bring its containers along, and says so.
- **Not tried on a Mac,** nor a container that reaches the internet: the trial ran on Linux, without a route out.
- workerd says that its Docker support is for local development and testing only.
