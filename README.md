# workerd desktop

An alternative to Electron. An app is a folder of Workers and Durable Objects with an `app.json`. It
runs on [workerd](https://github.com/cloudflare/workerd) and the system's own webview, with its data
in SQLite files on the computer.

This is an early version. [ROADMAP.md](ROADMAP.md) says what works and what comes next.

## Run it

You need Node 22+, Rust 1.92+ and, on a Mac, macOS 13.5+ with the Xcode command line tools.
On Linux you need [Tauri's packages](https://v2.tauri.app/start/prerequisites/#linux) and a running
keychain, such as GNOME Keyring.

```sh
npm ci
npm run manager              # the manager: add, edit and run many apps
npm start examples/notes     # one app, as a program of its own
```

The first build takes a few minutes. In the manager, choose **Add app** and give it `examples/notes`
or `examples/chat`, or make one with **New app**.

## The manager

- **Apps run inside it.** Pick one in the sidebar to see it. The others go on as they were, with
  their pages and connections.
- **Open in new window** moves an app's window out of the manager without loading its page again. Closing that
  window, or **Bring back inside**, puts it back. The app runs either way.
- **Windows that a worker opens** get a window of their own.
- **Settings** says where apps open, where their data and logs go, and which workerd runs them. It
  can move the data to another folder: the apps stop for that, and start again.
- **Logs** are saved in one file for each app, in `~/Library/Logs/workerd-manager` on a Mac and
  `~/.local/share/workerd-manager/logs` on Linux.

Closing the manager stops its apps. Those that ran start again with it, unless Settings says not to.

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
- **`bindings`:** what a worker finds in `env`. The kinds are `object`, `worker`, `service`, `secret`,
  `windows`, `extensions`, `offered` and `value`. A worker can reach nothing it isn't bound to, apart from the public internet, which
  `"network": "none"` turns off.
- **Secrets:** app.json holds their names. The values are in the system's keychain.
- **`services`:** native programs that start with the app, such as a vault in Rust. Each answers HTTP
  on a Unix socket: it prints `ready` once it listens, then reads one line from stdin, the only
  process id it should answer. See `examples/notes/vault`.
- **`windows`:** what opens with the app, and where in the app each one starts.
- **`access`:** by default only the app's own windows can call it. `"local"` lets in anything on this
  computer, and `port` fixes the port.

`app.schema.json` describes every field. Point `$schema` at it for completion in an editor.

## App windows from a worker

A binding `{ "windows": true }` lets a worker open and control its own app's windows, and no other's.

```ts
import type { Windows } from "workerd-desktop"; // packages/sdk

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
**Extensions** tab, install `examples/chat-tools` and type `/roll 2d6` in the chat.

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
- **Windows and extensions** aren't there: `open()` answers `false` and `list()` is empty.
- **Anyone with the address can open it.** On the desktop only the app's own windows can. Put sign-in
  in front, for example with Cloudflare Access.
- **Data** isn't copied between the two.

## How it works

```
manager or shell (Tauri) -- supervisor -- workerd, app 1 -- its native services
                                       '- workerd, app 2
```

- **One process per app.** Adding, restarting or crashing one leaves the others alone.
- **The supervisor** is the same program run a second time. If the window's process dies, its stdin
  closes and it stops everything, so nothing is left behind.
- **Data** is in `~/Library/Application Support/workerd-manager/apps/<id>` on a Mac and
  `~/.local/share/workerd-manager/apps/<id>` on Linux, unless the manager's settings name another folder. An app run on its own has its own folder there.
- **An app's port** only answers its own windows. Each launch has a new session that the windows
  carry in a cookie, and every app has its own cookie store.
- **An app inside the manager** is a webview of its own over the manager's page, not a frame in it.
  Tauri's commands are allowed for the manager's page by name, so an app can call none of them.

## Use it as a library

`crates/host` runs apps with no windows, and `crates/desktop` adds the windows. The manager and the
shell are both built on them.

```rust
workerd_host::init(); // first in main

let host = Host::new(Tools::beside_this_program(), &data, |event| println!("{event:?}"))?;
let id = host.start("examples/notes".as_ref())?;   // others keep running
let url = host.window_url(&id, "/")?;
host.stop(&id);
```

`workerd_desktop::Windows` shows a host's apps in windows. Give it a `Home` to show them inside a
window of yours, as `crates/manager` does.

## In this repo

| Folder | What it is |
| --- | --- |
| `crates/host` | The library: app.json, the workerd config, the supervisor, secrets |
| `crates/desktop` | App windows, on Tauri |
| `crates/shell` | Runs one app as a program of its own |
| `crates/manager` | The manager and its UI |
| `packages/sdk` | What workers import: the types of the windows and extensions bindings |
| `examples` | Notes, with a native vault in Rust, Chat, over WebSockets, and an extension of Chat |

```sh
npm test                 # the library, against real workerd processes
npm run test:ui          # the manager and the shell in real windows. Linux only, see test/ui.sh
npm run test:package     # a published app, away from this repo. Linux only
npm run test:cloudflare  # the Wrangler projects, under a dry run and `wrangler dev`
```

## Known limits

- workerd isn't a hardened sandbox, and neither is this. Run only apps you trust.
- workerd marks its on-disk storage as experimental, so its version is pinned in `package.json`.
- An extension and its app call each other with `fetch`. WebSockets and RPC don't cross between them.
- Anything that an extension's workers can reach themselves, such as the internet, is up to its own
  `app.json`. The manager shows it before installing.
- Several webviews in one window is a feature that Tauri still calls unstable, so its API may change.
- Changing a worker's code needs a restart of that app.
- Before macOS 14, the apps in one manager share their web storage.
- Windows, the operating system, isn't supported yet.
