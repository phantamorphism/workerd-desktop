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
