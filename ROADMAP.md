# Roadmap

An alternative to Electron: an app is a set of Workers and Durable Objects with its own windows. It
runs on workerd and the system webview, and the same worker code deploys to Cloudflare.

The parts are the SDK (a library), the shell that wraps an app, and the manager's UI. They serve two
workflows with one app format:

- **Single app:** publish one app as its own desktop app.
- **General purpose:** a running app that you deploy things into and install extensions in.

**Where it stands:** all of these are done on Linux. The manager runs on a Mac with apps in it, and publishing
an app hasn't been tried there. Nothing has been deployed to a real Cloudflare account, only to `wrangler dev`.

Each milestone is done when its "works when" line is true and a test in this repo shows it.

## 1. Core library and app config

An app is a folder with an `app.json`: its workers, bindings, storage, secrets, native services and
windows. The library reads it, generates the workerd config, and starts and stops workerd.

**Works when** `npm start examples/notes` opens the example in its own window, its data survives a
restart, a mistake in `app.json` gives an error that names the field, and nothing is left running
after a quit or a crash.

## 2. Several deployments at once

One workerd process per app, side by side, with apps added, restarted and removed while others run.

**Works when** an open WebSocket and the data of one app are untouched while another is added,
restarted and killed, and the memory of each process is measured.

## 3. Manager app

A desktop app built on the same library: open or create an app, edit its workers, bindings, storage,
secrets and windows, start and stop it, and read its logs. It writes plain `app.json`.

**Works when**, by clicking only, you can open an app, change a binding, set a secret, run it, and
add a second app while the first keeps running.

## 4. Windows SDK for workers

"Windows" as in app windows. A worker gets a binding that opens, closes, focuses, retitles and lists
its own app's windows. The same call on Cloudflare returns "not available" instead of failing.

**Works when** a worker opens a second window from a request, an app can't touch another app's
windows, and the same code runs under `wrangler dev` with the calls turned into no-ops.

## 5. Extensions

An extension is another app folder that says which app it extends, what it adds and what it may
reach. It installs into a running app and runs in its own workerd process.

**Works when** an extension installed into a running app shows up in it without a restart, can only
call what the app offers it, and crashing or removing it leaves the app working.

## 6. Publish a single app, and Cloudflare

`npm run package <app>` makes a desktop app with its own name and icon. `npm run cloudflare <app>`
generates the Wrangler configs from the same `app.json`. On a Mac the result is one signed `.app`
rather than one bare file, because everything in it has to be signed.

**Works when** a packaged example runs from its bundle with no repo around it, and the generated
configs pass `wrangler deploy --dry-run` and run under `wrangler dev`.

## 7. The command

`cell <folder or file>` opens an app in the manager, and `--standalone` runs it by itself.
npm brings the programs ready-made, so another project's README can say `npx @phantamorphism/cell .`

**Works when** the packages, installed in an empty project, run a folder, a file and a standalone app,
a second command goes to the manager that's open, and nothing is left running afterwards. Done on
Linux. It isn't published to npm yet.

## 8. Apps inside the manager, and its settings

A running app shows in the manager's own window, next to the sidebar, and can move out to a window
of its own and back. The manager has settings: where apps open, and where data and logs go.
The app has the whole window beside the sidebar, which folds to a strip of icons. Its workers, windows
and the rest are behind a settings button.

**Works when** switching between apps and moving one in or out leaves its page and connections as
they were, a page inside the manager can call none of its commands, and the data can move to another
folder and still be there.

## 9. The marketplace

A page in the manager to find and install apps and extensions, from sources that you can add to. The
first source is `examples`, and the others are folders.

**Works when**, by clicking only, you can find an app and an extension, see what each can reach, install
and open them, and add a source that is still there the next time.

## 10. A service any app can bind to: buckets

An app names a bucket in `app.json`, and its worker gets an R2 bucket. workerd's own R2 answers, with the
files in the app's folder of data, so a published app has it as well.

**Works when** the same worker gets the same answers from its buckets on the desktop and under
`wrangler dev`, a worker without the binding and another app reach none of it, files survive a restart
and a crash halfway through a write, and the manager can add a bucket and shows what's in it.

## 11. Extensions of Cell that add kinds of binding

An extension adds a kind to the list that every app's bindings are chosen from. It runs in its own process,
and apps that give the same name share what's behind it.

