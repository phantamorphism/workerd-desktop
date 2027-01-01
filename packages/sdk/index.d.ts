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
