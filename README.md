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
cell status                           # what runs, also with the window closed
cell stop                             # stops all of it. With --now it waits for nothing
cell install someone/app              # adds an app from a Git repository, and runs it
cell update                           # new versions of the apps that came from Git
cell restart notes                    # runs its new code, and that of its extensions
cell get notes                        # what an app needs here, such as its npm packages or a server
cell secret notes AUTHOR              # sets a password or key that an app asks for
cell connect github                   # links your account there, for the apps that you let use it
cell backup --to <folder>             # keeps copies of the apps' data there
```

You need Node 22+, Rust 1.92+ and, on a Mac, macOS 13.5+ with the Xcode command line tools.
On Linux you need [Tauri's packages](https://v2.tauri.app/start/prerequisites/#linux) and a running
keychain, such as GNOME Keyring. The first build takes a few minutes. Without `npm link`, use
`npm run manager` and `npm start examples/notes`.

It isn't on npm yet. Once it is, `npx @phantamorphism/cell .` runs a project with neither a
clone nor Rust. Until then, this builds it from GitHub, and needs what a clone needs:

```sh
npx github:phantamorphism/workerd-desktop .      # npm 12 also wants --allow-git=all, after npx
```

- **Apps go on when you close the window.** On a Mac, Cell then stays in the Dock: click it for the window, or
  Quit it to stop everything. Elsewhere, `cell` opens the window again and `cell stop` stops everything. With no
  app running, closing the window ends all of it.
- **There is one manager.** If it's open, the command gives it the app and ends. If not, the command
  opens it, and ends with it. Ending the command, with Ctrl-C for example, stops the apps too.
- **An app you open stays in the manager's list,** as if you had added it there.
- **A file** runs as an app with that one worker, and without bindings. Its `app.json` is made for it,
  in the `files` folder where Cell keeps its data. For bindings, write an `app.json` beside the
  file and open the folder.
- **Standalone data is separate.** An app has one set of data in the manager, and another by itself.

## Without a window

Cell's core runs the apps, and needs no screen and no webview. The window is one way to see it, and a browser
is another:

```sh
cell --headless                           # the manager for a browser, until Ctrl-C
cell start                                # the same in the background, until `cell stop`
cell examples/notes --standalone --headless   # one app by itself, with no manager and no background process
```

Each prints an address to open. On a machine without a screen, `--headless` goes without saying, and building
needs only Node, Rust and a C compiler.

- **Several side by side:** `--data <folder>` gives one its own apps, data and port, for example for each
  worktree. `--name` is what its page is called. `cell status --data <folder>` and `stop` find it again.
- **The address ends in a token.** Whoever has it can do all that you can in the manager: start programs, read
  and change files, and install apps from Git with your sign-in there. The browser keeps it and never sends it along to an app or another site. Nothing else
  opens the manager, and it listens on your own computer only, unless `--listen` says otherwise.
- **Each app has an address of its own,** such as `dev.example.chat.<name>.cell.localhost`, so an app's page can't
  reach the manager, or another app's cookies. Browsers take names under `localhost` for your own computer.
  Chrome, Edge and Firefox do; Safari does from macOS 26.
- **From another computer,** bring the port over with `ssh -L 4400:127.0.0.1:4400 <computer>` and open the same address.
- **In a browser there are no windows of the app's own.** `open()` in a windows binding answers `false`, as on
  Cloudflare. The windows in `app.json` show in the page, or in a tab.
- **Secrets** need a keychain. Where there is none, `CELL_SECRETS=file` keeps them in `secrets.json` in the data
  folder, which only your user can read. It can also name another file.

### In a container

```sh
docker build -t cell .                    # in a clone of this repo, or a worktree of it
docker run -d --name feature-a -p 127.0.0.1:4401:4401 -v ~/work/feature-a:/app cell /app --port 4401 --name feature-a
docker run -d --name feature-b -p 127.0.0.1:4402:4402 -v ~/work/feature-b:/app cell /app --port 4402 --name feature-b
docker exec feature-a cell status         # the address for a browser
```

Here two worktrees of one app run side by side, each with its own code and data. An app's data is in `/data`, and
goes with the container unless you give it a volume. Keep `127.0.0.1:` in `-p`, or others on your network can
knock too. Native services have to be built for Linux to run there.

## On the internet

An app can be reached from anywhere, for example by an agent in the cloud, through a tunnel of yours at Tailscale or
Cloudflare. Nothing is until you share it, and then it's that app alone. It has to be
[made for that](#what-an-app-can-do-about-it).

```sh
cell share artifacts              # prints its address, such as https://mac.tail1234.ts.net/
cell pass artifacts Claude        # makes a pass, good for 90 days, and shows it once
```

An app's own settings have the same under **Internet**. Give the agent the address and the pass, for example:

```sh
claude mcp add --transport http artifacts https://mac.tail1234.ts.net/mcp --header "Authorization: Bearer cell_..."
```

- **Every call needs a pass** for that app, in `Authorization: Bearer`, or in `cell-pass` when the app wants the first for
  itself. Ending a pass closes what it had open. Cell keeps only a hash of it, so a lost one can't be looked up.
- **In a browser** the door asks for the pass, or takes it from the link that Cell gives with a new one. It then stays in a
  cookie that no page can read. Apps shared through Tailscale have one name and differ by port, so they get each other's own
  cookies, as browsers have it. An app shouldn't keep a secret in one.
- **Only that app is there.** Each has a door of its own, on a port that only your computer can open. Cell's own page, its
  commands and your other apps aren't behind it, whatever a call says about where it goes or comes from.
- **It's there while Cell runs** and your computer is awake. Stopping Cell ends the tunnel, and starting it again brings
  it back. `cell unshare artifacts` ends it for good, and `cell status` says what's shared.
- **Who called** is in `outside.log` among the logs: whose pass, which path, and from where the tunnel says.

### With Tailscale

Install [Tailscale](https://tailscale.com) and sign in, and that's all. Cell runs `tailscale funnel` for as long as you share.
The first time, Tailscale asks you to allow Funnel and HTTPS, and Cell shows you where. It changes none of your own
settings there, and takes no port that you use. In a container, Tailscale has to run in there too.

- **Three apps at once,** on ports 443, 8443 and 10000. The first gets 443, the only one that a connector at claude.ai reaches.
- **Your computer's name gets known.** Its certificate is in a public list, so strangers will knock. They get a 401.

### With Cloudflare

It needs a domain there. Make a tunnel and a name for each app once, with
[cloudflared](https://developers.cloudflare.com/tunnel/):

```sh
cloudflared tunnel login
cloudflared tunnel create cell
cloudflared tunnel route dns cell notes.example.com
cell tunnel cloudflare cell
cell share notes notes.example.com
```

- **Any number of apps,** each with a name of its own.
- **Don't change the tunnel in Cloudflare's dashboard.** That would let your account there say what it leads to on your
  computer. Cell stops the tunnel when it sees that.
- **In a container,** give cloudflared the tunnel's file with `TUNNEL_CRED_FILE`, and use the tunnel's id for its name.

`CELL_TAILSCALE` and `CELL_CLOUDFLARED` name the programs, when they aren't where Cell looks.

### What an app can do about it

```json
"outside": ["/mcp", "/v1"]
```

- **`outside`** lists what's for others: paths, each with all that's below it, and `/` for everything. An app without it
  can't be shared.
- **`cell-caller`** is a header that says who calls: `{ "pass": "<id>", "name": "Claude", "in": "program" }`, or `"browser"`. A
  request without it is from the app's own window. Nobody else can set it.
- **Look first at what the app trusts.** One that lets in whoever reaches it, because only its own windows could, does that
  for everyone with a pass.

## The manager

- **Apps run inside it.** Pick one in the sidebar, and it has the rest of the window. The others go on as
  they were, with their pages and connections.
- **The sidebar folds** to a strip of app icons. Rest the mouse on one for its name. A green dot says
  that the app runs.
- **The plus** adds an app: from the marketplace, from a folder, from Git, or a new one. One from a folder first says what it can
  reach, and then starts. If it asks for secrets, it starts when you press **Start**.
- **Save an app's code** and it starts again with that, if it came from a folder. See [While you work on it](#while-you-work-on-it).
- **An app's own settings** are behind the sliders at the top right: its workers, windows, secrets,
  storage and logs, and Restart, Stop and Remove.
- **How an app shows in Cell** is under **Display** there: its name, its icon and a group in the sidebar. Cell keeps
  what you choose, over the `name` and `icon` in `app.json`, so a Git checkout stays clean. Empty a field to go back.
- **Open in new window** moves an app's window out of the manager without loading its page again. Closing that
  window, or **Bring back inside**, puts it back. The app runs either way.
- **Windows that a worker opens** get a window of their own.
- **Settings** at the foot of the sidebar are Cell's own: where apps open, where their data and logs go, and
  which workerd runs them. It can move the data to another folder: the apps stop for that, and start again.
- **Logs** are saved in one file for each app, in `~/Library/Logs/cell` on a Mac and
  `~/.local/share/cell/logs` on Linux.

Closing the manager leaves its apps running. When Cell itself stops, those that ran start again with it, unless
Settings says not to. **Stop everything** is in Settings too, and so is **Open in a browser**.

## The marketplace

**Marketplace** in the sidebar shows apps and extensions to install. Each one says what it adds and what
it can reach before it's in.

- **Sources** are where they come from. The first is `examples` in this repo. **Add source** takes any
  folder on your computer, and shows every app in it or in a folder right inside it.
  It also takes the address of a Git repository with a list of others, as
  [docs/git.md](docs/git.md#a-marketplace) describes, and each app in that is installed from its own repository.
- **An app from a folder runs from there,** so keep the folder. When you save a change there, the
  app starts again with it, so there is nothing to update.
- **An extension brings its app along** when that isn't installed yet and a source has it.
- **`description` and `icon`** in an `app.json` are what the marketplace shows, and the sidebar has the icon
  too. Without one, an app gets its first letter.

## Apps from Git

**Install from Git**, in the marketplace or as `cell install <address>`, gets an app from a repository that anyone can
name by its address. A private one works with the sign-in that Git on this computer has already, and Cell keeps none of it.
Where Git has none, [your account at GitHub](#your-accounts) does.

- **Nothing of it runs until you say so.** Cell shows first what the app can reach, which npm packages it gets and which
  commands get it ready. Those run as you, outside of the sandbox.
- **New versions** are looked for once a day, unless Settings says not to, and show as a button: in the marketplace and
  on top of the app. The new version is made ready while the old one runs. If it can reach more, that needs another yes.
- **If a new version doesn't start,** the old one comes back, with its data as it was.
- **Cell keeps the clone,** in `git` in its data folder, and deletes it with the app. The app's data stays.

For a repository to work this way it needs an `app.json`, a `build` in it if something has to run first, and a tag such as
`v1.2.0` for each version. [docs/git.md](docs/git.md) has all of it.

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

- **`workers`:** scripts in JavaScript or TypeScript, bundled with esbuild, so [npm packages](#npm-packages) and
  `import page from "./page.html"` work. Packages get Node's modules, as `events` or as `node:events`, with the flag
  `nodejs_compat` or a `compatibilityDate` from 2026-08-04 on. If another tool has made one file of it already, such as
  `wrangler deploy --dry-run --outdir dist`, `"bundled": true` runs that as it is. `objects` lists the Durable Object classes a worker exports, and [what became of others](#when-a-class-gets-another-name). They can have
  [containers](#containers), and `assets` a [folder of files](#a-folder-of-files) that it serves.
- **`bindings`:** what a worker finds in `env`. The kinds are `object`, `worker`, `service`, `key`, `job`, `bucket`, `folder`,
  `queue`, `topic`, `secret`, `connection`, `app`, `local`, `assets`, `busy`, `loader`, `windows`, `extensions`, `offered` and `value`, and extensions of Cell can add
  more. A worker can reach nothing it isn't bound to, apart from the public internet. `network` keeps it to a list of sites or
  turns that off. See [What an app may reach](#what-an-app-may-reach).
- **Secrets:** app.json holds their names. The values are in the system's keychain. Set them in the app's settings, or
  from a terminal: `cell secret <app> <name>` asks for the value without showing it, or reads it from another program,
  as in `cell secret notes KEY < key.txt`. The value is never part of the command, where the shell and other programs
  could see it. `<app>` can be a folder too, for an app that only runs by itself.
- **`services`:** programs that start with the app, such as a vault in Rust, or [containers](#a-container-beside-an-app). A program answers HTTP
  on a Unix socket: it prints `ready` once it listens, then reads one line from stdin, the only
  process id it should answer. See `examples/notes/vault`. It can also be
  [a server that wasn't written for Cell](#a-server-of-someone-elses).
- **`jobs`:** native programs that run once for each call, such as one that transcribes a recording. See
  [Jobs](#jobs).
- **`windows`:** what opens with the app, and where in the app each one starts.
- **`folders`:** folders of whoever uses the app, which they choose. See [A folder of someone's own](#a-folder-of-someones-own).
- **`access`:** by default only the app's own windows can call it. `"local"` lets in anything on this
  computer, and whoever `--listen` lets in. `port` fixes the port.
- **`public`:** folders, like `["/files/"]`, that answer without being asked by one of the app's windows. See
  [Pictures in a sandboxed frame](#pictures-in-a-sandboxed-frame).
- **`queues` and `topics`:** messages and events that are kept until they're dealt with. See
  [Queues and topics](#queues-and-topics).
- **`outside`:** what others can reach when you share the app. See [On the internet](#on-the-internet).
- **`schedules`:** when to call a worker's `scheduled()`. See [On a schedule](#on-a-schedule).

`app.schema.json` describes every field. Point `$schema` at it for completion in an editor.

## npm packages

List a package in a `package.json` beside `app.json`, as in any project, and import it:

```sh
npm install hono
```

```ts
import { Hono } from "hono";
```

There's no bundler to set up. `npm run cloudflare` puts the same packages in what goes to Cloudflare.

- **Whoever gets the app** needs no command. Cell sees which packages are listed, imported and not there, and its dialog
  shows them before it gets them. In a terminal that's `cell get <app>`.
- **npm gets them,** so Node has to be on the computer. With a `package-lock.json`, everyone has the same versions.
- **Install scripts don't run.** Some packages come with one, which could do anything that you can. The dialog names
  those packages and has a box to let theirs run too, and so does `cell get <app> --scripts`. Few that work in a worker need it.
- **With a `build` in `app.json`,** the app sees to its packages there, and Cell leaves that alone.
- **pnpm, Yarn, Bun and workspaces** work once you've run their own install. Cell doesn't run those, nor npm where the
  project's `.npmrc` could have it run another program. It says what to run instead.
- **WebAssembly** works as on Cloudflare: `import it from "some-package/it.wasm"` gives a `WebAssembly.Module`, also with
  `?module` behind it.
- **Not every package works.** One that needs a native program doesn't, and one made for Node may need the flag
  `nodejs_compat`.

## While you work on it

An app from a folder starts again by itself when you save its code, its `app.json` or its packages. Its data stays, and its
pages load again. Anything else in the folder doesn't count, such as logs, and neither does `npm ci` or a build that gives the same workers.

- **An update with Git is one save.** After a `git pull`, Cell waits for the rest of it: for `npm ci` if `package-lock.json`
  changed, and for a build if the workers have files in them that Git ignores. The app goes on meanwhile, and then starts
  again once. If the rest doesn't come, it starts again three minutes after the last change.
- **With a mistake in the code,** the app goes on as it was. Cell shows the mistake above it until the next save.
- **One that's [busy](#an-app-thats-in-the-middle-of-something)** gets to finish first, and so does a job.
- **An app that changes its own code,** with a program of its own or in a folder that it may write in, starts again for that
  three times at most. Then Cell says so and leaves those changes.
- **If the new code can reach or run more,** or wants other packages, it waits for your click.
- **To turn it off,** see **Start again when its code is saved** in the app's settings, under **Workers**.

This is for apps in the manager, also without a window. One that runs by itself, and one from Git, start again when you say so.

## When a class gets another name

What a Durable Object stores is filed under its worker and class. So a new version that renames, moves or drops a class says so
in `objects`, in the words that [Cloudflare has for it](https://developers.cloudflare.com/durable-objects/reference/durable-objects-migrations/),
and the same lines do it in both places:

```json
"objects": {
  "Space": {},
  "Room": { "state": "renamed", "renamedTo": "Space" },
  "Log": { "state": "transferred", "transferredTo": "api" },
  "Draft": { "state": "deleted" }
}
```

- **`renamed`:** `Space` has all that `Room` stored, and the objects' ids stay as they were. Name the class that has it today: after
  another rename to `Hall`, both `Room` and `Space` are renamed to that.
- **`transferred`:** the class is in the worker `api` now, by the same name.
- **`deleted`:** nobody needs what it stored. **Cell doesn't delete that by itself.** An update from Git shows how much it is and asks.
  For an app from a folder, and a published one, it stays until someone deletes it under **Storage**, or with
  `cell data <app> <class> --delete`.
- **Keep these lines** for as long as someone may have a version from before. Where the app has run with them once, it goes on
  without them too.
- **Going back to an older version** finds the data under the old name again. With [backups](#backups) on, Cell makes one before
  such a change, and a backup from before it fits the new version.
- **Without such a line** a class with a new name starts empty. What the old one stored stays, the app's log says so, and the
  line can still be added. If both have stored something by then, the app doesn't start until someone deletes what one of them has.
- **What's in an object** is the app's own to change, when it starts or first reads something old. An update from Git that fails
  there brings back the old version with its data: see [docs/git.md](docs/git.md#what-an-update-does).
- **A worker with another name** can't say any of this, since it's another Worker on Cloudflare. Set `storageKey` of each of its classes to
  the old `<worker>.<Class>`.

## What an app may reach

An app's settings show all of this under **Reach**, and the dialog that adds an app shows it first. An update from Git that
widens any of it asks again.

### Only some sites

`network` is `"public"` when it's left out: any site on the internet, and nothing in the house. `"all"` adds this computer and
its network, and `"none"` is nothing. Or it's a list:

```json
"fetcher": { "main": "src/fetcher.ts", "network": ["api.example.com", "*.example.org"] }
```

- **A name is that site alone,** and one with a star everything below it. Each means https on its usual port, unless it starts
  with `http://` or ends with a port.