**Works when**, by clicking only, you can install an extension, choose its kind in two apps with the same
name and see in one what the other saved, with their code unchanged, a bucket from an extension passes the
same questions as Cell's own, and nothing of it is left running after a quit.

## 12. The core without a window

The part that runs the apps is a program of its own. The window, a browser and the command are ways to reach it,
and each can come and go. It runs in the background, in the foreground or in a container, and one app can also run
by itself with neither a window nor the core.

**Works when** apps go on as they were while the window closes, crashes and opens again, two worktrees of one app
run in two containers in the same browser with their own code and data, nobody gets in without the token and no
app's page can reach the manager, a machine with no webview can build and run it, and nothing is left running
after `cell stop`, Quit or a crash.

## 13. Things that happen by themselves

A worker's `scheduled()` is called when `app.json` says so, an app that falls over comes back, and Cell can start
when its user logs in.

**Works when** a schedule runs on time, again after a failure, and once after the app was off; the manager shows
when it's next and how it went, and can run it now; and an app whose process is killed is back with its data and its
schedules, after a pause that grows when it keeps falling over.
Starting at login has only been tried in parts: what the system runs, and the files that say so.

## 14. Queues and topics

A worker leaves messages for another, and events for whoever follows them, in this app or another one. They're on
disk until someone has dealt with them.

**Works when** the same worker gets the same from its queues on the desktop, in a published app and under `wrangler dev`,
no message is lost when the app is killed with some of them out, never more batches are out than `app.json` says, an
app that was off gets every event of another app once and in order, and the manager shows what each queue holds.

## 15. Jobs

A worker starts a native program for one piece of work, gives it files and gets files back.

**Works when** a run gets its files and parameters and the worker gets what it made, one that takes too long or too
much memory is ended with everything it started, no more run at once than `app.json` says, nothing is left running
when the app stops or is killed, the app hears of a run that ended while it was off, and the manager shows how far
each one is and can stop it.
A job in a container is an object that starts one, and hears when it ended. See 25.

## 16. A folder of files

A worker serves a folder, so a page can have as many scripts, pictures and fonts as it likes.

**Works when** a page in the manager loads its script, style and font from the folder, every path gets the same answer
from Cell, from a published app and under `wrangler dev`, and nothing outside the folder can be read through it.

## 17. Backups

Every app's data has copies in another folder or in a bucket on S3 or R2, made while the app runs, and one app can go back to any of them.

**Works when** each copy that's made during heavy writing opens without damage and has all that was answered by then,
nothing is sent twice, a copy with a part missing or broken is refused before anything happens to the app, Cell can be
killed at any moment of a restore and the app has the one or the other whole, what was replaced can be had back, and
another Cell with the same place can take an app over. In a bucket all of that holds when the server fails now and
then, and the bucket's key is only in the keychain. Cell's settings show when an app has gone without one for days. Tried with two servers that speak S3, not with Amazon or Cloudflare.

## 18. Apps from Git

An app is installed from a repository by its address, and Cell says when there is a new version. What a repository needs
for that is in [docs/git.md](docs/git.md).

**Works when**, by clicking only and from the command, someone can install an app, see first what it reaches and runs, and
update it; a new version that can't be built, doesn't start or answers with an error leaves the old one running with its
data; a hostile repository runs nothing before a yes, takes in no file of whoever installs it and shows nobody's password;
and no Git and no build is left running after a cancel or a crash. Tested on Linux, against repositories on the same
computer.

## 19. Marketplaces in Git

A repository with a list of others is a source in the marketplace.

**Works when** adding one runs and installs nothing, each app shows what it reaches from its own repository before it's
installed, a list can't lead to files of whoever adds it, and the last list is still there with no network.

## 20. What a terminal can do

An app's secrets can be set without a window, which a container and an app that runs by itself need.

**Works when** a value that's typed never shows, one from another program arrives whole, neither is in a command, a log or
a list of processes, and the app has it from its next start, in Cell and by itself.

## 21. An app with its extensions

An app says which extensions come with it, and they're added with it and start again with it.

**Works when** someone who adds an app sees each extension and what it reaches, and can leave it out; from a folder, from
Git and for an app that a command opens; and one Restart runs the new code of the app and of its extensions, where a
mistake in the app stops nothing and one in an extension leaves that one running as it was.

