# Versions

How projects that build on each other get new versions of each other, without a registry. A version is a tag in the
project's own repository: `v0.3.1` is the code whose `package.json` says `0.3.1`. Cell reads the same number for itself
and for the apps it installs from Git, so a library, an app and Cell itself all say "there is a new version" the same way.

**Using a project** is a line with its version in `package.json`:

```json
"@phantamorphism/palette": "github:phantamorphism/palette#v0.3.1"
```

`.npmrc` needs the line `allow-git=root`, because npm 12 no longer takes anything from Git by itself. To move to another
version by hand, name it: `npm install --allow-git=all "<name>@github:<owner>/<repo>#v<version>"`. Changing the line in
`package.json` isn't enough, since npm then keeps the commit that its lock file has.

A project that gets another one by itself, and not with npm, says which version in `"follows"` at the top of its
`package.json`, in the same form, and reads it from there:

```json
"follows": { "artifacts": "github:phantamorphism/artifacts#v0.3.0" }
```

**Making versions** is one file, `.github/workflows/versions.yml`:

```yaml
name: versions
on:
  push: { branches: [main] }
  schedule: [{ cron: "17 3 * * *" }]
  workflow_dispatch:
permissions: { contents: write, issues: write }
concurrency: versions
jobs:
  versions:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with: { fetch-depth: 0 }
      - uses: actions/setup-node@v7
        with: { node-version: 24 }
      - uses: phantamorphism/workerd-desktop/.github/actions/versions@main
        with: { test: npm test }
```

- **After a merge** the tests run, the last number goes up by one, and the tag is made. Nobody has to think of it.
- **Once a day** it looks for new versions of the projects this one uses. A small one comes in if the tests pass, and this
  project gets a new version too, so that whatever uses it follows the next day.
- **Something that may ask for changes elsewhere** is for whoever makes it to say, by raising the middle number in
  `package.json` in the same pull request: `0.3.4` becomes `0.4.0`. That one never comes in by itself. Each project that
  uses it gets an issue that says what is new.
- **If somebody merges while the tests run,** what was tested still gets its version, and an update waits for the next day.
- **If the tests fail**, nothing changes, and an issue links to what failed.

The number is in `package.json`. Every `app.json` that had the same number gets the new one too, and Cell reads it there.
A project that says its version in more places, or doesn't use npm, sets `bump` and `install`: see `action.yml`. A private
repository can say `push: { branches: [main], paths: [package.json] }`, so that a day's merges make one version and use fewer
of the minutes that GitHub gives, and a number that somebody raised still gets its tag right away.

GitHub's schedule is no promise: in a new repository a run can come hours late or not at all. Nothing is lost then, and
"Run workflow" under Actions does the same.

From `1.0.0` on, the first number is the one that waits. Tags never move.

`node --test .github/actions/versions/*.test.mjs` tests it.
