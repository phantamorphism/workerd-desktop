/** What a window opens with. Anything left out comes from app.json, if the window is listed there. */
export interface WindowOptions {
  /** Where in this app it starts, like `/settings`. */
  path?: string;
  title?: string;
  width?: number;
  height?: number;
}

export interface OpenWindow {
  name: string;
  title: string;
  focused: boolean;
}

/**
 * This app's own windows, from a binding of the kind `{ "windows": true }`.
 *
 * On Cloudflare there are no windows. The same calls answer `false` there, and `list()` is empty, so
 * code that has a fallback runs in both places.
 */
export interface Windows {
  /** Opens a window, or brings it to the front if it's open. */
  open(name: string, options?: WindowOptions): Promise<boolean>;
  /** Closes a window. False if it wasn't open. */
  close(name: string): Promise<boolean>;
  /** Brings a window to the front. False if it isn't open. */
  focus(name: string): Promise<boolean>;
  setTitle(name: string, title: string): Promise<boolean>;
  list(): Promise<OpenWindow[]>;
}

/** A piece of work that Cell waits for. */
export interface Work extends Disposable {
  /** Changes what it's called, for whoever waits. */
  say(what: string): Promise<void>;
  /** It's done. That happens by itself when the request or the object that holds this is gone. */
  end(): Promise<void>;
}

/**
 * What this app is in the middle of, from a binding of the kind `{ "busy": true }`. Cell waits for it before it stops
 * the app, for an hour at most, and whoever stops it can choose not to wait.
 *
 * On Cloudflare nobody asks: `start()` gives a piece of work that nothing waits for.
 */
export interface Busy {
  /** Starts a piece of work, called what people see. `null` when Cell is waiting to stop the app: don't begin then. */
  start(what: string): Promise<Work | null>;
  /** Whether Cell is waiting to stop the app, for one that wants to leave something for later. */
  stopping(): Promise<boolean>;
}

/** How a run of a job is. The times are in milliseconds since 1970. */
export interface JobStatus {
  id: string;
  status: "preparing" | "queued" | "running" | "complete" | "errored" | "terminated";
  /** What the program last printed on stderr after `progress: `. */
  progress?: string;
  /** What it printed on stdout, once it's over: the first megabyte. */
  output?: string;
  /** Why it failed. The name is `Failed`, `Timeout`, `Memory`, `NotStarted` or `Interrupted`. */
  error?: { name: string; message: string };
  exitCode?: number;
  created: number;
  started?: number;
  ended?: number;
}

/** One run of a job. It's kept on disk, so another request can `get()` it by its id. */
export interface JobRun {
  readonly id: string;
  status(): Promise<JobStatus>;
  /** The same, once it's over. */
  wait(): Promise<JobStatus>;
  terminate(): Promise<void>;
  /** Runs it once more, in the folder as it is. */
  restart(): Promise<void>;
  /** Takes it and its files away. Those that are over go by themselves after `keepDays`. */
  delete(): Promise<void>;
  /** Every file in its folder, those that went in included. */
  files(): Promise<{ name: string; size: number }[]>;
  /** One of them, or null. */
  file(name: string): Promise<Response | null>;
}

/**
 * A native program that runs once for each call, from a binding of the kind `{ "job": "<name>" }`. The calls are those
 * of a Cloudflare Workflow. Native programs don't run on Cloudflare, and both of these throw there.
 */
export interface Job {
  create(options?: {
    /** Your own name for the run. Creating a second one with it fails. */
    id?: string;
    /** What the program reads from stdin, as JSON. */
    params?: unknown;
    /** These come after the ones in app.json. No shell reads them. */
    args?: (string | number)[];
    /** What's in the folder that it starts in, by name. A stream goes to disk as it comes. */
    files?: Record<string, BodyInit>;
  }): Promise<JobRun>;
  get(id: string): Promise<JobRun>;
}

/** Something in a folder. */
export interface FolderEntry {
  name: string;
  /** A `link` isn't followed, so nothing can be read through it. `other` is a pipe, a device and the like. */
  kind: "file" | "folder" | "link" | "other";
  /** In bytes, for a file. */
  size?: number;
  /** In milliseconds since 1970. */
  modified: number;
  /** For a file: another one once it has changed. */
  etag?: string;
}

/**
 * A folder that someone chose for this app, from a binding of the kind `{ "folder": "<name>" }`.
 *
 * Until they choose one `info()` answers `null`, and the other calls throw. That can change at any time, both ways. On
 * Cloudflare there are no such folders, and it's always like that.
 *
 * A path has the names in the folder with a `/` between them, like `2026/cat.jpg`, and `""` is the folder itself. One
 * with `.`, `..` or an empty name in it is refused. Names are as they are on the disk, so nothing in them is decoded.
 */
export interface Folder {
  /**
   * The folder's own name, whether this app may write in it now, and whether it's there: a disk may have been taken
   * out. Where it is on the computer isn't told.
   */
  info(): Promise<{ name: string; write: boolean; available: boolean } | null>;
  /** What's right in a folder, by name: 1000 at a time, or `limit`. `null` if there is no such folder. */
  list(path?: string, options?: { limit?: number; cursor?: string }): Promise<{ entries: FolderEntry[]; cursor: string | null } | null>;
  stat(path: string): Promise<FolderEntry | null>;
  /**
   * A file, or `null`. With `range`, as in a request's headers, it may be a part of it with status 206. Its type is
   * always `application/octet-stream`: whether a page may show it as something else is up to this app.
   */
  read(path: string, options?: { range?: string | Headers }): Promise<Response | null>;
  /** Writes a whole file, and the folders on the way to it. Others see all of it or what was there before. */
  write(path: string, body: BodyInit | null): Promise<FolderEntry>;
  /** Deletes a file for good, or a folder with nothing in it. False if there was none. */
  delete(path: string): Promise<boolean>;
}