## 22. Links and frames of other sites

A link to another site opens in the person's own browser. An app's window shows a page that another site has for being
shown, if `app.json` names the site.

**Works when** a frame of a named site shows in Cell's window, in a window of its own and in an app that runs by itself; one
of another site stays empty, also when a named site leads there; the window itself stays at the app; a link on the page or in a frame opens in the browser after a click and never without
one; and someone who adds
the app, or an update that names another site, sees which.

## 23. An app on the internet

Someone shares an app through a tunnel of theirs at Tailscale or Cloudflare, and makes a pass for each agent or browser
that may use it.

**Works when** a call with a pass reaches that app with its streams and WebSockets, and one without reaches nothing; no
name, address or header in a call leads to Cell itself or another app; ending a pass or the sharing closes what was open;
and no tunnel is left after `cell stop`, a crash, or a kill of any of the programs. Tested with stand-ins for the two
tunnels' programs. It hasn't been tried with a real one.

## 24. Code that an app loads while it runs

An app runs code that it got or made itself, with the calls of Cloudflare's Worker Loader.

**Works when** the same app gets the same from it on the desktop, in a published app and under `wrangler dev`; loaded code
that is given nothing reaches nothing, this computer included; code for which nothing is said reaches no more than the
worker that loads it; none finds Cell's own parts or another app; and whoever installs or updates the app is told before.

## 25. Buckets on a storage server

An extension that runs a storage server and adds its buckets to Cell. MinIO, the first idea, isn't maintained any more, so
it's VersityGW. What's particular to that is in two places, so that another one that speaks S3 can take over.

**Works when** two apps that choose the same bucket share its files and get the answers that R2 gives, also for names
that a disk would mix up; the server listens on no port, and is gone when Cell is, however Cell ended; whatever an app
was told is saved is there after the server was killed; and a backup made while an app writes goes back whole. Tested with
VersityGW 1.12.0 on Linux, and without a window on a Mac with either chip.

## 26. An app that's busy

An app says what it's in the middle of, and Cell waits for that before it stops the app, for whatever reason it does.

**Works when** an app that says nothing stops as fast as before; whoever stops one sees what it waits for, in the window and in a
terminal, and can go ahead or let it go on; what goes on can begin new work again; one that hangs, lies or crashes holds
Cell up for no longer than it said it would; and a signal, a shutdown and a crash of Cell wait for nothing and leave
nothing behind. On a Mac, Quit from the menu and the Dock hasn't been tried yet.

## 27. The programs and files that an app needs

An app says how to get a program that it doesn't keep in its folder, and data for it: a download, a file or a command, for
each system. Cell shows that with its size, and does it after a yes.

**Works when** one press on Install brings VersityGW and its first bucket; nothing is fetched or run before a yes, in a
window, a browser or a terminal; only the download with the right checksum is taken; a no, a failure or Cancel adds no app;
an update that changes a download or a command asks again; a large download that breaks off goes on, and half of one is
never used; and a download goes with the last app that needs it. Tested
on Linux, and without a window on a Mac with either chip. The system that's in the format and not built is Windows.

## 27. Cell updates itself

From a clone of this repo: it looks once a day, says that there's a newer version, and builds and starts that when
someone presses Update. The version that ran makes the switch, and comes back with the data if the new one doesn't start.

**Works when** a clone with someone's work in it is left alone, a version that can't be built or started changes nothing,
one that starts no app is undone with what it did to the data, the window comes back by itself after an update, going back
works, and nothing is left running. Done on Linux, and tried on a Mac.

## 28. What an app may reach

A worker can be kept to a list of sites, a secret to the site that it's for, and an app can ask another app or use one address
in the house without getting everything there.

**Works when** nothing that only looks like a listed site gets through, and no redirect leads out of the list; a secret for one
site can't be read in the worker, in the log, in an answer's headers or at any other site; an app gets only what another one
offers to all, and a switch ends that at once; and someone who adds an app sees all of it first.

## 29. A folder of someone's own

An app asks for a folder on the computer, someone chooses which one, and its worker reads and writes files there.

**Works when** an app gets only the folder that was chosen, and runs without one; `..`, encoded paths and links, also one that
takes a folder's place at the wrong moment, lead nowhere; an app that asks for one, or for more than before, says so before
it's installed or updated and gets nothing by itself; and the folder can be changed, held to reading and taken away while
the app runs.

