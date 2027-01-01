# How Cell could update itself: trials

Nothing in Cell uses these. They answer questions for a design. All of them ran on Linux, without a window, and
not on a Mac.

- **`trial.mjs`** shows what a running core does today when a program of another build comes along, and then tries
  the proposal: each version in a folder of its own, a copy of the data, and a switch that the old version makes and
  can undo. Give it a second `cell-core`, whose `Hello` has one more required field, to see that case as well.
- **`clone.mjs`** tries the rule for when a button may move a clone forward.
- **`storage.mjs`** stores data with one version of workerd, uses it with another, and goes back.

```sh
npm ci && cargo build -p cell-core
node trials/update/trial.mjs
node trials/update/clone.mjs
node trials/update/storage.mjs        # downloads five versions of workerd to a temporary folder
```
