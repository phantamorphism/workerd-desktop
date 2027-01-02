# The sandbox

workerd keeps an app's code in: a worker has no way to the disk or to other programs unless its bindings give it one. But
workerd says itself that it [isn't a hardened sandbox](https://github.com/cloudflare/workerd#warning-workerd-is-not-a-hardened-sandbox).
A fault in V8 or in workerd could let code out, and code that's out could do all that you can.

So Cell has the system put a second wall around the workerd of each app. This page says what it holds on each system and what
it doesn't.

## What it holds

| If code breaks out of workerd, can it | Linux | macOS |
| --- | --- | --- |
| read or change your files, or another app's data | No | No |
| start programs, or signal, read or trace other ones | No | No |
| call other programs over a socket, such as Docker or the keychain's | No | No |
| connect to other ports on this computer | No | No |
| connect to your home network | No, unless the app may | If the app reaches the internet, yes |
| reach sites that aren't in the app's list | Yes, if the list isn't empty | Yes, if the list isn't empty |
| answer at another port | No | No |
| see whether a file is there, and how big it is | Yes | Yes |
| read what the system has for every program: `/usr`, and as a normal user `/etc` | Yes | Parts of it |

It still has what the app itself has: its data, its secrets, and whatever it asks of Cell. And some things aren't in the sandbox:

- **Native programs and jobs of an app.** They can do what you can, and **Reach** says which apps have some.
- **Containers.** They have walls of their own, in Docker. An app that has some can connect to every port on this computer,
  since it meets its containers at ports that nobody knows before, and can answer at every port.
- **A single address in the house** (`local`) opens that port on all of the house, since a name can lead to another address each time.
  One on this computer opens that port here.
- **The app's pages.** They run in the browser or the webview, which has its own sandbox.
- **An app's own folder,** if it's on this computer and has `assets`. What builds those files often throws their folder away and
  makes it again, so workerd may read the folder around it.

## How Cell knows that it works

Every time Cell starts, it puts a small program of its own in the sandbox, which tries to read, write and connect where it
shouldn't. Then it has workerd run a worker of Cell's own in there, which stores something and calls a program. This takes
about a tenth of a second. Only if both go as they should are apps held.

If not, apps run as they did before, and Cell says so, with the reason: in **Settings**, under each app's **Reach**, in the app's log and
in `cell status`. What an app's own code does never changes that.

If an app doesn't work in the sandbox, please say so in an issue. Until that's sorted out, **Settings > Sandbox** switches it off,
and so does `CELL_SANDBOX=off` in Cell's environment.

## Linux

It needs Linux 5.19 or later, and no rights that a normal user doesn't have.

- **Files:** [Landlock](https://docs.kernel.org/userspace-api/landlock.html). workerd can read its own program, the system's
  libraries and the app's built code, and write only where the app's data is.
- **System calls:** a seccomp filter allows the ones that workerd and its libraries use. Others answer as if this Linux didn't have
  them.
- **Connections:** each time workerd connects, the kernel asks Cell. Cell reads the address, looks at what the app may reach, and
  makes that connection itself on workerd's socket. So the address can't be changed after it was looked at. Names are
  only asked of the servers in `/etc/resolv.conf`.

In Docker, and where a system forbids one program to take a descriptor from another, the last part isn't possible. Then Cell
holds files and system calls, and says that it can't hold connections.

## macOS

Cell starts workerd with `sandbox-exec` and a profile that denies all that isn't in it. Apple has called that command deprecated for
years, and much of macOS itself runs on the same profiles. If a future version drops it, Cell says that it can't hold apps any more.

A profile can tell this computer from all others, and not your home network from the internet.

## Windows

Cell doesn't run on Windows yet. This is the plan for when it does:

- **An AppContainer for each app,** with a name made from the app's id. It can read and write nothing that doesn't name it, so Cell
  gives that name rights to the app's data, its built code and workerd. Windows programs and libraries are open to all of them.
- **The network by capability:** `internetClient` for an app that reaches the internet, `privateNetworkClientServer` for
  one that may reach the house, and none for the rest. That tells the house from the internet, which macOS can't.
- **This computer's own ports are shut** to an AppContainer. Opening them (`CheckNetIsolation LoopbackExempt`) needs an administrator and
  opens all of them. So workerd has to get its listening socket from Cell, and single addresses on this computer have to
  go through a pipe that Cell answers. That's the part to try first, since workerd has to be able to take both.
- **A job object** ends everything with the app, and forbids new processes. Process mitigations can't all be on: V8 makes code
  while it runs, so "arbitrary code guard" has to stay off.
- **The same trial** at each start, and the same words when it fails.
