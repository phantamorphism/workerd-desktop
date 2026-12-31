# Cell

An alternative to Electron. An app is a folder of Workers and Durable Objects with an `app.json`. It
runs on [workerd](https://github.com/cloudflare/workerd) and the system's own webview, with its data
in SQLite files on the computer.

This is an early version. [ROADMAP.md](ROADMAP.md) says what works and what comes next.

## Run it

```sh
npm ci && npm link                    # in a clone of this repo, once
cell                                  # the manager: add, edit and run many apps
cell examples/notes                   # opens an app in the manager
cell hello.ts                         # one worker, with no app.json
cell examples/notes --standalone      # by itself, without the manager
```

You need Node 22+, Rust 1.92+ and, on a Mac, macOS 13.5+ with the Xcode command line tools.
On Linux you need [Tauri's packages](https://v2.tauri.app/start/prerequisites/#linux) and a running
keychain, such as GNOME Keyring. The first build takes a few minutes. Without `npm link`, use
`npm run manager` and `npm start examples/notes`.

It isn't on npm yet. Once it is, `npx @phantamorphism/cell .` runs a project with neither a
clone nor Rust. Until then, this builds it from GitHub, and needs what a clone needs:

```sh
npx github:phantamorphism/workerd-desktop .      # npm 12 also wants --allow-git=root, after npx
```

- **There is one manager.** If it's open, the command gives it the app and ends. If not, the command
  opens it, and ends when it closes. Ending the command closes it too.
- **An app you open stays in the manager's list,** as if you had added it there.
- **A file** runs as an app with that one worker, and without bindings. Its `app.json` is made for it,
  in the `files` folder where Cell keeps its data. For bindings, write an `app.json` beside the
  file and open the folder.
- **Standalone data is separate.** An app has one set of data in the manager, and another by itself.

## The manager

- **Apps run inside it.** Pick one in the sidebar, and it has the rest of the window. The others go on as
  they were, with their pages and connections.
- **The sidebar folds** to a strip of app icons. Rest the mouse on one for its name. A green dot says
  that the app runs.
- **The plus** adds an app: from the marketplace, from a folder, or a new one.
- **An app's own settings** are behind the sliders at the top right: its workers, windows, secrets,
  storage and logs, and Restart, Stop and Remove.
- **Open in new window** moves an app's window out of the manager without loading its page again. Closing that
  window, or **Bring back inside**, puts it back. The app runs either way.
- **Windows that a worker opens** get a window of their own.
- **The gear** in the sidebar has Cell's own settings: where apps open, where their data and logs go, and
  which workerd runs them. It can move the data to another folder: the apps stop for that, and start again.
- **Logs** are saved in one file for each app, in `~/Library/Logs/cell` on a Mac and
  `~/.local/share/cell/logs` on Linux.

Closing the manager stops its apps. Those that ran start again with it, unless Settings says not to.

## The marketplace

**Marketplace** in the sidebar shows apps and extensions to install. Each one says what it adds and what
it can reach before it's in.

- **Sources** are where they come from. The first is `examples` in this repo. **Add source** takes any
  folder on your computer, and shows every app in it or in a folder right inside it.
- **An installed app runs from its source's folder,** so keep the folder. A change there counts from the
  app's next start, so there is nothing to update.
- **An extension brings its app along** when that isn't installed yet and a source has it.
- **`description` and `icon`** in an `app.json` are what the marketplace shows, and the sidebar has the icon
  too. Without one, an app gets its first letter.

## An app

```json
{
  "id": "dev.example.chat",
  "name": "Chat",
  "compatibilityDate": "2026-12-01",
  "workers": {
    "web": {
      "main": "src/web.ts",
      "objects": { "Room": {} },
      "bindings": {
        "ROOMS": { "object": "Room" }
      }
    }
  },
  "windows": {
    "main": { "title": "Chat", "width": 460, "height": 560 }
  }
}
```

- **`workers`:** scripts in JavaScript or TypeScript, bundled with esbuild, so npm packages and
  `import page from "./page.html"` work. `objects` lists the Durable Object classes a worker exports.
- **`bindings`:** what a worker finds in `env`. The kinds are `object`, `worker`, `service`, `bucket`, `secret`,
  `windows`, `extensions`, `offered` and `value`, and extensions of Cell can add more. A worker can reach nothing it isn't bound to, apart from the public internet, which
  `"network": "none"` turns off.
- **Secrets:** app.json holds their names. The values are in the system's keychain.
- **`services`:** native programs that start with the app, such as a vault in Rust. Each answers HTTP
  on a Unix socket: it prints `ready` once it listens, then reads one line from stdin, the only
  process id it should answer. See `examples/notes/vault`.
- **`windows`:** what opens with the app, and where in the app each one starts.
- **`access`:** by default only the app's own windows can call it. `"local"` lets in anything on this
  computer, and `port` fixes the port.

`app.schema.json` describes every field. Point `$schema` at it for completion in an editor.

## Files in a bucket

A binding `{ "bucket": "photos" }` gives a worker an R2 bucket, with the same calls and answers as on
Cloudflare. It comes with Cell, so there is nothing to install or to start.

```ts
await env.PHOTOS.put("2026/cat.jpg", req.body, { httpMetadata: { contentType: "image/jpeg" } }); // an R2Bucket
const cat = await env.PHOTOS.get("2026/cat.jpg", { range: req.headers });
```

- **The files are in a folder on your disk,** `buckets/<name>` in the app's own data. Its **Storage** tab
  says where, and how much is in it. The files there have codes for names, so open them through the app.
- **A bucket belongs to its app.** Another app's bucket with the same name is another bucket. For one that
  apps share, install the extension Shared bucket and choose its kind. See [Extensions of Cell](#extensions-of-cell).
- **A new bucket** needs only its name in `app.json`: it's made, empty, when the app starts.

To see it, install Files from the marketplace, or run `examples/files`.

## App windows from a worker

A binding `{ "windows": true }` lets a worker open and control its own app's windows, and no other's.

```ts
import type { Windows } from "@phantamorphism/cell"; // packages/sdk

await env.WINDOWS.open("settings");                                   // listed in app.json
await env.WINDOWS.open("note-7", { path: "/notes/7", title: "Note 7" }); // or not
await env.WINDOWS.setTitle("note-7", "Note 7, edited");
await env.WINDOWS.list();                                             // [{ name, title, focused }]
```

`open`, `close`, `focus` and `setTitle` answer `true`, or `false` when there was nothing to do. On
Cloudflare the same calls answer `false`, so an app with a fallback runs in both places. `examples/chat`
opens each room in its own window this way, and goes to the room in the same page when it can't.

## Extensions

An extension is another app that adds something to this one. It's installed while the app runs, has
its own workerd process and storage, and can call nothing of the app but what the app offers.

The app names the points where things can be added, and the workers that extensions may call:

```json
"accepts": ["command"],
"offers": { "lines": "lines" },
"workers": { "web": { "bindings": { "COMMANDS": { "extensions": "command" } } } }
```

```ts
for (const command of await env.COMMANDS.list()) {      // the ones that run now
  await env.COMMANDS.call(command.key, "http://command/roll"); // command.info is what it says about itself
}
```

The extension says what it adds and binds to what it needs:

```json
"extends": { "app": "dev.example.chat", "adds": [{ "to": "command", "worker": "tools", "info": { "name": "roll" } }] },
"workers": { "tools": { "main": "src/tools.ts", "bindings": { "LINES": { "offered": "lines" } } } }
```

`env.LINES.fetch()` reaches the app's `lines` worker, which finds the caller's id in `x-called-by`.
The host sets that header, so nobody can claim another's. To see it, run `examples/chat` in the manager, open its
settings at **Extensions**, install Chat tools from the marketplace and type `/roll 2d6` in the chat.

## Extensions of Cell

An extension can also add a kind of binding to Cell itself, for every app. Once it's installed, its kind is
in the list under **Add binding**, next to Cell's own. Apps that give the same name get the same thing.

To see it, install **Shared bucket** from the marketplace, then choose its kind in two apps and type the
same name in both. An app's code still sees an ordinary R2 bucket, so nothing in it changes:

```json
"FILES": { "bucket": { "from": "dev.example.shared-bucket/bucket", "name": "photos" } }
```

The extension names its kinds in its `app.json`:

```json
"kinds": {
  "bucket": { "name": "Shared bucket", "about": "Files for more than one app.", "gives": "bucket", "bucket": "shared" }
}
```

- **`name` and `about`** are what the list shows.
- **`gives`** is what the app's worker gets: a `bucket`, or something to `fetch`. The binding for the second is
  `{ "added": { "from": "<id>/<kind>", "name": "..." } }`.
- **What answers** is a `worker` of the extension, or for buckets also a `bucket` of its own, as here. A worker
  finds the name first in the path, and the app that calls in `x-called-by`. For a bucket it answers the HTTP
  that workerd describes at `ClusterBucket` in `workerd.capnp`.
- **An app reaches only the names in its own `app.json`,** and the marketplace shows them before you install it.
- **When the extension isn't running,** those calls fail and the app's log says why. They wait while it starts.

On Cloudflare a shared bucket is the R2 bucket with that same name. Other added kinds aren't there, and a
published app can't bring an extension along yet.

## Publish one app

```sh
npm run package examples/notes
```

This makes a desktop app with the name, `version` and `icon` from `app.json`: a `.app` on a Mac, a
`.deb` on Linux. It holds workerd, the bundled workers and the app's native services, and needs
neither this repo nor esbuild. A `.app` is a folder that acts as one file. `workerd compile` makes
one bare program instead, but it adds the config after the end of the signed part, so expect macOS
signing to refuse it.

Without `APPLE_SIGNING_IDENTITY`, a Mac build is signed for your own Mac only. To give it to others
you need a Developer ID certificate and
[Tauri's signing settings](https://v2.tauri.app/distribute/sign/macos/).

A published app can't ask for its secrets yet, so `env` holds `null` for those that aren't in the
keychain.

## Deploy to Cloudflare

```sh
npm run cloudflare examples/notes
```

This makes a Wrangler project for each worker in `dist/cloudflare/notes`, from the same `app.json`
and with the same bundled code, and prints the commands to try and deploy them. It deploys nothing.

- **Native services** don't run there. A service's `cloudflare` names a worker that takes its place,
  like `examples/notes/src/vault.cloudflare.ts`.
- **Secrets** are Worker secrets with the same names in `env`.
- **Buckets** are R2 buckets, with the app's id before their name. Make them before the first deploy: the
  commands to do that are printed too.
- **Windows and extensions** aren't there: `open()` answers `false` and `list()` is empty.
- **Anyone with the address can open it.** On the desktop only the app's own windows can. Put sign-in
  in front, for example with Cloudflare Access.
- **Data** isn't copied between the two.

## Release

`npm run npm` makes the npm packages for this system in `dist/npm`: the command, and the desktop
programs. The **npm packages** workflow does it for every system. It runs only when you start it, and
publishes nothing. To publish, the programs go first:

```sh
gh workflow run npm.yml                          # and wait for it to finish
gh run download -n npm-packages -D release
npm publish --access public ./release/phantamorphism-cell-darwin-arm64-0.1.0.tgz   # then darwin-x64, linux-arm64, linux-x64
npm publish --access public ./release/phantamorphism-cell-0.1.0.tgz
```

## How it works

```
manager or shell (Tauri) -- supervisor -- workerd, app 1 -- its native services
                                       '- workerd, app 2
```

- **One process per app.** Adding, restarting or crashing one leaves the others alone.
- **The supervisor** is the same program run a second time. If the window's process dies, its stdin
  closes and it stops everything, so nothing is left behind.
- **Data** is in `~/Library/Application Support/cell/apps/<id>` on a Mac and
  `~/.local/share/cell/apps/<id>` on Linux, unless the manager's settings name another folder. An app run on its own has its own folder there.
- **An app's port** only answers its own windows. Each launch has a new session that the windows
  carry in a cookie, and every app has its own cookie store.
- **An app inside the manager** is a webview of its own over the manager's page, not a frame in it.
  Tauri's commands are allowed for the manager's page by name, so an app can call none of them.

## Use it as a library

`crates/host` runs apps with no windows, and `crates/desktop` adds the windows. The manager and the
shell are both built on them.

```rust
cell_host::init(); // first in main

let host = Host::new(Tools::beside_this_program(), &data, |event| println!("{event:?}"))?;
let id = host.start("examples/notes".as_ref())?;   // others keep running
let url = host.window_url(&id, "/")?;
host.stop(&id);
```

`cell_desktop::Windows` shows a host's apps in windows. Give it a `Home` to show them inside a
window of yours, as `crates/manager` does.

## In this repo

| Folder | What it is |
| --- | --- |
| `crates/host` | The library: app.json, the workerd config, the supervisor, secrets |
| `crates/desktop` | App windows, on Tauri |
| `crates/shell` | Runs one app as a program of its own |
| `crates/manager` | The manager and its UI |
| `packages/sdk` | The npm package: the command, and the types that workers import |
| `examples` | Notes, with a native vault in Rust, Chat, over WebSockets, an extension of Chat, Files, in a bucket, and Shared bucket, an extension of Cell |

```sh
npm test                 # the library, against real workerd processes
npm run test:ui          # the manager and the shell in real windows. Linux only, see test/ui.sh
npm run test:package     # a published app, away from this repo. Linux only
npm run test:npm         # the npm packages, installed in an empty project. Linux only
npm run test:cloudflare  # the Wrangler projects, under a dry run and `wrangler dev`
```

## Known limits

- workerd isn't a hardened sandbox, and neither is this. Run only apps you trust.
- workerd marks its on-disk storage as experimental, so its version is pinned in `package.json`.
- Buckets use workerd's own R2, which is experimental as well. A file's name can't have `.` or `..`
  between slashes there, and one part of an upload in parts can be 64 MB at most.
- An extension and its app call each other with `fetch`. WebSockets and RPC don't cross between them.
- Anything that an extension's workers can reach themselves, such as the internet, is up to its own
  `app.json`. The manager shows it before installing.
- A copy of the manager from npm has no examples, so its marketplace starts without a source.
- Several webviews in one window is a feature that Tauri still calls unstable, so its API may change.
- Changing a worker's code needs a restart of that app.
- Before macOS 14, the apps in one manager share their web storage.
- Windows, the operating system, isn't supported yet.
