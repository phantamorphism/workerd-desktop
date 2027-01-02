//! What a new app starts as: one worker, one Durable Object, one window.

use std::fs;
use std::path::{Path, PathBuf};

const WORKER: &str = r#"import { DurableObject } from "cloudflare:workers";

export class Counter extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS clicks (at INTEGER NOT NULL)");
  }
  count() {
    return this.ctx.storage.sql.exec("SELECT count(*) AS n FROM clicks").one().n;
  }
  click() {
    this.ctx.storage.sql.exec("INSERT INTO clicks VALUES (?)", Date.now());
    return this.count();
  }
}

const page = (n) => `<!doctype html>
<meta charset="utf-8">
<style>:root { color-scheme: light dark; font: 16px system-ui } body { margin: 3rem; text-align: center }</style>
<p>Clicked <b>${n}</b> times, and still counted after a restart.</p>
<form method="post"><button autofocus>Click</button></form>`;

export default {
  async fetch(req, env) {
    const counter = env.COUNTER.get(env.COUNTER.idFromName("main"));
    if (req.method === "POST") {
      console.log("clicks:", await counter.click());
      return Response.redirect(req.url, 303);
    }
    return new Response(page(await counter.count()), { headers: { "content-type": "text/html; charset=utf-8" } });
  },
};
"#;

/// With this there, `npm install <package>` adds one to the app, and not to some project above its folder.
const PACKAGES: &str = "{\n  \"private\": true,\n  \"type\": \"module\",\n  \"dependencies\": {}\n}\n";

/// Writes a new app into a new folder in `parent`, and gives back the folder.
pub fn write(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let slug: Vec<_> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).map(str::to_ascii_lowercase).collect();
    let slug = slug.join("-");
    if slug.is_empty() {
        return Err("give the app a name with letters or digits in it".into());
    }
    let dir = parent.join(&slug);
    let io = |e: std::io::Error| format!("{}: {e}", dir.display());
    fs::create_dir_all(parent).map_err(io)?;
    // Never into a folder that's there: it may be someone's work.
    fs::create_dir(&dir).map_err(io)?;
    fs::create_dir(dir.join("src")).map_err(io)?;
    let config = format!(
        r#"{{
  "id": "local.{slug}",
  "name": {name},
  "compatibilityDate": "2026-12-01",
  "workers": {{
    "web": {{
      "main": "src/web.js",
      "objects": {{ "Counter": {{}} }},
      "bindings": {{ "COUNTER": {{ "object": "Counter" }} }}
    }}
  }},
  "windows": {{
    "main": {{ "title": {name}, "width": 520, "height": 360 }}
  }}
}}
"#,
        name = serde_json::to_string(name).map_err(|e| e.to_string())?
    );
    fs::write(dir.join("app.json"), config).map_err(io)?;
    fs::write(dir.join("package.json"), PACKAGES).map_err(io)?;
    fs::write(dir.join("src/web.js"), WORKER).map_err(io)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_new_app_is_valid_and_never_overwrites() {
        let parent = std::env::temp_dir().join(format!("wdt-template-{}", std::process::id()));
        let dir = super::write(&parent, " My \"first\" App ").unwrap();
        let app = cell_host::App::load(&dir).unwrap();
        assert_eq!((app.id.as_str(), app.name.as_str()), ("local.my-first-app", "My \"first\" App"));
        assert!(super::write(&parent, "my first app").is_err());
        assert!(super::write(&parent, "../..").is_err());
        std::fs::remove_dir_all(parent).unwrap();
    }
}
