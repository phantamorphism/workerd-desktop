# Boxes

Runs commands in Linux containers, one for each box, and keeps their files. It needs OrbStack, Docker Desktop, Colima
or Docker itself to be running.

```sh
npm run manager examples/containers
```

`app.json` gives the class a container, and `src/web.ts` starts it, talks to it and saves it, with
[Cloudflare's own API](https://developers.cloudflare.com/containers/). `npm run cloudflare examples/containers` makes the
Wrangler project for the same code.

What Cell does with containers is in [the README](../../README.md#containers).
