//! The settings that apps name in `app.json`, as someone filled them in on this computer.

use cell_host::config::Sort;
use cell_host::{App, settings};
use serde::Serialize;
use serde_json::Value;

use crate::apps::plain;
use crate::{Answer, Core};

/// A setting of an app, and what it has for it now.
#[derive(Serialize)]
pub struct Shown {
    name: String,
    about: String,
    kind: Sort,
    /// What someone filled in, if it's of that kind still, and what the app itself says.
    filled: Option<Value>,
    default: Option<Value>,
}

impl Core {
    pub(crate) fn filled(&self, id: &str) -> Answer<Vec<Shown>> {
        let app = App::load(&self.registry.find(id)?.dir)?;
        let all = settings::read(&self.host().state_dir(id))?;
        Ok(app.settings.iter().map(|(name, s)| Shown { name: name.clone(), about: plain(s.about.trim()), kind: s.kind(), filled: all.get(name).filter(|v| s.fits(v)).cloned(), default: s.default.clone() }).collect())
    }

    /// With nothing, the app has its own default again. Either counts from its next start.
    pub(crate) fn fill_in(&self, id: &str, name: &str, value: Option<Value>) -> Answer<()> {
        let app = App::load(&self.registry.find(id)?.dir)?;
        let asked = app.settings.get(name).ok_or_else(|| format!("{} has no setting {name}", plain(&app.name)))?;
        if value.as_ref().is_some_and(|v| !asked.fits(v)) {
            return Err(format!("{name} isn't of that kind"));
        }
        settings::set(&self.host().state_dir(id), name, value)?;
        self.events.tell("apps", ());
        Ok(())
    }
}