/** A notification. All of it is small, so that it could also go to a phone. */
export interface Notification {
  /** Names it. Another one with the same id takes its place. */
  id?: string;
  title: string;
  body?: string;
  /** Three at most. Pressing one does only what `pressed()` makes of it, and opens no window. */
  buttons?: { id: string; label: string }[];
  /** The window that comes to the front when someone presses the notification. Without one, it's the first that opens with the app. */
  window?: string;
  /** Where that window starts if it isn't open yet, like `/timers/7`. */
  path?: string;
  /** What `pressed()` gets with it, as JSON: 2000 bytes at most. */
  data?: unknown;
  /** Without a sound. */
  silent?: boolean;
}

/**
 * Notifications, from a binding of the kind `{ "notifications": true }`. They show whether or not a window of Cell is
 * open. On Cloudflare there are none, and `show()` answers `false`.
 */
export interface Notifications {
  /**
   * Shows one. False if nobody could see it, such as on a computer with no screen, or after someone turned them off. An
   * app can show 20 in a minute. The first one can wait until someone has told their system that Cell may show them.
   */
  show(notification: Notification): Promise<boolean>;
  /** Takes one away again. False if it's over already. */
  remove(id: string): Promise<boolean>;
}

/** What a file dialog lets someone choose: `{ name: "Pictures", extensions: ["png", "jpg"] }`. */
export interface FileType {
  name: string;
  extensions: string[];
}

/** A file that someone picked. The app knows its name and not where it is, and has it until the app stops. */
export interface PickedFile {
  /** To get it again in another request, with `get()`. */
  readonly id: string;
  readonly name: string;
  stat(): Promise<FolderEntry | null>;
  /** All of it, or the part that `range` asks for. `null` if the file is gone. */
  read(options?: { range?: string | Headers }): Promise<Response | null>;
  /** Writes the whole file, as often as it takes. Only for one from `save()`. */
  write(body: BodyInit | null): Promise<FolderEntry>;
}

/**
 * The system's own dialogs for files, from a binding of the kind `{ "dialogs": true }`. They need Cell's window, or the
 * app's own when it runs by itself. In a browser and on Cloudflare there are none: a page can use `<input type="file">`
 * and a link with `download` there, which also work in a window.
 */
export interface Dialogs {
  /** Whether one can show now. */
  available(): Promise<boolean>;
  /** Waits until someone has picked files to read. None if they didn't, or there's no dialog. */
  open(options?: { title?: string; types?: FileType[]; multiple?: boolean }): Promise<PickedFile[]>;
  /** Waits until someone has said where to save a file. `null` if they didn't, or there's no dialog. Then write it. */
  save(options?: { title?: string; name?: string; types?: FileType[] }): Promise<PickedFile | null>;
  get(file: { id: string; name: string }): PickedFile;
}

export interface MenuChoice {
  /** What `pressed()` gets when someone chooses it. */
  id: string;
  label: string;
  /** The keys that do the same, like `CmdOrCtrl+Shift+E`. */
  key?: string;
  /** With a tick or without. The app changes it. */
  checked?: boolean;
  enabled?: boolean;
}
/** `"-"` is a line between two items. */
export type MenuItem = MenuChoice | Menu | "-";
/** One of the menus in the menu bar, or a menu in another one. */
export interface Menu {
  label: string;
  items: MenuItem[];
}
export interface Tray {
  /** A PNG in the app's folder. */
  icon?: string;
  /** A few words beside the icon, where there's room for that. */
  title?: string;
  items?: MenuItem[];
}

/**
 * Changes this app's own menus and its icon in the menu bar or tray while it runs, from a binding of the kind
 * `{ "menus": true }`. What they are when the app starts is in `menu` and `tray` in app.json, and for an app that never
 * changes them that's enough. On Cloudflare there are none, and both answer `false`.
 */
export interface Menus {
  /** All of them anew. `null` brings back those in app.json. */
  setMenu(menus: Menu[] | null): Promise<boolean>;
  /** `null` takes the icon away. An app can only have one if its app.json has a `tray`. */
  setTray(tray: Tray | null): Promise<boolean>;
}

/** Something that someone pressed outside of the app's pages. */
export type Press =
  | { on: "notification"; id: string; /** Without one, it was the notification itself. */ button?: string; data?: any }
  | { on: "menu"; id: string; /** The app's window that was in front. */ window: string | null }
  | { on: "tray"; id: string };

/** What the worker that answers the app's windows has beside `fetch()` to hear of that. */
export interface PressHandler<Env = unknown> {
  pressed(press: Press, env: Env, ctx: ExecutionContext): void | Promise<void>;
}

/** Something an extension adds to this app. */
export interface Extension {
  /** Names it in `call`. */
  key: string;
  /** The extension's id and name, from its app.json. */
  id: string;
  name: string;
  /** Whatever the extension says about it in app.json. Its shape is up to this app. */
  info: unknown;
}

/**
 * What extensions add at one point of this app, from a binding of the kind `{ "extensions": "<point>" }`.
 * Extensions come and go while the app runs, so ask again rather than keep the list. On Cloudflare it is empty.
 */
export interface Extensions {
  /** The ones that are running. */
  list(): Promise<Extension[]>;
  /**
   * Sends a request to one. Answers 503 if it isn't running any more. With a `signal` in `init`, such as
   * `AbortSignal.timeout(5000)`, the call ends when that says so, and so does the request at the other side.
   */
  call(key: string, input: RequestInfo | URL, init?: RequestInit): Promise<Response>;
}