- **Each step of a redirect is looked up,** so a site in the list can't send the worker on to another.
- **What isn't in it** gets a 403 with the header `cell-refused`, and a line in the app's log.
- **`connect()` is refused,** because it names no site. WebSockets work.
- **Names in the list that lead into the house** go nowhere, as with `public`.
- **No other name is looked up,** since that alone could carry something out. With `"none"` none is. A star lets the worker make up
  names below that site, and whoever has the site sees them.

It holds for workers, and not for the app's pages: those load from any site, as in a browser. And it holds for one worker, while
workers can hand things to each other. So **Reach** shows the widest of them first. Native
programs, in `services` and `jobs`, can do what you can, list or not. A list doesn't hold for a
[container](#containers), so a worker that has one can't have a list. One [beside the app](#a-container-beside-an-app) can't
have one either. Give it `"none"` and let a worker fetch for it, or **Reach** counts all that it reaches.

### A secret for one site

```json
"API_KEY": { "secret": { "name": "API_KEY", "for": ["api.example.com"] } }
```

`env.API_KEY` is then only something that stands in for the secret, and another one at each start. The worker puts it in a header, a
name and password (`Basic`) or the address as usual, and Cell puts the secret in its place on the way to that site. Anywhere
else the stand-in goes out as it is. So no package in the app can read the secret, log it or send it away, whatever the worker
may reach. A body goes out as it is, and so does what `connect()` sends.

Some services want each request signed with the key, and then the worker has to have it. `"seen": true` beside `for` gives it
that, and then the worker's `network` can list nothing but those sites. If the app has pages, another worker of it reaches more, or it runs
native programs or a container that reaches the internet, **Reach** says that the key could be handed on. A secret that is for
some sites can't go to a container.

### Your accounts

**Settings** has **Connections**, where you link your account at GitHub and at Cloudflare once, for every app that you let use it.
An app asks with a binding:

```json
"GITHUB": { "connection": "github" }
```

```ts
await fetch("https://api.github.com/user/repos", { headers: { authorization: `Bearer ${env.GITHUB}` } });
```

- **Nothing gets it until you say so.** The app starts without, and a line over it has **Allow** and **Don't allow**. You can
  change that at any time under **Reach** in its settings, or beside the account in Cell's own, and it counts at once.
- **`env.GITHUB` only stands in for the key,** as with a secret for one site. Cell puts the key in a header or the address on the
  way to that service, and nowhere else. That's `api.github.com`, `uploads.github.com`, `github.com` and
  `raw.githubusercontent.com` for `github`, and `api.cloudflare.com` for `cloudflare`.
- **Without an account or a yes** such a call gets a 401 with the header `cell-refused`, and the app's log says why. A call that
  doesn't use `env.GITHUB` goes out as from anyone.
- **The app can do all that the key may do.** So choose that where you make the key. An app that should have less gets a token of
  its own, as [a secret](#a-secret-for-one-site).
- **With a token:** Cell opens the page where you make one, with a name and what it may do filled in for you to change. Cell asks
  the service whose it is before it keeps it. In a terminal it's `cell connect github`, or `cell connect github < token.txt`.
- **On GitHub's own page:** Cell can also give you a code to type there. That needs an OAuth app of Cell's at GitHub, which it
  doesn't have yet. With one of your own that has the device flow on, `CELL_GITHUB_APP` is its client ID.
- **Cell uses it too,** to get apps [from Git](#apps-from-git) that Git on this computer isn't signed in to see. Git's own
  sign-in goes first, and a box beside the account switches this off.
- **Unlink** takes it from every app and deletes the key here. The key itself goes on at the service until you end it there.
  Linking another account asks for each app again, and a new key for the same one doesn't.
- **The keys are kept with the secrets,** and aren't in backups. Another Cell with data of its own has its own.
- **Sharing such an app on the internet** lets whoever has a pass have it use your account. Cell says so first.

An app that runs by itself has no Cell to ask, so it gets a 401. It can't be published with such a binding.

### Another app

An app offers something to every other app with `shared`:

```json
"offers": { "content": { "worker": "api", "shared": true } }
```

Another one binds to it by that app's id, and `env.NEWS.fetch("http://news/items?q=cell")` gets there:

```json
"NEWS": { "app": "dev.example.news/content" }
```

- **`x-called-by`** says which app asks. Cell sets it, so nobody can claim another's id.
- **Under Reach,** both apps show it with a switch. Switched off, it stops at once.
- **When the other app isn't running,** the answer is a 503 that says so. While it starts, the call waits.
- **Make two offers** of reading and changing, so that it shows which one an app has.

To hear of something when it happens, follow a [topic](#queues-and-topics) instead.

### One address in the house

```json
"SEARCH": { "local": "http://localhost:8080" }
```

`env.SEARCH.fetch()` goes to that program and nowhere else, whatever host is in the request, also with `"network": "none"`.
It can be on this computer or be one device on its network, such as `http://192.168.1.20:8123` or `http://nas.local`. The
program sees its own address as the host, since many answer to nothing else. Someone whose program is at another port can change
the address under **Reach**, and an update leaves that alone. In a container, `localhost` is the container. Cell's own page is
refused.

### The microphone

A page asks for it as in any browser, with `navigator.mediaDevices.getUserMedia({ audio: true })` or speech recognition, and
`app.json` says nothing about it. The first time, Cell asks by the app's name, and the page hears back once someone has answered.

- **The answer is for that app alone,** and it's kept. An extension is an app of its own, so it asks for itself. Under **Reach** it can
  be changed: to ask again, to allow or not. The app's pages then load again, which ends what was listening.
- **Only the app's own pages get it.** A page of another site in a frame doesn't, whatever the app says in `allow`. On Linux nobody can
  tell which of them asks, so an app with [`frames`](#links-and-frames-of-other-sites) gets none there.
- **An app that's out of sight waits** with its question until someone goes to it. In a window of its own, it's asked there.
- **The camera is refused,** and nobody is asked.
- **macOS asks too,** once for all of Cell and once more for speech recognition. System Settings, under Privacy & Security, has those
  answers. Speech recognition is Safari's own, so there is none on Linux.
- **An app that runs by itself** asks each time it runs. One that's [published](#publish-one-app) for a Mac leaves it to macOS, which knows
  it by its name and keeps the answer.
- **In a browser** Cell can't tell that an app wants to listen, so there the microphone is off until someone allows it under **Reach**.
  The browser then asks as well, once for all apps that show in Cell's page. The same goes for an app that's
  [on the internet](#on-the-internet), where it's the microphone of whoever opens it. In a tab, Safari and Firefox go by their own
  question alone.

## A folder of files

A page with scripts, styles, pictures and fonts of its own goes in a folder, as with
[static assets](https://developers.cloudflare.com/workers/static-assets/) on Cloudflare:

```json
"web": { "main": "src/web.ts", "assets": { "directory": "public" }, "bindings": { "FILES": { "assets": true } } }
```

`public/app.js` is then at `/app.js`, and `public/fonts/own.woff2` at `/fonts/own.woff2`. Nothing has to be listed or
imported. A page refers to them as on any site: `<script type="module" src="/app.js"></script>`.

- **What isn't a file** goes to the worker. Without `main` there's no worker, only the files. `"notFoundHandling"` can be
  `"single-page-application"`, so that a page opened at any address gets `index.html`, or `"404-page"` for `404.html`.
- **`"runWorkerFirst": ["/api/*"]`** has the worker answer there even if there is such a file, and `true` everywhere.
  `env.FILES.fetch(req)` gets a file from inside the worker.
- **Pages** are at `/` for `index.html` and at `/about` for `about.html`, unless `htmlHandling` says otherwise.
  `_headers`, `_redirects` and `.assetsignore` in the folder work as they do there, and are read when the app starts.
- **A change to a file** is there the next time a page loads, with no restart.
- **Built by another tool?** Point `directory` at what it makes, such as `dist`. It has to be in the app's folder, and
  links in it may not lead out of it.

## On a schedule

A worker with `schedules` has its `scheduled()` called at those times, as with Cron Triggers on Cloudflare:

```json
"web": { "main": "src/web.ts", "schedules": [{ "cron": "0 * * * *" }, { "cron": "0 3 * * *", "missed": "skip" }] }
```

- **`cron`** is minute, hour, day of the month, month and weekday, in UTC and as Cloudflare reads them: weekdays
  are 1 to 7 from Sunday, or `mon`.
- **Missed runs:** when the app was off or the computer slept, it runs once as soon as it's back, for the last of
  the times that it missed. `"missed": "skip"` waits for the next one.
- **A run that fails** is tried again after 2 seconds, then 4, and so on, six times at most and never past the next
  one. `controller.noRetry()` stops that. Runs of one schedule never overlap, and each has 15 minutes.
- **The app's settings** show under **Workers** when each one runs next, when it last did and whether that failed,
  with a button to run it now.

For one thing at one time, an object's [alarm](https://developers.cloudflare.com/durable-objects/api/alarms/) works
here too, also when its time came while the app was off. After a computer slept, an alarm can be late by as long as
it slept. A schedule isn't.

## Queues and topics

A queue takes messages from one worker and hands them to another, with the calls and the `queue()` handler of
[Cloudflare Queues](https://developers.cloudflare.com/queues/):

```json
"workers": {
  "web": { "main": "src/web.ts", "bindings": { "DUE": { "queue": "due" } } },
  "fetcher": { "main": "src/fetcher.ts" }
},
"queues": {
  "due": { "consumer": "fetcher", "maxConcurrency": 4, "maxRetries": 5, "retryDelay": 60, "deadLetterQueue": "given-up" },
  "given-up": {}
}
```

```ts
await env.DUE.send({ url }, { delaySeconds: 30 });                 // in web
async queue(batch, env) { for (const m of batch.messages) ... }    // in fetcher: m.ack(), m.retry(), batch.retryAll()
```

- **Messages are on disk** from when `send()` answers until the worker is done with them. After a crash, those that
  were out come again, and that counts as a try.
- **The settings** are Cloudflare's, and so is what they are when left out: batches of up to 10 that wait 5 seconds to
  fill, and 3 more tries. Up to 10 batches are out at once. A call has 15 minutes.
- **A queue without a consumer** keeps what it gets, such as the messages that another one gave up on. The app's
  settings show under **Queues** what each one holds, with buttons to send those back or to delete them.
- **Nothing expires here.** On Cloudflare a message is gone after four days.

A topic is a list of events, and any number of queues can follow it:

```json
"topics": { "found": { "keepDays": 30, "shared": true } },
"queues": { "index": { "topic": "found", "consumer": "indexer" } }
```

A binding `{ "topic": "found" }` has the same calls as one to a queue. Each queue that follows gets every event, and has
its own place, so it catches up after it was off.

- **Events have numbers,** one after the other. `message.id` is that number.
- **They are kept for 7 days,** or as long as `keepDays` says. A new queue starts with what comes next, or with
  `"start": "earliest"` at the oldest one that's still there.
- **Another app can follow a topic** that's `shared`, by the app's id: `"topic": "dev.example.news/found"`. The
  marketplace shows that before you install it. What's sent while either app is off comes later.

## Jobs

A job is a native program that runs once for each call, for work that's too long or too heavy for a worker. It gets a
folder of its own, and the worker gets what it leaves there:

```json
"bindings": { "TRANSCRIBE": { "job": "transcribe" } },
"jobs": { "transcribe": { "command": ["python3", "{app}/transcribe.py"], "timeout": 7200, "memory": 4096, "done": "transcribed" } },
"queues": { "transcribed": { "consumer": "web" } }
```

```ts
const run = await env.TRANSCRIBE.create({ id: video, params: { language: "en" }, files: { "in.mp3": audio.body } });
// later, in queue(): each message is { job, id, status }
const run = await env.TRANSCRIBE.get(message.body.id);
const { status, output, error } = await run.status();   // "complete", "errored" or "terminated"
const text = await (await run.file("text.json")).text();
```

- **The program** starts in the run's folder, with `files` in it. If one of those breaks off on its way in,
  `create` throws and nothing starts. `{app}` in its command is the app's folder. `params`
  come as JSON on stdin and `args` after the command. What it prints is `output`, what it prints on stderr goes to
  the app's log, and a line there that starts with `progress: ` is what `status()` says meanwhile.
- **Limits:** a run ends after an hour, or after `timeout` seconds, and when it uses more than `memory` megabytes.
  One runs at a time, or as many as `maxConcurrency` says, and the others wait their turn.
- **It ends with the app,** and everything that it started ends with it. A run that was cut off says so and isn't
  started again by itself. `restart()` does that, in the folder as it was left.
- **Waiting for it:** `done` names a queue that hears of each run that's over, also after the app was off. For a short one
  there's `await run.wait()`.
- **Kept for 7 days,** or `keepDays`, with its files. The app's settings show the last runs under **Programs**, with a
  button to stop one.

A `service` runs as long as the app and answers many calls. A job starts for one. The program isn't held back from
anything that you can reach yourself, just like a service, so the marketplace shows its command before you install it.

## Containers

A Durable Object can have a Linux container of its own, for what a worker can't run: a compiler, a browser, an agent
with a shell. The code is [Cloudflare's own API](https://developers.cloudflare.com/containers/), also through their library
`@cloudflare/containers`, so the same app runs there. Here it needs OrbStack, Docker Desktop, Colima or Docker to be
running.

```json
"objects": { "Box": { "container": { "image": { "dockerfile": "box/Dockerfile" }, "memory": 1024, "grace": 60 } } }
```

```ts
this.ctx.container.start({ enableInternet: false });
const answer = await this.ctx.container.getTcpPort(8080).fetch("http://box/");
```

- **`image`** is what it starts. A class with several has `images`, each with a name, and starts `ctx.container.images.<name>`.
  Each is a Dockerfile, and `context` is the folder that it copies from, if that isn't its own. Cell builds them for this
  computer's own processor when the app starts, and again when they change.
- **If Docker isn't running,** the app starts all the same and says so, in its window, its settings and `cell status`. It
  goes on by itself once Docker is there.
- **What a container can reach:** never this computer, what runs on it, its network, or another container. With
  `enableInternet: false` that's everything there is, and otherwise the internet, over TCP. Only a worker with
  `"network": "all"` has containers that reach your own network. Nobody else can call one, and only its object can.
- **What it sends over the web can go through the worker,** HTTPS too, which lets the worker answer, change or refuse it:
  `interceptOutboundHttp()`, `interceptOutboundHttps()`, or `outbound` in the library. That also works for names that
  don't exist anywhere.
- **`memory`** in megabytes and **`cpus`** are limits for each container. Without them it can use all there is.
- **`grace`** is how many seconds containers get to finish when the app stops or gets an update. They hear `SIGTERM` right
  away, and are ended after that time, or when you press **Stop now**. Quit and `cell stop` give them the same time
  and say so, and a shutdown waits for 10 seconds at most. Without it they end at once.
- **`fuse`** lets a container mount file systems of its own. A program that wants to can get out of its container with
  that, to all that Docker can reach here, your files too. So it's off unless `app.json` says so, and shown before an app
  is installed. No other privilege can be asked for, and no folder of this computer can be mounted.
- **Files in a container go when it stops,** as on Cloudflare. `snapshotContainer()` and `snapshotDirectory()` keep them,
  as images in Docker, until you delete them in the app's settings. Keep what matters in the object's storage: that is
  in [backups](#backups), and containers and what they saved aren't.
- **For one piece of work,** start a container with an `entrypoint` and wait for `monitor()`. It gets files and gives them
  back over a port or `exec()`.
- **Nothing is left behind:** an app's containers stop with it, also after a crash, and its images go when it's removed.
  If only its workerd process falls over, they go on and the app finds them again.

The app's settings show all of it under **Containers**. `examples/containers` is an app to try it with.

### A container beside an app

An app or an extension can also run a container that isn't a Durable Object's, such as a database or a storage server. It's
one of its `services`, with a `container` in place of a `command`:

```json
"services": {
  "db": {
    "container": {
      "image": "postgres:17-alpine",
      "port": 5432, "protocol": "tcp",
      "volumes": { "data": "/var/lib/postgresql/data" },
      "env": { "POSTGRES_DB": "notes", "POSTGRES_PASSWORD": { "secret": "DB_PASSWORD" } },
      "network": "none"
    }
  }
},
"workers": { "web": { "main": "web.js", "bindings": { "DB": { "service": "db" } } } }
```

- **`image`** needs its tag or its digest. Cell fetches it once and then keeps to it, and the settings show its digest. It can
  also be `{ "dockerfile": "db/Dockerfile" }`. `command` takes the place of the image's own arguments.
- **A worker calls it** through the binding: `env.DB.fetch()`, or with `"protocol": "tcp"` `env.DB.connect("db:5432")`. A call waits
  while the container starts, up to a minute.
- **`volumes`** are folders that stay when the container goes. Cell keeps them in the app's own data, in `services/<service>`, so
  they're in [backups](#backups), and the container is held still while one is made. No other folder can be mounted. On Linux
  some images keep files for another user. A backup names those, since it can't read them.
- **`env`** is text, or one of the app's secrets. A secret isn't in `app.json` or on a command line. Whoever can use Docker on
  this computer can see it, though.
- **`network`** is what it reaches: the internet, or with `"none"` nothing, not even a name server, and only with `"all"` this computer and your own
  network. The app's containers always reach each other, by the names of their services.
- **`ports`** lets other programs on this computer in, such as `{ "15432": 5432 }`: the port here, and the one in the container.
  Nobody on your network gets in.
- **`keep`** decides what happens when the app stops. Without it the container gets `grace` seconds to finish, 10 if left out,
  and goes, also when Cell quits or crashes. With `"keep": true` it stays up, and the app finds it again at its next start. Cell shows
  each one that stays up, beside the app, in its own settings and in `cell status`, with a button to stop it. Docker doesn't
  start one again by itself after a restart of the computer.
- **If it ends by itself,** its last lines are in the app's log, and it starts again after a pause that grows.
- **`memory`** and **`cpus`** are limits, as above. It gets no privileges, and never Docker itself.
- **Before the app is added,** Cell shows what each container gets, and an update that asks for more needs another yes. Removing
  the app stops them all, and asks whether to delete what they keep. An image that was fetched stays in Docker.

## Code that comes while it runs

A binding `{ "loader": true }` lets a worker run code that isn't in the app, such as a plugin that someone adds or a tool
that a model wrote. It's Cloudflare's [Worker Loader](https://developers.cloudflare.com/dynamic-workers/), with the same calls:

```json
"web": { "main": "src/web.ts", "bindings": { "LOADER": { "loader": true } } }
```

```ts
const tool = env.LOADER.get(hash, () => ({          // a WorkerLoader. load() takes the same, and keeps nothing for next time
  compatibilityDate: "2026-12-01",
  mainModule: "tool.js",
  modules: { "tool.js": source },
  globalOutbound: null,                             // it reaches nothing
}));
const answer = await tool.getEntrypoint().fetch(req);
```

- **It starts with nothing.** It finds in its `env` what you give it there, and none of the app's bindings or secrets.
- **What it can reach is yours to say.** With `globalOutbound: null` that's nothing, also not this computer. With an
  entrypoint of your own, such as `ctx.exports.Out()`, every request goes through that. **Left out, it reaches what the worker
  that loads it does,** and never more. A list of sites holds for it too, and with `"network": "all"` in `app.json` it has
  your whole network.
- **There's no limit on its time here.** `limits.cpuMs` counts on Cloudflare, but workerd on a computer doesn't keep it. Code
  that loops for ever holds up its whole app until you stop that.
- **It can have an object of its own,** with `getDurableObjectClass()` and `ctx.facets`. What that saves is in the app's data.
- **Whoever installs the app is told once,** before it's added or when an update brings this, that it can run code that
  isn't in its repository. Cell doesn't ask about each thing that it loads.

## An app that's in the middle of something

Stopping an app can cut off what it's doing, such as an agent that's halfway through its work. An app that says what
that is gets to finish first. It has a binding for it:

```json
"web": { "main": "src/web.ts", "bindings": { "BUSY": { "busy": true } } }
```

```ts
using work = await env.BUSY.start("Writing the report");
if (!work) return later();      // Cell is about to stop the app, so begin nothing now
await work.say("Checking the report");
```

- **Before a stop,** Cell asks the app and waits until nothing is left: also before a restart, an update of the app or of Cell
  itself, putting back a backup, moving the data, removing the app, and Quit. Cell's window and the terminal say what it waits
  for and until when, and whoever is there can have it stop now, or go on after all. An app that says nothing stops as fast
  as it always did.
- **Work is over** when it's disposed of, which `using` does, after `work.end()`, or by itself once the request or the object that
  began it is gone. A Durable Object keeps it in a field for work that no request waits for.
- **While Cell waits,** `start()` gives `null` and `env.BUSY.stopping()` is true, so that an app can leave the rest for its next
  start. If someone has it go on, it can begin again.
- **It can't hold Cell up for good.** Cell waits for an hour at most. An app that doesn't answer within 3 seconds isn't
  waited for, or within 30 seconds if it was busy just before.
- **Not everything waits.** When the computer shuts down, you log out, or something ends Cell with a signal, apps stop at once, as
  after a crash. So write things down on the way: this saves work, and doesn't keep data whole.
- **In a terminal,** `cell stop --now` doesn't wait, nor do `restart`, `update` and `restore` with `--now`. Where Cell or an app
  runs in the terminal itself, Ctrl-C waits, and a second one ends it. The window of an app by itself asks when it closes.
  Ending that with Ctrl-C waits for nothing.

On Cloudflare nobody asks, and `start()` gives work that nothing waits for.

## From when you log in

**Start when I log in**, in Cell's settings under **In the background**, is off until you turn it on. Cell then
starts with no window and no port for a browser, and the apps that ran last start with it. `cell` opens the window
on it, and Quit or `cell stop` ends it until the next time. On a Mac that's a launch agent, which also shows under
Login Items in System Settings, and on Linux a systemd unit of your user's. It starts what you have now, so keep
the clone, or install Cell from npm for good and not with `npx`.

## When there's a newer Cell

Where Cell runs from a clone of this repo, it looks once a day for a newer [version](#release): the highest version tag
at the clone's `origin`. The sidebar then says so, and **Settings** has **Update**. Nothing happens until you press it. You
get what the tag has, and what was merged since waits for the next one. If more than the last number went up, Settings
says that your apps may need a change.

- **Your clone decides.** With changed files, commits of your own or another branch, Settings says what's in the way, and
  there's no button. Files that git doesn't know stay where they are.
- **The new version is built first,** in the `versions` folder where Cell keeps its data, while your apps go on. It shares
  the clone's `target` folder. Then Cell checks that it can start.
- **Then every app stops for a moment,** once it's done with what it's [in the middle of](#an-app-thats-in-the-middle-of-something). The new version starts with the apps that ran, and with the window if it was open.
  Your clone goes forward last, and `cell` there starts that same version for as long as you change nothing.
- **If Cell or all of the apps don't start with it,** the version before comes back. If workerd changed, the apps' data does
  too, as it was. One app that doesn't start is no reason to go back: it may have a fault of its own.
- **Go back** in Settings takes the version before once more. It leaves your clone and your data as they are. An older
  workerd can't always read what a newer one stored, and if no app starts with it, the newer version comes back.
- **Each app gets a [backup](#backups) first,** if you keep them. An update goes on without one that fails, and `update.log` says so.
- **A job that's running ends,** and so do [containers](#containers). The question before the update says how many jobs there are.
- **`update.log`,** next to `versions`, has what the build said.

A Cell with data of its own (`--data`), in a container or from npm doesn't look.

## Backups

Cell can keep copies of every app's data in another folder, such as one on an external disk or a server, or in a bucket
on S3 or R2. Apps need to do nothing for it. It's off until you say where, in **Settings**. Each app has a
**Backups** tab with the ones there are, and there you put one back. Or in a terminal:

```sh
cell backup --to /Volumes/Disk/cell    # from now on, and once right away. `--to off` ends it
cell backup --to r2://<account id>/my-backups          # or a bucket, and if you like a folder in it
cell backup --to s3://my-backups/cell --region eu-west-1
cell backup notes                      # one app, now
cell copies notes                      # its backups, each with a short name
cell restore notes 5efe7e8b            # puts its data back to how it was then
cell data notes                        # what the app stores now
```

- **Every hour,** if something changed. `--every 6` makes that six hours, and a place that can't be reached is tried
  again sooner. All of the last day's stay, then the last of each day for 30 days that have one, or as many as `--days`
  says. The last good one stays in any case.
- **The app goes on meanwhile.** It's held still for a moment, usually some milliseconds, and its requests wait for that
  long. So a copy is what the disk had at one moment: all that the app had saved by then, and nothing half written. Each
  database in it is checked. Programs of [jobs](#jobs) aren't held, so what one is just making is in there as far as it was.
- **It needs room on the disk** for a moment, as much as what changed. On a Mac's own disks, and on btrfs or XFS, that's next
  to nothing. Elsewhere a database of some gigabytes that is written to all the time holds its app up for a second or more.
- **Only what changed is sent,** in pieces of 1 MB at most, and packed.
- **To restore,** Cell first gets the whole copy and checks every piece of it. Until then nothing happens to the app. Then
  it stops, gets the other data and starts again. What it had until now becomes a backup too, so you can go back again.
  If Cell or the computer stops in the middle, the app has the one or the other.
- **One app at a time.** Data that it shares through another app, such as Shared bucket or VersityGW, goes with that
  other app.
- **On another computer,** add the app to Cell there, name the same place, and `cell copies` shows the backups of both.
  Each Cell only takes away its own.

For a bucket, `cell backup --to` asks for its access key, or takes it from `AWS_ACCESS_KEY_ID` and
`AWS_SECRET_ACCESS_KEY`. Cell keeps it in the keychain, with the apps' secrets. The key has to be allowed to read, write, list
and delete objects in that bucket, and nothing else. The bucket has to be there already and shouldn't be public. For
another server that speaks S3, add `--endpoint https://...`.

In a container, run these with `docker exec`, and the key with `-e`. A folder has to be a volume of its own, since what
isn't on one goes with the container.

What's in a backup is everything that the app keeps with Cell: its Durable Objects, buckets, queues, topics, jobs, what
its servers keep in `{data}`, what its containers keep in `volumes`, and when its schedules ran. What isn't:

- **Secrets.** A backup has only their names, and `restore` says which ones you have to set. What an app saves itself
  is in it, also if that's a token.
- **The app.** Its code and its `app.json` are in your own folder.
- **Folders that you chose for it.** They're yours, and stay as they are when its data is put back. So does the choice.
- **What a page keeps in the browser,** such as `localStorage`, and what a native program keeps somewhere else.
- **Apps that run with `--standalone`,** and published ones.

Backups aren't encrypted, so whoever can read the folder or the bucket can read the data. A queue that's put back hands out its messages
again, also those that were dealt with since. And a backup can't be put back with an older workerd than the one that
wrote it.

## When an app falls over

It starts again by itself after a second. If that keeps happening, each pause is twice the one before, up to five
minutes, until it has stayed up for that long. Its log has the reason. **Stop** ends it, and **Start now** needs no
wait.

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
  apps share, install the extension Shared bucket or VersityGW and choose its kind. See
  [Extensions of Cell](#extensions-of-cell).
- **A new bucket** needs only its name in `app.json`: it's made, empty, when the app starts.

To see it, install Files from the marketplace, or run `examples/files`.

## A folder of someone's own

An app can ask for a folder of files, such as one with notes or pictures. It says what for, and never where:

```json
"bindings": { "TEXTS": { "folder": "texts" } }
```
```json
"folders": { "texts": { "about": "The text files to open and change", "write": true } }
```

Whoever uses the app chooses the folder, under **Choose folder** in the app's bar or in its settings under **Folders**,
where they can also change it or take it away. All of that counts at once, with no restart. It can be on this computer or on
[another one](#a-folder-on-another-computer), and the app's code is the same for both.

```ts
const folder = await env.TEXTS.info();                   // { name, write, available }, or null if none is chosen
const { entries, cursor } = await env.TEXTS.list("2026"); // [{ name, kind, size, modified, etag }], 1000 at a time
const text = await (await env.TEXTS.read("2026/may.md"))?.text();          // a Response, or null
const part = await env.TEXTS.read("talk.mp4", { range: req.headers });     // for a player that asks for parts
await env.TEXTS.write("2026/june.md", "...");            // whole or not at all, with the folders on the way
await env.TEXTS.delete("2026/june.md");                  // for good, or a folder with nothing in it
```

- **Without a folder** the app runs all the same. `info()` is `null` and the other calls throw, so a page can say what's missing.
- **What an app asks for shows before it's in,** from the marketplace, a folder or Git, and when a new version asks for more.
  Adding an app gives it no folder, also with `cell <folder>`, which adds it without asking.
- **It reads, and writes only if both say so:** `"write": true` in `app.json`, and whoever chose the folder. An app that starts to
  ask for it later still only reads, until someone allows it in its settings.
- **Nothing outside of it is in reach.** A path with `..` is refused, and one that's encoded is only an odd name. Links in the folder
  aren't followed, wherever they lead. The app learns the folder's own name, and not where it is. Native programs of an
  app aren't held to any of this: they can do all that you can.
- **Some can't be chosen:** your home folder and what it's in, the system's own, and any folder that has Cell's data, its logs or its backups
  in it or is in there, where they are now. Where other apps of Cell run from, an app that may write could change them, so Cell asks once more.
- **A file's type isn't told.** `read()` always says `application/octet-stream`. Someone else may have made what's in
  there, so think before you show it as a page.
- **This computer is the one that Cell runs on,** also when you use Cell from a browser somewhere else. In a container, only what's in
  there or in a volume can be chosen.
- **Backups leave it out,** since it isn't the app's. Removing the app leaves it as it is, and forgets the choice.
- **On Cloudflare** there are no such folders, so the same app gets what it gets here without one. Use a bucket for files there.
  An app that runs with `--standalone`, or that you publish, can't ask for its folders yet either.

To see it, install Plain text from the marketplace, or run `cell examples/plain-text`.

### A folder on another computer

Under **Choose folder**, someone can also name another computer and a folder there. Cell reaches it over SSH:

- **With your own `ssh`.** It uses the keys, the settings and the known computers that `ssh` has, so names from `~/.ssh/config`
  work. Cell asks for no password and keeps no key. `ssh me@studio.local` has to work in a terminal without asking for
  anything, and the first time you say there yourself that it's the right computer. One whose key has changed is refused.
- **Files only.** The other computer needs SFTP, which comes with SSH nearly everywhere. Nothing is installed or run there.
- **When it can't be reached,** `available` in `info()` is false and the other calls throw. Once it's back they work again. A
  call waits for up to 30 seconds. The app isn't told which computer it is.
- **Less tight than here.** Paths can't leave the folder and links aren't followed, as on this computer. But SFTP has no way
  to hold on to a folder while it looks, so someone who can swap files for links there, at the right moment, could get an
  app to read or write next to it. Where that matters, use an account there that reaches only that folder.
- **An `etag` goes by size and time,** and times there are in seconds. Two changes of the same length in one second look the same.
- **One line for each computer,** for all apps. It ends after five minutes without use, when no app has a folder there any
  more, and with Cell.

## Pictures in a sandboxed frame

An app that shows a page it doesn't trust puts it in a frame with `sandbox`. To a browser that frame is another
site, so what it asks for comes without the app's session, and Cell refuses it. Name the folder in `app.json`:

```json
"public": ["/files/"]
```

**Anyone who reaches the app's address can then ask for what's in it:** other programs on your computer, other apps
and websites in your browser, and your network if `--listen` opens Cell to it. So the app has to check who may,
as it does on Cloudflare, for example with a key in each picture's address that is hard to guess and runs out. Cell's
part is this:

- It only lets them read: `GET` and `HEAD`, and no WebSocket.
- It refuses an address with `//`, or with an encoded slash, backslash or percent sign in its path.
- It answers them with `Content-Security-Policy: sandbox`, so a page from there that's opened by itself runs nothing.
- The app's settings and the marketplace show the folders.

## Links and frames of other sites

In a window, a link to another site opens in your own browser, and so does `window.open()`. That takes a click, and one
click opens one page. A page can't open Cell's own addresses, those that end in `cell.localhost`.

In Cell in a browser, such a link opens a tab if it has `target="_blank"`. Without that it leads the app's frame away,
which the browser refuses.

Some sites have a page that's made to be shown in others, such as a video or a post with its pictures. A window of an
app shows them in a frame if its `app.json` names the site:

```json
"frames": ["www.youtube.com", "*.example.com"]
```

- **Each is a site's name** and nothing after it, or `*.` in front for all below it. It counts for `https` on the usual
  port, unless it starts with `http://` or ends with a port.
- **Whoever adds the app sees the list** first, and again when an update has another site in it. It's also at **Windows**
  in the app's settings.
- **A frame that stays empty** is of a site that isn't named, or leads to one that isn't. Cell says which one where it
  logs, as in the terminal that it was started from. Some sites refuse to be in any frame, here as in a browser.
- **It's for showing, and nothing else.** A frame can't see the app's page, and the list doesn't let a worker reach the
  site. The window itself stays at the app.

In a browser, and so on Cloudflare, every site's frame shows, as on any page.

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

## Notifications, file dialogs, menus and the tray

An app can use these parts of the desktop. To hear what someone presses there, the worker that answers its windows has
`pressed()` beside `fetch()`:

```ts
import type { PressHandler } from "@phantamorphism/cell"; // packages/sdk

export default {
  async fetch(req, env) { /* ... */ },
  async pressed(press, env) {
    if (press.on === "notification") { /* press.id, press.button, press.data */ }
    if (press.on === "menu") { /* press.id, and press.window: the one that was in front */ }
    if (press.on === "tray") { /* press.id */ }
  },
} satisfies ExportedHandler<Env> & PressHandler<Env>;
```

What goes wrong in there is in the app's log. `examples/timer` uses all four.

### Notifications

A binding `{ "notifications": true }`:

```ts
const seen = await env.NOTIFICATIONS.show({
  id: "tea", title: "Tea is ready", body: "Four minutes",
  buttons: [{ id: "more", label: "One more minute" }], // three at most
  window: "main", path: "/timers/7", data: { timer: 7 },
});
await env.NOTIFICATIONS.remove("tea");
```

- **They show with no window open.** Pressing one opens Cell if it has to, brings that window to the front and then calls
  `pressed()`. `path` is where the window starts if it wasn't open. Pressing a button only calls `pressed()`.
- **`show()` answers `false` if nobody could see it,** and the log says why. Keep what matters in the app as well.
- **The same `id` takes the place** of the one before. An app can show 20 in a minute, `data` has 2000 bytes at most, and
  a press is heard of for as long as the app runs.
- **On a Mac** the system asks once whether Cell may show them, at the first one. They come from Cell, and say which app
  they're of.

### File dialogs

A binding `{ "dialogs": true }` shows the system's own dialogs, with the app's name on them:

```ts
const [picture] = await env.DIALOGS.open({ title: "Choose a picture", types: [{ name: "Pictures", extensions: ["png", "jpg"] }] });
if (picture) await env.PHOTOS.put(picture.name, (await picture.read()).body);

const file = await env.DIALOGS.save({ name: "List.csv" });
await file?.write("a,b\n"); // and again later, with no new dialog
```

- **The app gets only what someone picked.** It knows the file's name and not where it is, and has it until the app
  stops. `env.DIALOGS.get(file)` gives it back in another request.
- **One from `open()` can only be read.** To write in files that were there, ask for [a folder](#a-folder-of-someones-own).
- **Cell's own files** are refused, whoever picks them.
- **Pages have their own way,** which also works in a browser and on Cloudflare: `<input type="file">`, and a link with
  `download`. In a window, such a link asks where to save the file.

### Menus and the tray

Both are in `app.json`, and need no binding as long as they stay the same:

```json
"menu": [
  { "label": "File", "items": [
    { "id": "new", "label": "New note", "key": "CmdOrCtrl+Shift+N" },
    "-",
    { "label": "Export", "items": [{ "id": "pdf", "label": "As PDF" }] }
  ] }
],
"tray": { "icon": "tray.png", "items": [{ "id": "quick", "label": "Quick note" }] }
```

- **Menus** are in a Mac's menu bar while the app is in front, beside Cell's own. One that's called File, Edit or View adds
  to the one that's there. Elsewhere they're at the top of the window. Their keys work there too.
- **The icon** shows from when the app starts until it stops, while Cell is open. Its menu has a way to open the app on top.
  A PNG in black alone takes the colour of a Mac's menu bar. On Linux, it needs `libayatana-appindicator3`, and with an icon
  there, Cell stays when its window closes.
- **To change them** while the app runs, such as a tick or a few words beside the icon, add a binding `{ "menus": true }` and
  call `env.MENUS.setMenu([...])` and `env.MENUS.setTray({...})` with all of it anew. With `null`, the menus are as in
  `app.json` again, and the icon goes. Only an app with a `tray` in `app.json` can have one.

### Who sees what, and where

Whoever adds the app sees first that it shows notifications or an icon, asks for files or has menus. Under **Reach** in its
settings, they can switch off the first two.

| | In Cell's window | Cell with no window | Cell in a browser | By itself, `--standalone` | `--standalone --headless` | On Cloudflare |
|---|---|---|---|---|---|---|
| Notifications | Yes | Yes | The system's. Where there is none, on the page | Yes | Yes | `show()` is `false` |
| File dialogs | Yes | None picked | None picked | Yes | None picked | None picked |
| Menus | Yes | No | In the app's bar | Yes | No | No |
| Tray | Yes | No | Its menu, in the app's bar | Yes, also with its windows closed | No | No |

`env.DIALOGS.available()` says whether a dialog can show. Without one, `open()` gives an empty list and `save()` gives `null`.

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

`call()` takes what `fetch()` does. With `{ signal: AbortSignal.timeout(5000) }` it gives up after 5 seconds, and the
extension's side of it stops too.

The extension says what it adds and binds to what it needs:

```json
"extends": { "app": "dev.example.chat", "adds": [{ "to": "command", "worker": "tools", "info": { "name": "roll" } }] },
"workers": { "tools": { "main": "src/tools.ts", "bindings": { "LINES": { "offered": "lines" } } } }
```

`env.LINES.fetch()` reaches the app's `lines` worker, which finds the caller's id in `x-called-by`.
The host sets that header, so nobody can claim another's. To see it, run `examples/chat` in the manager, open its
settings at **Extensions**, install Chat tools from the marketplace and type `/roll 2d6` in the chat.

An app can come with extensions of its own, in folders inside its own:

```json
"brings": ["extensions/clock", "extensions/weather"]
```

- **Adding the app** shows them below it, each with what it can reach and a box to leave it out. Those left out, and
  ones that a later version brings, are at **Extensions** in the app's settings.
- **Each is still an extension like any other,** with its own process, storage, **Stop** and **Remove**. Removing
  the app leaves them in the list.
- **Restart,** or `cell restart <app>`, takes along every extension of the app that runs, wherever it came from, and
  leaves one that's stopped as it is. All new code is built first. If the app's own can't be, nothing stops.
- **From Git,** each gets its own copy of the repository and its own `build`, and is updated like the app. So an
  extension can't rely on files that the app's `build` makes.

A published app and Cloudflare leave them out, as they have no extensions.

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

### Buckets on a storage server

**VersityGW** in the marketplace adds the same kind of bucket, kept by [VersityGW](https://github.com/versity/versitygw), a
storage server that speaks S3. Press **Install**, and Cell downloads the program from the project's own releases, about
35 MB, checks it and starts it. There's nothing to set up.

- **It runs only while Cell does.** It starts and stops with the extension, and nothing is left when Cell is killed.
  When the server falls over, it starts again.
- **Only Cell reaches it.** It listens on no port, only on a socket in a folder of yours, with a key that's new each time.
- **Your files are plain files,** in the folder that the extension's **Storage** tab shows. Names that would meet on a
  disk are written differently there: `Trips/2026/beach_1.jpg` is `=trips.~/2026.~/beach_1.jpg`. Change them through an
  app, because what you put there by hand isn't seen.
- **It gives an app the answers that R2 does,** but a name can have about 800 characters, and fewer if many are
  capitals or not in a to z.
- **Backups** of the extension have all of it.

For another server that speaks S3, change `services` in `examples/versitygw/app.json`, and `src/versitygw.ts`, which has its
region, its bucket and how it names files. The rest is the same for all of them.

### A server of someone else's

Such a program doesn't know that it runs for an app. So its service says where things go, and Cell fills that in:

```json
"services": {
  "server": {
    "command": ["some-server", "--listen", "{socket}", "--data", "{data}/files/"],
    "env": { "SECRET_KEY": "{key}" }
  }
},
"workers": { "web": { "main": "web.js", "bindings": { "SERVER": { "service": "server" }, "KEY": { "key": "server" } } } }
```

- **`{socket}`** is the path of a Unix socket that only you can reach. A server that can't do that gets `{port}`, a free
  port on this computer, which other programs can try too. One of the two has to be there.
- **`{data}`** is its folder in the app's own data, so it's in the backups. Folders in it that the command names with a
  `/` at the end are made first.
- **`{key}`** is random and new at each start. The binding of the kind `key` gives it to a worker.
- **It's ready** once it takes connections, and has 10 seconds for that. It gets nothing of your environment but `PATH`
  and the like.
- **It ends with the app,** whatever happens to Cell, and what it started ends too. When it ends by itself, the app
  starts again.

### The programs and files that an app needs

A service or a job can need a program that isn't in the app's folder, and data for it, such as a model. `programs` and
`files` say how to get each, for each system:

```json
"jobs": {
  "listen": { "command": ["./listen.sh", "{program:ffmpeg}", "{file:model}"] }
},
"programs": {
  "ffmpeg": [
    { "on": "mac-arm64", "download": "https://example.com/ffmpeg-8.0-mac-arm64.tar.gz", "sha256": "...", "bytes": 24000000, "unpacked": 79000000, "file": "ffmpeg-8.0/ffmpeg" },
    { "on": "linux-x64", "file": "bin/linux-x64/ffmpeg" },
    { "on": ["mac-x64", "linux"], "run": "brew install ffmpeg" }
  ]
},
"files": {
  "model": [{ "download": "https://example.com/model-2.onnx", "sha256": "...", "bytes": 560000000 }]
}
```

- **A command finds them by name.** One that starts with a name from `programs` runs that program. Anywhere else in a
  command, and in a service's `env`, `{program:<name>}` and `{file:<name>}` become the whole path of the thing.
- **Nothing happens before you agree.** Cell shows the address and the size, or the exact command, where it shows what
  the app can do, and when you say no, nothing was fetched or run. In a terminal `cell get <app or folder>` asks the same,
  and `--yes` is the answer where nobody can give one. An update from Git that changes any of it asks again.
- **The first way that fits is the one,** so put the best first. `on` is `mac`, `linux` or `windows`, with `-arm64` or
  `-x64` for one chip, or a list. Without it, it's for every system. Cell doesn't run on Windows yet.
- **`download`** is one version of it, and `bytes` is how large that is. With `file` it's an archive, such as a `.tar.gz`,
  and `file` is the program in it. Then `unpacked` is about what all of it takes on the disk. Of an archive for `files`,
  `file` can be a folder, and `.` is all of it. Without `file`, the download is the thing itself, and gets its name from
  app.json, such as `model.onnx`.
- **Cell takes a download only if its `sha256` is right,** and keeps it once for all the apps that name it, with the license
  that came along. It's deleted with the last app that needs it. Backups don't have it, since Cell can get it again.
- **One that breaks off goes on from where it was,** by itself at first and then when you try again within a day. Half of
  one is never used. Cancel deletes what came so far, and one that doesn't fit on the disk isn't begun.
- **`file`** alone is in the app's own folder. Git keeps every version of it, so this is for small ones. Put its
  license beside it.
- **`run`** is a command that installs a program, for `sh` in the app's folder. It counts as done when the program is there.
  Cell looks where Homebrew puts programs too, and when Homebrew isn't there, it says so or takes the next way. A command
  can't use `sudo` or ask for a password: then it fails, and you see what it printed. What it installed stays when the
  app goes.
- **When something goes wrong,** the app isn't added, and an update leaves the old version as it was. What a command did
  before it failed can stay.
- **On a Mac** what Cell downloads, and what Git fetches, isn't held back as a browser's download is. Programs for Apple
  silicon need a signature all the same, and a tool's own release normally has one. A program in a folder that came
  through a browser is held back, and Cell says so.
- **A published app** takes along what's in `file` or `download` for the system that it's made on, with the license. Run
  `cell get` first. It can't run a command yet.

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
- **Jobs** don't either, and nothing takes their place by itself: `create()` and `get()` throw. A worker that should
  work in both can catch that and call something else, such as a container or a service on the web.
- **Queues** are Cloudflare's, with the app's id before their name, also in `batch.queue`. Make them before the first
  deploy, as with buckets.
- **Topics** become a small Worker that sends each event to the queues that follow it. Nothing is kept there for a
  queue that comes later, `message.id` isn't a number, and apps can't follow each other's.
- **Schedules** are Cron Triggers. A run that's missed there stays missed.
- **Folders of files** are static assets, copied into the project.
- **Containers** are Cloudflare's, from the same Dockerfiles. Wrangler builds them, for `linux/amd64`, and needs Docker for
  that. With one `image`, `memory` and `cpus` become the smallest instance that has both, and with
  several the code says it in `start()`. One beside the app doesn't run there, and needs a worker in its place, as a native service does. `grace` and `fuse` do nothing there: Cloudflare
  gives every container 15 minutes to finish, and lets all of them mount.
- **Code that comes while it runs** works the same there. It needs a paid Workers plan, and its limits are kept.
- **Secrets** are Worker secrets with the same names in `env`. One that's only for some sites is an ordinary one there: the
  worker sees it. Nor does a list of sites hold. In place of [your accounts](#your-accounts) it's a token that you make for it.
- **Another app** is a service binding. Deploy that app first, in the same account.
- **An address in the house** isn't reached from there. The project says what to add: a service of Workers VPC, through a
  tunnel.
- **Buckets** are R2 buckets, with the app's id before their name. Make them before the first deploy: the
  commands to do that are printed too.
- **Windows and extensions** aren't there: `open()` answers `false` and `list()` is empty.
- **Anyone with the address can open it.** On the desktop only the app's own windows can. Put sign-in
  in front, for example with Cloudflare Access.
- **Data** isn't copied between the two.
- **Classes that were renamed, moved or deleted** are so there as well, with the same lines. There, a deploy deletes what a deleted
  class stored at once, and nobody asks. A class that moves to another Worker needs one more deploy first, which the commands say.

## Release

Every merge to main gets the next version by itself: a tag such as `v0.1.4`, once the tests pass. `package.json` has the
number, and `scripts/version.mjs` writes it everywhere else. Raise the middle number there if an app or a project that
uses Cell may have to change something. [The same file works for other projects](.github/actions/versions/README.md), so
the tags of an app from Git say the same as Cell's own.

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
window (Tauri) --.
browser ---------+- core -- supervisor -- workerd, app 1 -- its native services
`cell` ----------'                     '- workerd, app 2
```

- **One process per app.** Adding, restarting or crashing one leaves the others alone.
- **The core** is a program without Tauri. It starts with the first window, `cell start` or `cell --headless`, and there
  is one for each folder of data. The window and the command talk to it over a Unix socket in that folder,
  and a browser over HTTP, with the same commands. One that a window started ends by itself once no app runs
  and nobody watches. After an update, `cell` first checks that the new one can
  start, then puts it in the old one's place and starts the apps again. A copy of Cell in another folder asks first.
- **The supervisor** is the core's program run a second time. If the core dies, its stdin closes and it stops
  everything, so nothing is left behind.
- **`--standalone`** has no core: the shell, or the core's program without a window, runs the one app itself.
- **Data** is in `~/Library/Application Support/cell/apps/<id>` on a Mac and
  `~/.local/share/cell/apps/<id>` on Linux, unless the manager's settings name another folder. An app run on its own has its own folder there.
- **An app's port** only answers its own windows. Each launch has a new session that the windows
  carry in a cookie, and every app has its own cookie store.
- **An app inside the manager** is a webview of its own over the manager's page, not a frame in it.
  Tauri's commands are allowed for the manager's page by name, so an app can call none of them.
- **The pages are made with [Palette](https://github.com/phantamorphism/palette),** a UI library of plain CSS and a few
  elements. It's a package in `package.json`, at one version, and the build puts its files in the programs. Nothing of
  it is copied here. New versions come in as [Release](#release) says. Its licences are in the page too, under
  `/palette/licenses/`.

## Use it as a library

`crates/host` runs apps with no windows, and `crates/desktop` adds the windows. The manager and the
shell are built on them, with `crates/core` for everything about many apps.

```rust
cell_host::init(); // first in main

let host = Host::new(Tools::beside_this_program(), &data, |event| println!("{event:?}"))?;
let id = host.start("examples/notes".as_ref())?;   // others keep running
let url = host.window_url(&id, "/")?;
host.stop(&id);
```

`cell_desktop::Windows::of_host` shows a host's apps in windows. Give `Windows` a `Home` to show them inside a
window of yours, as `crates/manager` does.

## In this repo

| Folder | What it is |
| --- | --- |
| `crates/host` | The library: app.json, the workerd config, the supervisor, secrets |
| `crates/backup` | Copies of an app's data: reading it while the app runs, and keeping it in another place |
| `crates/core` | The core: the list of apps, its commands over a socket and HTTP, and the manager's page |
| `crates/desktop` | App windows, on Tauri |
| `crates/shell` | Runs one app as a program of its own |
| `crates/manager` | The manager's window |
| `crates/palette` | Finds Palette where npm put it, for the pages of the core and the shell |
| `Dockerfile` | The core in a container |
| `docs` | What a repository needs for Cell to install an app from it |
| `packages/sdk` | The npm package: the command, and the types that workers import |
| `examples` | Notes, with a native vault in Rust, Chat, over WebSockets, an extension of Chat, Files, in a bucket, Plain text, in a folder that you choose, two extensions of Cell, Shared bucket and VersityGW, and Boxes, in containers |

```sh
npm test                 # the library, against real workerd processes
npm run test:ui          # the manager and the shell in real windows. Linux only, see test/ui.sh
npm run test:web         # the manager in Chrome, apps from Git, several cores, and who gets in. No screen and no webview
npm run test:internet    # who gets in from the internet, with stand-ins for both tunnels
npm run test:docker      # two worktrees in two containers, in Chrome
npm run test:containers  # containers, what they can reach and what's left of them. Needs Docker and Chrome
npm run test:package     # a published app, away from this repo. Linux only
npm run test:versitygw   # buckets on a real VersityGW, which this downloads. The part with windows is Linux only
npm run test:npm         # the npm packages, installed in an empty project. Linux only
npm run test:cloudflare  # the Wrangler projects, under a dry run and `wrangler dev`
```

## Known limits

- workerd isn't a hardened sandbox, and neither is this. Run only apps you trust.
- Loading code is experimental in workerd. A loop in code that an app loads holds up that app, and no other.
- workerd marks its on-disk storage as experimental, so its version is pinned in `package.json`.
- Buckets use workerd's own R2, which is experimental as well. A file's name can't have `.` or `..`
  between slashes there, and one part of an upload in parts can be 64 MB at most.
- Containers run with Docker, so a published app can't have them, and neither can an app while Cell itself is in a
  container. They have TCP and names, and no other UDP and no IPv6.
- workerd calls its support for Docker one for development. It needs a system with version 2 of cgroups, which all of today's
  have: without it a container doesn't start, as its walls wouldn't hold.
- An extension and its app call each other with `fetch`. WebSockets and RPC don't cross between them.
- A secret that's only for one site stays out of the worker, not out of what that site answers. If it repeats the key in a
  page, the worker can read it there.
- Anything that an extension's workers can reach themselves, such as the internet, is up to its own
  `app.json`. The manager shows it before installing.
- A copy of the manager from npm has no examples, so its marketplace starts without a source.
- Several webviews in one window is a feature that Tauri still calls unstable, so its API may change.
- Changing a worker's code needs a restart of that app.
- Before macOS 14, the apps in one manager share their web storage.
- Windows, the operating system, isn't supported yet.
