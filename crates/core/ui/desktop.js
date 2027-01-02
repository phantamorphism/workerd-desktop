// How the page reaches Cell in the desktop window: through that window's own program.

/** What the window does itself. Everything else goes on to the core. */
const OWN = new Set(["stop", "forget", "move_storage", "windows", "open_window", "show_window", "picture", "place_window", "who_asks", "answer_microphone", "pick", "reveal", "browse", "visit"]);

export function connect() {
  const { core, event } = window.__TAURI__;
  const invoke = (command, args = {}) => OWN.has(command) ? core.invoke(command, args) : core.invoke("core", { command, args });
  return { invoke, listen: event.listen };
}
