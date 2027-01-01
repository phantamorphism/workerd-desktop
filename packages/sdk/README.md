# Cell

Runs apps made of [Workers and Durable Objects](https://github.com/cloudflare/workerd) as desktop
apps, on workerd and the system's own webview. An app is a folder with an `app.json`.

```sh
npx @phantamorphism/cell .                # the app in this folder, in the manager
npx @phantamorphism/cell hello.ts         # one worker, with no app.json
npx @phantamorphism/cell . --standalone   # by itself, without the manager
npx @phantamorphism/cell . --headless     # with no window, for a browser
```

It needs Node 22+ and macOS 13.5+, or Linux with WebKitGTK 4.1 (`libwebkit2gtk-4.1-0` on Debian and
Ubuntu) and a running keychain, such as GNOME Keyring.

The package also has the types that workers import, such as `Windows`. How to write an app is in
[the repo](https://github.com/phantamorphism/workerd-desktop).
