//! How an app shows in Cell, where that isn't what its app.json says: a name, an icon and a group that someone
//! chose here. They're in Cell's list of apps, so the app's folder stays as it is, and a Git checkout with it.

use std::fs;
use std::path::PathBuf;

use cell_host::App;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::apps::Entry;
use crate::clones::now;
use crate::market::is_png;
use crate::{Answer, Core, replace};

/// The page makes icons small before it sends them.
const LARGEST: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Display {
    /// What app.json calls it, while the list has a name that someone chose.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instead_of: Option<String>,
    /// What it's under in the sidebar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// When someone chose its icon, which tells this one from the one before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<i64>,
    /// What another version of Cell says here.
    #[serde(flatten)]
    pub others: Map<String, Value>,
}

impl Display {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    /// What can't be read here mustn't take the app out of the list.
    pub fn known<'de, D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(serde_json::from_value(Value::deserialize(from)?).unwrap_or_default())
    }
}

impl Entry {
    /// Takes the name in app.json, which shows unless someone chose another.
    pub fn named(&mut self, name: String) {
        *self.display.instead_of.as_mut().unwrap_or(&mut self.name) = name;
    }

    /// Gives it a name of someone's choice, or with none the one in app.json.
    fn rename(&mut self, name: Option<String>) {
        let own = self.display.instead_of.take().unwrap_or_else(|| self.name.clone());
        match name.filter(|n| *n != own) {
            Some(name) => (self.name, self.display.instead_of) = (name, Some(own)),
            None => self.name = own,
        }
    }

    /// The app as its file says it now, under the name that it has here.
    pub fn app(&self) -> Answer<App> {
        let mut app = App::load(&self.dir)?;
        if self.display.instead_of.is_some() {
            app.name = self.name.clone();
        }
        Ok(app)
    }
}

/// One line of text, without what nobody sees. Nothing when that leaves nothing.
fn line(text: &str, most: usize) -> Option<String> {
    let words: Vec<_> = text.split_whitespace().collect();
    Some(words.join(" ").chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim_end().to_owned()).filter(|t| !t.is_empty())
}

impl Core {
    fn icon_file(&self, id: &str) -> PathBuf {
        self.data.join("icons").join(format!("{id}.png"))
    }

    /// What's None stays as it is, and an empty text goes back to what the app says.
    pub fn set_display(&self, id: &str, name: Option<&str>, group: Option<&str>) -> Answer<()> {
        let entry = self.registry.find(id)?;
        let own = name.and_then(|_| App::load(&entry.dir).ok()).map(|a| a.name);
        self.registry.edit(id, |e| {
            if let Some(name) = name {
                // Someone may have edited the file since.
                if let Some(own) = own.clone() {
                    e.named(own);
                }
                e.rename(line(name, 80));
            }
            if let Some(group) = group {
                e.display.group = line(group, 40);
            }
        })?;
        self.events.tell("apps", ());
        Ok(())
    }

    /// Gives an app this PNG for its icon, or with none the one that it has itself.
    pub fn set_icon(&self, id: &str, picture: Option<&[u8]>) -> Answer<()> {
        let (before, file) = (self.registry.find(id)?.display.icon, self.icon_file(id));
        if let Some(bytes) = picture {
            if !is_png(bytes) || bytes.len() > LARGEST {
                return Err("an icon has to be a PNG under 4 MB".into());
            }
            fs::create_dir_all(self.data.join("icons")).map_err(|e| format!("{}: {e}", self.data.display()))?;
            replace(&file, bytes)?;
        }
        let at = picture.map(|_| now().max(before.unwrap_or(0) + 1));
        self.registry.edit(id, |e| e.display.icon = at)?;
        if picture.is_none() {
            self.drop_icon(id);
        }
        self.events.tell("apps", ());
        Ok(())
    }

    /// The icon that someone chose.
    pub fn chosen_icon(&self, id: &str) -> Answer<Vec<u8>> {
        let file = self.icon_file(&self.registry.find(id)?.id);
        fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// For one that left the list, or has its own icon again.
    pub fn drop_icon(&self, id: &str) {
        let _ = fs::remove_file(self.icon_file(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(json: Value) -> Entry {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_chosen_name_stays_over_the_one_in_the_file() {
        let mut e = entry(serde_json::json!({ "dir": "/a", "id": "a.one", "name": "One", "on": true }));
        let plain = serde_json::to_value(&e).unwrap();
        assert!(plain.get("display").is_none());

        e.rename(Some("Mine".into()));
        e.named("Two".into());
        assert_eq!((e.name.as_str(), e.display.instead_of.as_deref()), ("Mine", Some("Two")));
        let mut again = entry(serde_json::to_value(&e).unwrap());
        assert_eq!(again.display, e.display);
        again.rename(None);
        assert_eq!((again.name.as_str(), again.display.is_usual()), ("Two", true));

        // The app's own name isn't a choice, so it goes on following the file.
        e.rename(Some("Two".into()));
        e.named("Three".into());
        assert_eq!((e.name.as_str(), e.display.is_usual()), ("Three", true));
    }

    #[test]
    fn another_versions_display_never_costs_the_app() {
        let odd = entry(serde_json::json!({ "dir": "/a", "id": "a.one", "name": "One", "on": true, "display": { "group": ["later"] } }));
        assert!(odd.display.is_usual());
        let later = entry(serde_json::json!({ "dir": "/a", "id": "a.one", "name": "One", "on": true, "display": { "group": "Work", "color": "red" } }));
        assert_eq!(serde_json::to_value(&later).unwrap()["display"], serde_json::json!({ "group": "Work", "color": "red" }));
    }

    #[test]
    fn what_someone_types_is_one_short_line() {
        assert_eq!(line("  My \n notes\u{7} ", 80).as_deref(), Some("My notes"));
        assert_eq!(line("abcdef", 3).as_deref(), Some("abc"));
        assert_eq!(line(" \n ", 80), None);
    }
}
