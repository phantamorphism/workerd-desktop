# Apps in Git

Cell can install an app from a Git repository, and say when there is a new version. This page is for whoever has an
app in a repository, and describes what Cell looks for there. Nothing has to be registered anywhere.

## What a repository needs

1. **An `app.json`,** at the top of the repository or in a folder up to three levels down. It's the same file that
   Cell runs the app from, so there's no second one to keep.
2. **A `build` in it,** if the app needs something before it can run:

   ```json
   "build": ["npm ci", "npm run build"]
   ```

   Each line goes to `sh` in the app's folder, one after the other. Cell bundles the workers itself, so many apps have no use for
   this. Without `build`, Cell gets the [npm packages](../README.md#npm-packages) that the workers import, and runs no
   script of theirs. If `package-lock.json` has packages that come with an install script, it runs `npm ci` instead, with
   those. Both are shown first. `"build": []` says that the app needs nothing.
3. **A tag for each version,** such as `v1.2.0`:

   ```sh
   git tag v1.2.0 && git push --tags
   ```

   A release on GitHub, GitLab or elsewhere makes such a tag, so making a release is enough. On GitHub
   [this workflow](../.github/actions/versions/README.md) makes one after every merge, once the tests pass.

4. **`brings` in `app.json`,** if extensions of the app are in folders inside its own, such as
   `"brings": ["extensions/clock"]`. They're offered with the app, and each runs its own `build`. All of them go by the
   same tags.

Then this installs it:

```sh
cell install https://github.com/someone/app
```

The same address works in Cell's marketplace, under **Install from Git**.

## Versions

- **A version is a tag** of three numbers, with or without a `v`: `v1.2.0` or `1.2.0`. The highest is the newest,
  whenever it was made.
- **`v2.0.0-beta.1`** and others with a dash are never offered to anyone. Name one to get it: `someone/app#v2.0.0-beta.1`.
- **Without any such tag,** Cell follows the main branch, and every commit there is a new version. Once there is a tag,
  only tags count.
- **Tags are all that Cell reads,** and not GitHub's own list of releases: they're the same on every server, and a private
  repository's are there with the sign-in that Git has already. What you mark as a pre-release on GitHub needs a dash in
  its tag too.
- **A larger step says so.** The last number is for changes that ask nothing of anyone. Raise the middle one when an
  update may need attention, and Cell says that beside the button. From `1.0.0` on the first number does that.
- **Never move a tag.** Who has that version isn't told.

## When it needs a newer Cell

An app that uses something new in Cell can go out before everyone has that Cell. Its `app.json` says which one it needs:

```json
"cell": "0.1.15"
```

That's the oldest Cell that the app runs on, and every later one is fine too. Which one you have is at `version` in the
`package.json` of your clone of Cell.

- **An older Cell takes the newest version that it can run,** both when it installs the app and when it looks for updates. It
  says which one is out and which Cell that needs. So whoever has a version that works stays on it.
- **If there is none,** the app isn't installed, and the message names the Cell that it needs. The same goes for a branch, a tag
  that someone named, and a repository without version tags, where there is nothing older to take.
- **Once Cell is updated,** it looks again by itself, unless Settings says not to look.
- **Write it in the version that needs it,** and leave it in from then on. Nothing else in the file is read before it, so it can
  be full of what an older Cell never heard of.
- **It works from Cell 0.1.15 on.** One from before that doesn't know this line either, and refuses the file.

Without it, Cell refuses an app with anything in `app.json` that it doesn't know, and names the line. It never leaves one out and
goes on: that may be the one that limits what the app reaches, or that asks for something.

## What an update does

Cell looks for new versions once a day, and shows a button. When someone presses it:

1. Cell gets the new version into a folder of its own, runs its `build` and bundles its workers. The old one goes on
   meanwhile, and if something fails here, nothing has changed.
2. If the new version can reach or run something that the old one couldn't, that's shown first and needs a yes.
3. The old one stops, and its data is copied. The new one starts with the data.
4. It has started once its first window's page answers with anything but an error (a status of 500 or more). If it
   doesn't, the old version comes back with the copy of the data. Otherwise the copy goes.

So for an app that people update:

- **Changing how data is stored is the app's own job,** when it starts or when it first reads something old. Keep it in
  one transaction where you can. A new version can meet data from any version before it.
- **Say what became of a Durable Object class** that's renamed, moved or gone, [in `objects`](../README.md#when-a-class-gets-another-name),
  and leave that in for those who skip versions. Without it a renamed class starts empty. Cell warns about that.
- **Data of a class that's `deleted`** is shown with its size first, and goes once the new version has started.
- **Keep the names of workers,** or set `storageKey` to the old `<worker>.<Class>`.
- **Keep the `id`.** With another one it's another app, and Cell refuses it as an update.
- **Let the first page fail if something is wrong.** A page that answers and then shows an error counts as started.
- **Expect alarms and messages twice.** Schedules wait until the new version has started. workerd runs an alarm that's
  due as soon as there is a process, and a queue hands out its messages. If the old version comes back after that, so
  do they. They can come twice on Cloudflare too.
- **Only the app's own data is copied.** What it changed somewhere else stays changed: in a bucket that apps share, in
  a service on the web, in files of a native program, or in a folder that someone chose for it.
- **A folder that it starts to ask for isn't there at first.** Whoever updates chooses one afterwards, or lets it write in
  the one that it only read. The new version has to work without, or say what it needs.

Going back later is possible with `someone/app#v1.1.0` after removing the app, and then the old version gets the data as
it is by then. Cell keeps no older copy itself. Where `cell backup --to <folder>` says where backups go, each update makes
one first, and `cell restore` puts that data back.

## Addresses

| Address | What it gets |
| --- | --- |
| `https://github.com/someone/app` | The newest version, and later ones |
| `someone/app` | The same, on GitHub |
| `git@github.com:someone/app.git` | The same over ssh |
| `https://github.com/someone/app/tree/main/apps/chat` | The app in that folder. Copy it from the browser |
| `someone/app#:apps/chat` | The same, without a browser |
| `someone/app#next` | The branch `next`, and each commit that's added to it |
| `someone/app#v1.2.0` | That version, and never another |
| `/path/to/app.git` or `./app` | A repository on this computer |

Only `https`, `ssh` and this computer's own files work. Where a repository has several apps, Cell asks which one.

## A marketplace

A repository can also be a list of others. Whoever adds it under **Add source** sees its apps in the marketplace, each
with a button to install it. It needs one file at its top, `market.json`:

```json
{
  "name": "Small things",
  "apps": [
    { "address": "someone/notes", "name": "Notes", "description": "Keeps notes on this computer." },
    { "address": "https://github.com/someone/tools#:apps/clock", "name": "Clock" },
    "#:apps/dice"
  ]
}
```

- **`address`** is any address from the table above. One that starts with `#` is in the same repository as the list. An
  address alone is enough, and then the app is called what its repository or folder is called.
- **`name` and `description`** are for finding an app. What it reaches and runs isn't in the list: Cell reads that in the
  app's own repository, and shows it before anything is installed.
- **Nothing of a list runs,** and adding or removing one installs and removes nothing. Cell takes only that file from the
  repository. It can be 1 MB, and name 1000 apps.
- **Cell looks once a day** for a new list, and keeps the last one for when there's no network. The list has versions in
  the same way as an app: with version tags, the newest one counts, and otherwise the main branch.
- **An app that you have from a folder** shows as being there when the folder is a clone of the same repository. Cell reads
  that in the clone. It can't tell for another folder, and then says so after a look, before anything is installed.
- **A path on your computer** in someone else's list is left out. So is what Cell can't read, and the marketplace says so.

It's added with the same addresses, so a list can be on a branch or in a folder: `someone/apps#:lists/small`. A private one
works with the sign-in that Git has, and so do private apps in it. Where Git has none, an account at GitHub that's
linked in Cell's settings does.

## Signing in

Cell runs the Git that's on the computer, and Git signs in as it always does: with what it has in the keychain, with
`gh auth setup-git`, or with an ssh key. So a private repository works once `git ls-remote <address>` does in a
terminal. Cell never asks for a password or a token, refuses an address with one in it, and passes none on to an app.

## What runs, and when

- **Looking at an address runs nothing of it.** Cell gets the files and reads `app.json`. Hooks don't run, and
  submodules and files in Git LFS aren't fetched. If you need those, get them in `build`.
- **`build` runs as you,** with all that you can do, before the app is in workerd's sandbox. So does whatever it
  installs. That's why Cell shows the lines and waits for a yes. It gets no variables of Cell's own, such as the token
  for the browser.
- **An app without `build` and without native programs** can only take in files from its own repository. One that imports
  a file of yours isn't installed.
- **The programs that an app needs** and says how to get, in `"programs"`, come before its build. The address or the
  command is in what you agree to, and a new version that changes it asks again.
- **Cancel, or Ctrl-C,** ends the build and everything it started. So does the end of Cell. A program that a step leaves
  in the background ends with the step. On a Mac, one that takes a session of its own gets away.

## Where it goes

Each app has a clone of its own, in `git/<id>/<commit>` in Cell's data folder, without the history. It's Cell's: an
update replaces it, and removing the app deletes it. Cell says so first if you changed something there. To work on an app,
clone it yourself and run `cell <folder>`. The app's data is somewhere else and stays when the app is removed.