## 30. A folder on another computer

The same, for a folder that's reached over SSH with the system's own `ssh`.

**Works when** the tests of a folder here pass for one there as well; a computer that isn't known, has another key or doesn't let
Cell in is refused and the person hears what to do; one that goes away is out of reach at once and comes back by itself;
and no `ssh` is left when no app has a folder there, or after Cell ends, however it ends. Tested with a real server on
the same computer.

## 31. npm packages, and code that was saved

A worker imports an npm package that the app lists, also one with a `.wasm` file, with no bundler to set up, and an app from a folder starts again when its
code is saved.

**Works when** an app without `node_modules` says what it gets before it gets it, and no script of a package runs unless someone
agreed to that; the same app gives the same answer on Cloudflare; an app with its own build stays as it was; and a save keeps the
data, waits for an app that's busy, leaves the app as it was if the new code has a mistake, and gives it nothing more by itself; a `git pull`, `npm ci` and a build
are one restart; and an app that writes into its own folder doesn't start itself again and again.
Tested on Linux, with npm 10 and 12.

## 32. The microphone

An app's page asks for the microphone as in any browser, and Cell asks whoever sits there, by the app's name.

**Works when** an app that nobody allowed hears nothing, and neither does another app, an extension or another site's page in a
frame; the answer is kept and can be changed beside what else the app reaches, which ends what was listening; the camera stays shut;
and in a browser it's off until someone allows it there. Tested on Linux, in Chrome and, with make-believe devices, on a Mac.

## 33. New versions that change their classes

An app says what became of a Durable Object class that it renamed, moved to another worker or dropped, in Cloudflare's words.

**Works when** objects keep their data and their ids through a rename and a move, in Cell, in a published app and for someone who
skips a version; going back to an older version, and a backup from before or after, have the data under the right name; what's
deleted is shown with its size and stays until a yes; two classes that both have data are never mixed; a version that can't be
built or fails on its first page leaves everything as it was; and the same `app.json` passes Wrangler's dry run. Nothing of it was
deployed to a real Cloudflare account.

## 34. Connections

Someone links their account at GitHub or Cloudflare once, and lets the apps that ask use it.

**Works when** an app that wasn't allowed, or never asked, gets nothing that opens the account; one that was allowed never
has the key in the worker, in the log or at another site; a yes and a no count at once; every app that asks for an account shows
beside it; another account needs each yes again; and unlinking leaves no key behind. Tested on Linux, with servers that stand
in for both services. Signing in on GitHub's own page is ready, and waits for an OAuth app of Cell's there.

## 35. Notifications, file dialogs, menus and the tray

An app tells someone something, asks for a file, and has menus and an icon of its own. One `pressed()` hears what someone
presses in any of them.

**Works when** a notification shows with no window open, and pressing it opens the app; an app gets only the file that
someone picked, and never where it is; a menu's keys reach the app that's in front and no other; an icon brings back a window
that was closed; what an app shows can be switched off; and the same code runs in a browser, by itself and on Cloudflare,
where it can tell what there isn't. Done on Linux, and tried on a Mac up to its question about notifications.

## Next

- **Folders for an app that runs by itself,** and for a published one.
- **More kinds from extensions of Cell:** a mounted folder.

## Later

- Window events to workers, such as one that moves or closes
- A published app that asks for its secrets, and says so when it's already open
- Updates for published apps, signing and notarizing
- A hardened sandbox for apps you don't trust
- Windows, the operating system

## 25. Containers

A Durable Object has a Linux container of its own, with the code that it would have on Cloudflare. Docker or OrbStack
runs it.

**Works when** an app that uses Cloudflare's library for containers runs unchanged; no container can reach this computer,
what runs on it, its network or another container, and none of those can reach into it; every web request that one makes
goes through the worker, if the worker says so; the app starts without Docker, says what's missing and goes on by itself
once it's there; nothing is left running after a stop, a quit or a crash; one that's asked to stop has the time it was
given to finish; and a new version's images are built while the old one runs. Tested on Linux.

An app or an extension also runs containers beside it, as services: a database keeps its data over a stop, a crash and a restore;
one that's kept stays up, is found again and shows wherever it can be stopped; what each gets is shown before the app is added;
and removing the app leaves none, and its folders only if someone wants them.
