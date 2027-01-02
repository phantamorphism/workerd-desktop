//! `app.json`: what an app is made of.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::connections;
use crate::cron::Cron;
pub use crate::reach::{Address, Kept, Network, Secret};
use crate::packages;
use crate::sites::Site;
use crate::versions::Version;

pub const FILE: &str = "app.json";
/// The version of this Cell.
pub const THIS: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct App {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Names the app's data and secrets, so it never changes once people use the app.
    pub id: String,
    pub name: String,
    /// What it does, in a sentence. The marketplace shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// For a published app, like 1.2.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The oldest Cell that this runs on, like 0.1.14. An older one says that it needs that version, and neither installs
    /// this nor updates to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    /// For the marketplace and a published app: a square PNG, 1024 pixels wide or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// What makes the app ready to run after it's fetched from Git, such as `npm ci`. Each line is run by `sh` in the
    /// app's folder, once whoever installs it agrees. Without this, Cell has npm get the packages that the workers
    /// import, which runs no script of theirs. Only where scripts or programs of the app may need more, it's `npm ci`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Vec<String>>,
    /// The worker that answers the app's windows. Not needed when there is only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub compatibility_date: String,
    pub workers: BTreeMap<String, Worker>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub windows: BTreeMap<String, Window>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, Service>,
    /// Native programs that run once for each call, such as one that makes a transcript.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub jobs: BTreeMap<String, Job>,
    /// How to get the programs that services and jobs need and that aren't in the app's folder, each with the ways to it.
    /// Cell takes the first that fits the system, shows it, and does nothing before someone agrees. A command starts with
    /// the name, or has `{program:<name>}` where a script wants to know where it is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub programs: BTreeMap<String, Vec<Way>>,
    /// Data that those programs read and that isn't in the app's folder, such as a model. It's got in the same ways,
    /// except with a command. `{file:<name>}` in the command of a service or a job is where it is then.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Vec<Way>>,
    /// Messages that wait on disk until a worker has dealt with them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub queues: BTreeMap<String, Queue>,
    /// Lists of events, for any number of queues to follow.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub topics: BTreeMap<String, Topic>,
    /// Folders of whoever uses the app that it wants to reach. Which ones those are is up to them, and the app gets
    /// nothing until they choose. So this says what each is for, and never where it is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folders: BTreeMap<String, Folder>,
    /// What can differ from one computer to the next and isn't secret, such as the address of a server or how much to do at
    /// once. Whoever uses the app fills these in, and until then each has its default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, ToFill>,
    /// A fixed port. Without one, the app gets a free port and keeps it between runs if it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default)]
    pub access: Access,
    /// Folders of the app, like `/files/`, that answer whoever reaches its port, also without being one of its windows.
    /// Only to read, and the app itself checks who may. A page in a sandboxed frame has no session in a browser, so its
    /// pictures need this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public: Vec<String>,
    /// What others can reach when someone shares this app on the internet: paths, each with all that's below it, like
    /// `/mcp`, and `/` for everything. Without any the app can't be shared. Whoever calls needs a pass either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<Vec<String>>,
    /// Other sites whose pages the app's windows can show in a frame, such as `www.youtube.com`, or `*.example.com` for all
    /// below it. No other site's frame shows there. In a browser every site's does, as on any page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<String>,
    /// The points where extensions can add something to this app.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    /// What extensions of this app can call, and other apps too if it says so: a name for each, and the worker that
    /// answers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub offers: BTreeMap<String, Offer>,
    /// Extensions that come with this app: folders in the app's own, each with an app.json. They're offered when the app
    /// is added, and each is still an extension of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brings: Vec<String>,
    /// Makes this an extension of another app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<Extends>,
    /// Makes this an extension of Cell itself: kinds of binding that any app can choose while this runs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, Kind>,
}

/// A native program that runs once for each call, in a folder of its own.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Job {
    /// The program and its arguments. A run's own arguments come after them, and `{app}` stands for the app's folder.
    pub command: Vec<String>,
    /// How many seconds a run has before it's ended. 3600 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    /// How many megabytes of memory it and what it starts can have before it's ended. Any amount if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<u32>,
    /// How many runs can go on at once. The others wait. 1 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    /// A queue of this app that gets `{ job, id, status }` when a run is over, however it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<String>,
    /// How many days a run and its files are kept after that. 7 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u32>,
}

/// A folder that someone chooses for the app, on the computer that Cell runs on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Folder {
    /// What the app wants it for, in a few words, such as "The pictures to show". Whoever chooses reads this.
    pub about: String,
    /// Whether the app also wants to change and delete what's in it. Otherwise it only reads.
    #[serde(default, skip_serializing_if = "is_no")]
    pub write: bool,
}

/// A setting that someone fills in for the app, on the computer that Cell runs on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ToFill {
    /// What it is, in a few words, such as "The address of your music server". Whoever fills it in reads this.
    pub about: String,
    /// What the worker gets while nobody filled it in. Without one, the name isn't in `env` until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// Text, a number, or a switch that's on or off. Only needed without a default, and text if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Sort>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    Text,
    Number,
    Switch,
}

impl Sort {
    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::String(_) => Some(Self::Text),
            Value::Number(_) => Some(Self::Number),
            Value::Bool(_) => Some(Self::Switch),
            _ => None,
        }
    }

    /// What someone typed, as this kind of value.
    pub fn read(self, text: &str) -> Result<Value, String> {
        match self {
            Self::Text => Ok(text.into()),
            Self::Number => serde_json::from_str(text.trim()).ok().filter(Value::is_number).ok_or_else(|| format!("{text} isn't a number")),
            Self::Switch => match text.trim() {
                "on" | "true" => Ok(true.into()),
                "off" | "false" => Ok(false.into()),
                _ => Err(format!("it's on or off, and not {text}")),
            },
        }
    }
}

impl ToFill {
    pub fn kind(&self) -> Sort {
        self.kind.or_else(|| self.default.as_ref().and_then(Sort::of)).unwrap_or(Sort::Text)
    }

    pub fn fits(&self, value: &Value) -> bool {
        Sort::of(value) == Some(self.kind())
    }
}

/// A queue. Its settings are Cloudflare's, and so is what they are when left out.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Queue {
    /// The worker whose `queue()` gets the messages. Without one they wait here, for example those that another
    /// queue gave up on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer: Option<String>,
    /// Follows a topic: every event in it goes into this queue as well. A topic of this app by its name, or one that
    /// another app shares, like `dev.example.news/found`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Where in the topic it starts, the first time.
    #[serde(default, skip_serializing_if = "Start::is_latest")]
    pub start: Start,
    /// The most messages in one call of `queue()`, up to 100. 10 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_size: Option<u32>,
    /// How many seconds a message waits for others to fill the batch, up to 60. 5 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_timeout: Option<u32>,
    /// How many batches can be out at once, up to 250. 10 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    /// How many times a message is tried again after it failed, up to 100. 3 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u32>,
    /// How many seconds to wait before that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_delay: Option<u32>,
    /// The queue for messages that failed every time. Without one they are dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_letter_queue: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Start {
    /// What's sent from then on.
    #[default]
    Latest,
    /// Everything that the topic still has.
    Earliest,
}

impl Start {
    fn is_latest(&self) -> bool {
        *self == Self::Latest
    }
}

/// A list of events on disk, each with a number.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Topic {
    /// How many days an event is kept, for queues that were off or are new. 7 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u32>,
    /// Lets other apps follow it.
    #[serde(default, skip_serializing_if = "is_no")]
    pub shared: bool,
}

/// A kind of binding that an extension adds to Cell. Every app that gives the same name gets the same thing.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Kind {
    /// What the list of kinds calls it.
    pub name: String,
    /// What it is, in a sentence, for whoever chooses from the list.
    pub about: String,
    pub gives: Gives,
    /// The worker of this extension that answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// In place of a worker, for a kind that gives a bucket: a bucket of this extension that holds them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
}

/// What the worker with the binding sees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Gives {
    /// An R2 bucket. The extension's worker answers for the objects in it, over the HTTP that workerd
    /// describes at `ClusterBucket` in workerd.capnp, at `/<name>/<key>`.
    Bucket,
    /// Something to `fetch()`. The extension's worker gets the request at `/<name>/...`.
    Fetch,
}

/// Something of a kind that an extension adds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Added {
    /// The extension's id and its kind, like `dev.example.store/bucket`.
    pub from: String,
    /// Which one. Apps that give the same name share it.
    pub name: String,
}

impl Added {
    /// The extension's id, and the kind in it.
    pub fn parts(&self) -> (&str, &str) {
        self.from.split_once('/').unwrap_or((&self.from, ""))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, expecting = "expected a bucket's name, or an object with from and name")]
pub enum Bucket {
    /// This app's own, by its name.
    Own(String),
    /// One that an extension keeps, which other apps can use too.
    Added(Added),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, expecting = "expected a worker's name, or an object with worker and shared")]
pub enum Offer {
    /// For extensions of this app alone: the worker that answers.
    Extensions(String),
    Shared(Shared),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Shared {
    /// The worker that answers.
    pub worker: String,
    /// Lets other apps bind to it as well, by this app's id and its name.
    #[serde(default, skip_serializing_if = "is_no")]
    pub shared: bool,
}

impl Offer {
    pub fn worker(&self) -> &str {
        match self {
            Self::Extensions(worker) | Self::Shared(Shared { worker, .. }) => worker,
        }
    }

    pub fn is_shared(&self) -> bool {
        matches!(self, Self::Shared(s) if s.shared)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Extends {
    /// The id of the app that this extends.
    pub app: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adds: Vec<Addition>,
}

/// One thing that an extension adds.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Addition {
    /// The point it's added to, from the other app's `accepts`.
    pub to: String,
    /// The worker of this extension that answers for it.
    pub worker: String,
    /// What the other app wants to know about it, such as a title. That app says what goes here.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub info: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    /// Only the app's own windows.
    #[default]
    Windows,
    /// Anything running on this computer.
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Worker {
    /// The script. A worker with `assets` can do without one: then it only serves those files.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub main: String,
    /// Whether `main` is one file that's ready to run, made by another tool such as Wrangler. Cell then leaves it as it is.
    #[serde(default, skip_serializing_if = "is_no")]
    pub bundled: bool,
    /// A folder of files to serve, such as pages with their scripts, pictures and fonts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<Assets>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compatibility_flags: Vec<String>,
    /// Durable Object classes that this worker exports. Each has its own SQLite storage. One that had another name, moved to
    /// another worker or is gone keeps an entry that says so with `state`, so that its data isn't left behind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub objects: BTreeMap<String, Object>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<String, Binding>,
    #[serde(default)]
    pub network: Network,
    /// When to call this worker's `scheduled()`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<Schedule>,
}

/// What Cloudflare calls a Worker's static assets. A request for one of the files gets it, and the worker gets the rest.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Assets {
    /// The folder, in the app's own.
    pub directory: String,
    /// What a page gets for a path that isn't a file. Without this the worker answers, or a 404 if there's no script.
    #[serde(default, skip_serializing_if = "NotFound::is_none")]
    pub not_found_handling: NotFound,
    /// Which addresses a page has: by default `/about` for `about.html`, and `/docs/` for `docs/index.html`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_handling: Option<HtmlHandling>,
    /// Has the worker answer first, also where there is a file: for everything, or for paths such as `/api/*`.
    #[serde(default, skip_serializing_if = "WorkerFirst::is_no")]
    pub run_worker_first: WorkerFirst,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum NotFound {
    #[default]
    #[serde(rename = "none")]
    None,
    /// `index.html`, for a page that reads its own address.
    #[serde(rename = "single-page-application")]
    Page,
    /// The nearest `404.html`.
    #[serde(rename = "404-page")]
    Missing,
}

impl NotFound {
    fn is_none(&self) -> bool {
        *self == Self::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum HtmlHandling {
    AutoTrailingSlash,
    ForceTrailingSlash,
    DropTrailingSlash,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum WorkerFirst {
    Always(bool),
    For(Vec<String>),
}

impl Default for WorkerFirst {
    fn default() -> Self {
        Self::Always(false)
    }
}

impl WorkerFirst {
    fn is_no(&self) -> bool {
        *self == Self::default()
    }
}

impl Assets {
    /// The same in the words of Cloudflare's own config.
    pub(crate) fn theirs(&self) -> Value {
        let mut all = serde_json::json!({ "not_found_handling": self.not_found_handling });
        if let Some(h) = self.html_handling {
            all["html_handling"] = serde_json::json!(h);
        }
        if !self.run_worker_first.is_no() {
            all["run_worker_first"] = serde_json::json!(self.run_worker_first);
        }
        all
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Schedule {
    /// A cron expression as on Cloudflare: minute, hour, day of the month, month and weekday, in UTC. Weekdays are
    /// 1 to 7 from Sunday, or their names.
    pub cron: String,
    /// What to do once the app is back, when its time came while it was off or the computer slept.
    #[serde(default, skip_serializing_if = "Missed::is_run")]
    pub missed: Missed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Missed {
    /// Run once, for the last of the times that were missed.
    #[default]
    Run,
    /// Wait for the next time.
    Skip,
}

impl Missed {
    fn is_run(&self) -> bool {
        *self == Self::Run
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Object {
    /// What became of a class that the worker doesn't have any more, in Cloudflare's words.
    #[serde(default, skip_serializing_if = "State::is_created")]
    pub state: State,
    /// With `renamed`: the class of this worker that has its data now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,
    /// With `transferred`: the worker of this app that has the class and its data now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transferred_to: Option<String>,
    /// What the stored data is filed under. That's for a worker that got another name: set it to the old
    /// `<worker>.<Class>`, or the class starts empty. For a class with another name there's `state`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_key: Option<String>,
    /// Gives each object of this class a Linux container of its own, as `ctx.container`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// The worker has it. That's so when nothing is said.
    #[default]
    Created,
    /// It's called `renamedTo` now.
    Renamed,
    /// The worker `transferredTo` has it now, by the same name.
    Transferred,
    /// It's gone, and what it stored isn't needed any more. Cell asks before it deletes that, and Cloudflare doesn't.
    Deleted,
}

impl State {
    fn is_created(&self) -> bool {
        *self == Self::Created
    }
}

impl Worker {
    /// The classes that it has, without those that are only named for what became of them.
    pub fn classes(&self) -> impl Iterator<Item = (&String, &Object)> {
        self.objects.iter().filter(|(_, o)| o.state == State::Created)
    }

    /// Those others.
    pub fn former(&self) -> impl Iterator<Item = (&String, &Object)> {
        self.objects.iter().filter(|(_, o)| o.state != State::Created)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Container {
    /// The image that it starts when the code doesn't name one, as Cloudflare's library for containers doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    /// In place of that, several to choose from: by the names they have in `ctx.container.images`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<String, Image>,
    /// How many megabytes of memory each can have on this computer. Any amount if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<u32>,
    /// How many processors each can keep busy on this computer, like 0.5 or 2. All of them if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// How many seconds each has to finish what it's doing when the app stops or is updated. It's told with SIGTERM, and
    /// no new ones start meanwhile. None if left out. Cloudflare gives 15 minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace: Option<u32>,
    /// Lets programs in it mount folders with FUSE, as they always can on Cloudflare. A program that wants to
    /// can get out of its container with that, to all that Docker can reach on this computer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fuse: bool,
    /// What each can reach once the code says `enableInternet`: the public internet, or with `all` this computer and its
    /// local network too. Its worker's own `network` opens nothing for it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub network: Network,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Image {
    /// A Dockerfile in the app's folder.
    pub dockerfile: String,
    /// The folder that it can copy from, in the app's folder. The one that it's in if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

impl Container {
    fn all(&self) -> impl Iterator<Item = (Option<&str>, &Image)> {
        self.image.iter().map(|i| (None, i)).chain(self.images.iter().map(|(name, i)| (Some(name.as_str()), i)))
    }
}

/// A container image that's built for an app, and whose it is.
#[derive(Clone, Copy)]
pub struct ImageOf<'a> {
    /// Nothing for a service's, and then `class` is the service.
    pub worker: &'a str,
    pub class: &'a str,
    /// Nothing for the one that needs no name.
    pub name: Option<&'a str>,
    pub image: &'a Image,
}

impl ImageOf<'_> {
    /// Where in app.json it is.
    pub fn at(&self) -> String {
        if self.worker.is_empty() {
            return format!("{FILE}, services.{}.container.image", self.class);
        }
        let image = self.name.map_or("image".into(), |name| format!("images.{name}"));
        format!("{FILE}, workers.{}.objects.{}.container.{image}", self.worker, self.class)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Binding {
    /// A Durable Object class: `Class`, or `worker.Class` for another worker's.
    Object(String),
    /// Another worker of this app.
    Worker(String),
    /// A native service of this app.
    Service(String),
    /// The key that Cell made for a service of this app, as text. It's another one at each start.
    Key(String),
    /// A bucket for files. A worker sees what an R2 binding gives it.
    Bucket(Bucket),
    /// A job of this app, to run.
    Job(String),
    /// A queue of this app, to send to.
    Queue(String),
    /// A topic of this app, to send to. A worker sees the same as with a queue.
    Topic(String),
    /// One of this app's `folders`, to read and write files in.
    Folder(String),
    /// Something else that an extension of Cell adds, to `fetch()`.
    Added(Added),
    /// A secret, by the name it is stored under.
    Secret(Secret),
    /// One of this app's `settings`: text, a number, or `true` or `false`.
    Setting(String),
    /// An account that someone linked with Cell, `github` or `cloudflare`, once they let this app use it. The worker gets
    /// something that stands in for the key, and Cell puts the key in its place on the way to that service.
    Connection(String),
    /// What another app offers to every app: its id and the offer's name, like `dev.example.news/content`.
    App(String),
    /// One address on this computer or its network, like `http://localhost:8080`, to `fetch()`.
    Local(String),
    /// What extensions add at one of this app's points.
    Extensions(String),
    /// Something that the app this one extends offers it.
    Offered(String),
    /// This app's own windows, to open and control: always `true`.
    Windows(bool),
    /// The files in this worker's own `assets`, to `fetch()`: always `true`.
    Assets(bool),
    /// Cloudflare's Worker Loader, to run code that the app gets while it runs: always `true`.
    Loader(bool),
    /// What this app is in the middle of, for Cell to wait for before it stops the app: always `true`.
    Busy(bool),
    /// A plain value. Text arrives as a string, anything else as parsed JSON.
    Value(Value),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Window {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "root", skip_serializing_if = "is_root")]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Whether it opens with the app.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub open: bool,
}

/// One way to get a program, or a file for one: in the app's own folder, as a download, or with a command.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Way {
    /// The systems that it's for. Without this, it's for all of them.
    #[serde(default, skip_serializing_if = "On::is_any")]
    pub on: On,
    /// Where it is: in the app's folder, or in the archive that `download` names. Of a file for a program that can also
    /// be a folder, and `.` is all of an archive. A download without this isn't an archive, but the thing itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The address of one version of it, such as a .tar.gz from its makers' releases. Cell keeps it in a folder of its
    /// own, and deletes it once no app needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<String>,
    /// The SHA-256 of that download, in hex. Anything else that comes is thrown away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// How many bytes the download has. Someone sees that before they agree to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// About how many bytes an archive takes on the disk once it's unpacked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpacked: Option<u64>,
    /// A command that installs it, such as `brew install ffmpeg`, for `sh` in the app's folder. What it installs stays
    /// when the app goes. It can't ask for a password, and sudo isn't allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, expecting = "name a system, such as mac, mac-arm64, linux-x64 or windows, or a list of them")]
pub enum On {
    #[default]
    Any,
    One(System),
    Some(Vec<System>),
}

impl On {
    fn is_any(&self) -> bool {
        *self == Self::Any
    }

    pub(crate) fn fits(&self, here: &[System]) -> bool {
        match self {
            Self::Any => true,
            Self::One(one) => here.contains(one),
            Self::Some(all) => all.iter().any(|one| here.contains(one)),
        }
    }
}

/// A system, on any chip or on one. Cell doesn't run on Windows yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum System {
    Mac,
    MacArm64,
    MacX64,
    Linux,
    LinuxArm64,
    LinuxX64,
    Windows,
    WindowsArm64,
    WindowsX64,
}

impl System {
    /// This one, without its chip and with it.
    pub const HERE: &[Self] = match (cfg!(target_os = "macos"), cfg!(windows), cfg!(target_arch = "aarch64")) {
        (true, _, true) => &[Self::Mac, Self::MacArm64],
        (true, _, false) => &[Self::Mac, Self::MacX64],
        (_, true, true) => &[Self::Windows, Self::WindowsArm64],
        (_, true, false) => &[Self::Windows, Self::WindowsX64],
        (_, _, true) => &[Self::Linux, Self::LinuxArm64],
        _ => &[Self::Linux, Self::LinuxX64],
    };

    pub(crate) fn called(self) -> &'static str {
        match self {
            Self::Mac => "a Mac",
            Self::MacArm64 => "a Mac with Apple silicon",
            Self::MacX64 => "a Mac with an Intel chip",
            Self::Linux => "Linux",
            Self::LinuxArm64 => "Linux on ARM",
            Self::LinuxX64 => "Linux on x64",
            Self::Windows => "Windows",
            Self::WindowsArm64 => "Windows on ARM",
            Self::WindowsX64 => "Windows on x64",
        }
    }
}

impl Way {
    /// What's wrong with it, and in which field.
    fn wrong(&self, data: bool) -> Option<(&'static str, String)> {
        let said = |field, why: &str| Some((field, why.to_owned()));
        if self.on == On::Some(Vec::new()) {
            return said(".on", "name a system, or leave this out for all of them");
        }
        if self.download.is_some() && self.run.is_some() || (self.download.is_none() && self.run.is_none() && self.file.is_none()) {
            return said("", "give one of file, download and run");
        }
        if data && self.run.is_some() {
            return said(".run", "a command installs a program. Name a file or a download");
        }
        let all = data && self.download.is_some() && self.file.as_deref() == Some(".");
        if !all && self.file.as_ref().is_some_and(|f| f.is_empty() || Path::new(f).components().any(|c| !matches!(c, Component::Normal(_)))) {
            return said(".file", "name a file in the app's folder or in the download, like bin/tool");
        }
        if self.sha256.is_some() != self.download.is_some() {
            return said(".sha256", "a download needs its SHA-256, and nothing else does");
        }
        if self.sha256.as_ref().is_some_and(|s| s.len() != 64 || !s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))) {
            return said(".sha256", "give the 64 digits of a SHA-256, in lower case");
        }
        if self.bytes.is_some() != self.download.is_some() || self.bytes == Some(0) {
            return said(".bytes", "say how many bytes the download has. Nothing else needs it");
        }
        if self.unpacked.is_some() != (self.download.is_some() && self.file.is_some()) {
            return said(".unpacked", "say how many bytes an archive, which is a download with a file in it, takes once it's unpacked. Nothing else needs it");
        }
        // Without encryption only from this computer itself, as a test does.
        if self.download.as_ref().is_some_and(|d| !(d.starts_with("https://") || d.starts_with("http://127.0.0.1:")) || !d.chars().all(|c| c.is_ascii_graphic())) {
            return said(".download", "give an address that starts with https://");
        }
        let run = self.run.as_deref()?;
        if self.file.is_some() {
            return said(".file", "a command's program is looked up by its name");
        }
        // So that what someone reads before they agree is what runs.
        if run.trim().is_empty() || !run.chars().all(|c| c == ' ' || c.is_ascii_graphic()) {
            return said(".run", "give one command on one line, in plain characters");
        }
        let words = run.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)));
        if words.into_iter().any(|w| ["sudo", "doas", "su", "pkexec", "osascript"].contains(&w)) {
            return said(".run", "Cell installs nothing as an administrator, so this can't use sudo or the like");
        }
        None
    }
}

/// Something that runs beside workerd and answers its workers: a native program, or a Linux container.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Service {
    /// The program and its arguments. One that was written for Cell gets the path of its Unix socket at the end, and
    /// says "ready" when that's open.
    ///
    /// Any other server is told where to answer by `{socket}` or `{port}` in an argument, which stand for a path and
    /// for a free port on this computer. `{data}` is a folder of its own in the app's data, and one that's named in
    /// there with a `/` at the end is made first. `{key}` is a new random key at each start, for a binding of the kind
    /// `key` too, and `{app}` is the app's folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// For a server that takes settings from its environment. The same can stand in these.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// In place of a program, a container that Docker or OrbStack runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<Standing>,
    /// The worker that takes its place on Cloudflare, where native programs don't run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudflare: Option<Worker>,
}

impl Service {
    /// Whether it's a server that wasn't written for Cell.
    pub fn is_server(&self) -> bool {
        self.command.iter().chain(self.env.values()).any(|part| part.contains("{socket}") || part.contains("{port}"))
    }
}

/// One container that runs as long as the app, or longer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Standing {
    /// An image by its name, with a tag or a digest, such as `postgres:17`. Or one to build, from a Dockerfile.
    pub image: Source,
    /// What's given to the image's own program, in place of what it gets usually.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// The port in it that a worker's binding to this service reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// What it speaks there. With `tcp` the worker calls `connect()` on the binding, and not `fetch()`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub protocol: Protocol,
    /// Ports that other programs on this computer can use, and nobody else: the one here, and the one in the container.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(with = "BTreeMap<String, u16>")]
    pub ports: BTreeMap<u16, u16>,
    /// Folders in it that stay when it goes, by a name for each. Cell keeps them with the app's data.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub volumes: BTreeMap<String, String>,
    /// Its environment: text, or one of the app's secrets.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, Setting>,
    /// What it can reach. The app's other containers are always there, by the names of their services.
    #[serde(default, skip_serializing_if = "is_default")]
    pub network: Network,
    /// Whether it stays up when the app stops and when Cell quits. The app finds it again at its next start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    /// How many megabytes of memory it can have. Any amount if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<u32>,
    /// How many processors it can keep busy, like 0.5 or 2. All of them if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// How many seconds it has to finish once it's told to stop. 10 if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Source {
    Name(String),
    Build(Image),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    #[default]
    Http,
    Tcp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Setting {
    Text(String),
    Secret(OfSecret),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OfSecret {
    /// The secret's name.
    pub secret: String,
}

impl Standing {
    /// What's wrong with it, and where.
    fn check(&self) -> Result<(), (String, String)> {
        let no = |at: &str, why: &str| Err((at.to_owned(), why.to_owned()));
        if let Source::Name(name) = &self.image {
            let fits = name.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c)) && name.starts_with(|c: char| c.is_ascii_alphanumeric());
            let last = name.rsplit('/').next().unwrap_or_default();
            if !fits || !last.contains([':', '@']) || last.ends_with([':', '@']) {
                return no(".image", "give an image with its tag or digest, like postgres:17");
            }
        }
        if self.port == Some(0) || self.ports.iter().any(|(here, there)| *here == 0 || *there == 0) {
            return no(".ports", "0 isn't a port");
        }
        if let Some(name) = self.volumes.keys().find(|n| !is_name(n)) {
            return no(&format!(".volumes.{name}"), "use letters, digits, - and _ in a volume's name");
        }
        for (name, to) in &self.volumes {
            let parts: Vec<_> = to.split('/').skip(1).collect();
            if !to.starts_with('/') || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") || to.contains(['\0', ',', ':']) {
                return no(&format!(".volumes.{name}"), "give the whole path of a folder in the container, like /data");
            }
            if self.volumes.iter().any(|(other, path)| other != name && format!("{to}/").starts_with(&format!("{path}/"))) {
                return no(&format!(".volumes.{name}"), "another volume has this folder already");
            }
        }
        if let Network::Sites(_) = self.network {
            return no(".network", "a list of sites doesn't hold for a container. Use \"none\", and let a worker fetch for it");
        }
        if let Some(name) = self.env.keys().find(|n| !is_identifier(n)) {
            return no(&format!(".env.{name}"), "use letters, digits and _ in a variable's name");
        }
        if self.memory.is_some_and(|m| m < 6) {
            return no(".memory", "give a number of megabytes, 6 or more");
        }
        if self.cpus.is_some_and(|n| !(0.01..=1024.0).contains(&n)) {
            return no(".cpus", "give a number of processors, like 0.5 or 2");
        }
        if self.grace.is_some_and(|s| s > 60) {
            return no(".grace", "give a number of seconds, at most 60");
        }
        Ok(())
    }

    /// The image as people write it.
    pub fn image(&self) -> String {
        match &self.image {
            Source::Name(name) => name.clone(),
            Source::Build(i) => i.dockerfile.clone(),
        }
    }
}

fn is_default<T: Default + PartialEq>(it: &T) -> bool { *it == T::default() }
fn root() -> String { "/".into() }
fn is_root(s: &String) -> bool { s == "/" }
fn yes() -> bool { true }
fn is_no(b: &bool) -> bool { !*b }
fn is_yes(b: &bool) -> bool { *b }

/// A path inside the app, and not another site's address.
pub fn is_path(s: &str) -> bool {
    s.starts_with('/') && !s.starts_with("//") && !s.starts_with("/\\")
}
/// A folder inside the app that isn't all of it, or the host's own.
fn is_folder(s: &str) -> bool {
    let plain = |p: &str| !p.starts_with('.') && !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~".contains(c));
    s.strip_prefix('/').and_then(|s| s.strip_suffix('/')).is_some_and(|s| s.split('/').all(plain))
}
pub fn is_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
fn is_identifier(s: &str) -> bool {
    !s.starts_with(|c: char| c.is_ascii_digit())
        && !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}
const BUCKET: &str = "use lower-case letters, digits and dashes in a bucket's name, at most 63";
/// What R2 allows in a bucket's name. It's also the name of a folder, so it stays lower-case.
fn is_bucket(s: &str) -> bool {
    s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.is_empty()
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}
pub fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.split('.').all(|p| {
            !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// What an app says about the Cell that it needs, when that's a newer one.
#[derive(Debug, Clone, PartialEq)]
pub struct Needs {
    name: String,
    pub cell: Version,
}

impl Needs {
    /// Reads no more than that, so that it can be said of an app that `this` Cell can't read.
    pub fn of(text: &str, this: &str) -> Option<Self> {
        let app: Value = serde_json::from_str(text).ok()?;
        let cell = Version::parse(app["cell"].as_str()?)?;
        // Nobody has looked at the name yet, and this goes to a terminal too.
        let name = app["name"].as_str().filter(|n| n.len() <= 100 && !n.chars().any(char::is_control)).unwrap_or("This app");
        (Version::parse(this)? < cell).then(|| Self { name: name.to_owned(), cell })
    }
}

impl std::fmt::Display for Needs {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} needs Cell {} or later, and this is {THIS}. Update Cell first.", self.name, self.cell)
    }
}

impl App {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let file = dir.join(FILE);
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        // Before anything else, since what else is in there may be new too.
        if let Some(needs) = Needs::of(text, THIS) {
            return Err(needs.to_string());
        }
        let mut input = serde_json::Deserializer::from_str(text);
        let app: Self = serde_path_to_error::deserialize(&mut input).map_err(|e| {
            let (at, mut why) = (e.path().to_string(), e.inner().to_string());
            // It could be what limits the app or asks for something, so it's never passed over.
            if why.starts_with("unknown ") {
                let (said, known) = why.split_once(", expected ").map_or((&*why, ""), |(said, known)| (said, known));
                // All the fields that there are would bury what's wrong.
                let known = if said.starts_with("unknown variant") && !known.is_empty() { format!(", expected {known}") } else { String::new() };
                why = format!("{said}{known}. Cell {THIS} doesn't know it. It may be a typing mistake, or something that a newer Cell knows.");
            }
            if at == "." { format!("{FILE}: {why}") } else { format!("{FILE}, {at}: {why}") }
        })?;
        input.end().map_err(|e| format!("{FILE}: {e}"))?;
        app.check().map_err(|(at, why)| format!("{FILE}, {at}: {why}"))?;
        Ok(app)
    }

    /// Whether someone with a pass can reach this path from the internet.
    pub fn is_outside(&self, path: &str) -> bool {
        let below = |all: &String| path.strip_prefix(all.as_str()).is_some_and(|rest| all.ends_with('/') || rest.is_empty() || rest.starts_with('/'));
        self.outside.as_ref().is_some_and(|paths| paths.iter().any(below))
    }

    /// What to run in `dir`, the app's folder, after it was fetched from Git.
    pub fn build_steps(&self, dir: &Path) -> Vec<String> {
        let usual = || if dir.join("package-lock.json").is_file() && !packages::quiet(self, dir) { vec!["npm ci".to_owned()] } else { Vec::new() };
        self.build.clone().unwrap_or_else(usual)
    }

    /// The worker that answers the app's windows.
    pub fn entry(&self) -> &str {
        self.entry.as_ref().or_else(|| self.workers.keys().next()).map_or("", String::as_str)
    }

    pub fn uses_windows(&self) -> bool {
        self.workers.values().any(|w| w.bindings.values().any(|b| matches!(b, Binding::Windows(_))))
    }

    /// Whether it says what it's in the middle of.
    pub fn says_busy(&self) -> bool {
        self.bound().any(|b| matches!(b, Binding::Busy(_)))
    }

    /// Whether a worker gets Node's modules.
    pub(crate) fn has_node(&self, w: &Worker) -> bool {
        let says = |flag: &str| w.compatibility_flags.iter().any(|f| f == flag);
        // workerd has them without a flag from this date on.
        says("nodejs_compat") || says("nodejs_compat_v2") || (self.compatibility_date.as_str() >= "2026-08-04" && !says("no_nodejs_compat"))
    }

    /// Whether it can run code that isn't in its folder.
    pub fn loads_code(&self) -> bool {
        self.bound().any(|b| matches!(b, Binding::Loader(_)))
    }

    fn bound(&self) -> impl Iterator<Item = &Binding> {
        self.workers.values().flat_map(|w| w.bindings.values())
    }

    /// Its own buckets: those that its workers use, and those behind the kinds that it adds.
    pub fn buckets(&self) -> Vec<&str> {
        let used = self.bound().filter_map(|b| if let Binding::Bucket(Bucket::Own(n)) = b { Some(n.as_str()) } else { None });
        let mut all: Vec<_> = used.chain(self.kinds.values().filter_map(|k| k.bucket.as_deref())).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// What its workers use of the kinds that extensions add to Cell, and what they get.
    pub fn added(&self) -> Vec<(&Added, Gives)> {
        let mut all: Vec<_> = self
            .bound()
            .filter_map(|b| match b {
                Binding::Bucket(Bucket::Added(a)) => Some((a, Gives::Bucket)),
                Binding::Added(a) => Some((a, Gives::Fetch)),
                _ => None,
            })
            .collect();
        all.sort_unstable_by_key(|(a, gives)| (*a, *gives == Gives::Fetch));
        all.dedup();
        all
    }

    /// The points whose extensions a worker asks for.
    pub fn points(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::Extensions(p) = b { Some(p.as_str()) } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// What this extension calls of the app it extends.
    pub fn uses(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::Offered(n) = b { Some(n.as_str()) } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The commands of the native programs that it runs. Those can do anything that its user can.
    pub fn commands(&self) -> Vec<&[String]> {
        self.services.values().map(|s| s.command.as_slice()).filter(|c| !c.is_empty()).chain(self.jobs.values().map(|j| j.command.as_slice())).collect()
    }

    /// Whether any worker has Durable Objects.
    pub fn has_objects(&self) -> bool {
        self.workers.values().any(|w| w.classes().next().is_some())
    }

    pub fn has_queues(&self) -> bool {
        !self.queues.is_empty() || !self.topics.is_empty()
    }

    /// The topics of other apps that its queues follow, each as the app's id and the topic's name.
    pub fn follows(&self) -> Vec<(&str, &str)> {
        let mut all: Vec<_> = self.queues.values().filter_map(|q| q.topic.as_ref()?.split_once('/')).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Its topics that other apps can follow.
    pub fn shares(&self) -> impl Iterator<Item = &str> {
        self.topics.iter().filter(|(_, t)| t.shared).map(|(name, _)| name.as_str())
    }

    /// Whether any worker, or what Cell adds to the app, calls the host.
    pub fn calls_host(&self) -> bool {
        !self.jobs.is_empty() || !self.folders.is_empty() || !self.follows().is_empty() || self.shares().next().is_some() || self.uses_windows() || !self.points().is_empty() || !self.uses().is_empty() || !self.added().is_empty() || !self.asks().is_empty() || !self.connections().is_empty()
    }

    /// The workers that other apps can reach, through the host.
    pub fn callable(&self) -> Vec<&str> {
        let added = self.extends.iter().flat_map(|e| e.adds.iter().map(|a| a.worker.as_str()));
        let kinds = self.kinds.values().filter_map(|k| k.worker.as_deref());
        let mut all: Vec<_> = self.offers.values().map(Offer::worker).chain(added).chain(kinds).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Every class that has containers, with its worker.
    pub fn containers(&self) -> Vec<(&str, &str, &Container)> {
        self.workers.iter().flat_map(|(worker, w)| w.classes().filter_map(move |(class, o)| Some((worker.as_str(), class.as_str(), o.container.as_ref()?)))).collect()
    }

    /// The services that are containers.
    pub fn standing(&self) -> Vec<(&str, &Standing)> {
        self.services.iter().filter_map(|(name, s)| Some((name.as_str(), s.container.as_ref()?))).collect()
    }

    /// Whether it needs Docker for anything.
    pub fn has_containers(&self) -> bool {
        !self.containers().is_empty() || !self.standing().is_empty()
    }

    /// Every image that's built for it.
    pub fn images(&self) -> Vec<ImageOf<'_>> {
        let own = self.containers().into_iter().flat_map(|(worker, class, c)| c.all().map(move |(name, image)| ImageOf { worker, class, name, image }));
        let services = self.standing().into_iter().filter_map(|(class, s)| match &s.image {
            Source::Build(image) => Some(ImageOf { worker: "", class, name: None, image }),
            Source::Name(_) => None,
        });
        own.chain(services).collect()
    }

    /// The workers that the host calls by a handler of theirs other than `fetch()`.
    pub fn handlers(&self) -> Vec<&str> {
        let consumes = |name: &String| self.queues.values().any(|q| q.consumer.as_ref() == Some(name));
        self.workers.iter().filter(|(name, w)| !w.schedules.is_empty() || consumes(name)).map(|(name, _)| name.as_str()).collect()
    }

    /// The names of the secrets that its workers ask for.
    pub fn worker_secrets(&self) -> Vec<String> {
        let all = self.workers.values().flat_map(|w| w.bindings.values());
        all.filter_map(|b| match b { Binding::Secret(s) => Some(s.name().to_owned()), _ => None }).collect()
    }

    /// The names of every secret that a worker or a container asks for.
    pub fn secrets(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .worker_secrets()
            .into_iter()
            .chain(self.standing().into_iter().flat_map(|(_, s)| s.env.values()).filter_map(|v| match v {
                Setting::Secret(s) => Some(s.secret.clone()),
                Setting::Text(_) => None,
            }))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The secrets that only some sites get, and of each who asks for it.
    pub fn kept(&self) -> Vec<(&str, &Kept)> {
        self.workers.iter().flat_map(|(name, w)| w.bindings.values().filter_map(move |b| if let Binding::Secret(Secret::Kept(k)) = b { Some((name.as_str(), k)) } else { None })).collect()
    }

    /// The secrets that a worker sees and could hand on to something else in this app that isn't held to their sites, as
    /// its pages aren't.
    pub fn loose(&self) -> Vec<&str> {
        let wide = |n: &Network| matches!(n, Network::Public | Network::All);
        let free = |but: &str| !self.windows.is_empty() || !self.commands().is_empty() || self.standing().iter().any(|(_, s)| wide(&s.network)) || self.workers.iter().any(|(name, w)| name != but && wide(&w.network));
        let mut all: Vec<_> = self.kept().into_iter().filter(|(worker, k)| k.seen && free(worker)).map(|(_, k)| k.name.as_str()).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The services at which it wants to use someone's account.
    pub fn connections(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::Connection(to) = b { Some(to.as_str()) } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// What it asks of other apps, each as the app's id and what that one offers.
    pub fn asks(&self) -> Vec<(&str, &str)> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::App(to) = b { to.split_once('/') } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// What it offers to every app.
    pub fn open_offers(&self) -> impl Iterator<Item = &str> {
        self.offers.iter().filter(|(_, o)| o.is_shared()).map(|(name, _)| name.as_str())
    }

    /// The single addresses in the house that it can reach.
    pub fn addresses(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::Local(at) = b { Some(at.as_str()) } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Has it use other addresses than it names. `to` says which for which.
    pub fn move_addresses(&mut self, to: &BTreeMap<String, String>) {
        for b in self.workers.values_mut().flat_map(|w| w.bindings.values_mut()) {
            if let Binding::Local(at) = b
                && let Some(new) = to.get(at.as_str()).filter(|new| Address::parse(new).is_ok())
            {
                *at = new.clone();
            }
        }
    }

    /// Splits an object binding into its worker and class.
    pub fn object<'a>(&'a self, from: &'a str, target: &'a str) -> Option<(&'a str, &'a str)> {
        let (worker, class) = target.split_once('.').unwrap_or((from, target));
        self.workers.get(worker)?.classes().any(|(c, _)| c == class).then_some((worker, class))
    }

    /// The JSON Schema of app.json, which editors use for completion.
    pub fn json_schema() -> String {
        let schema = schemars::schema_for!(Self);
        serde_json::to_string_pretty(&schema).expect("a schema is plain data") + "\n"
    }

    fn check(&self) -> Result<(), (String, String)> {
        let err = |at: String, why: String| Err((at, why));
        if !is_id(&self.id) {
            return err("id".into(), "use lower-case letters, digits, dots and dashes, like dev.example.notes".into());
        }
        let date = self.compatibility_date.as_bytes();
        if date.len() != 10 || !date.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() }) {
            return err("compatibilityDate".into(), "use a date like 2026-12-01".into());
        }
        if let Some(v) = &self.version
            && (v.split('.').count() != 3 || !v.split('.').all(|n| n.parse::<u16>().is_ok()))
        {
            return err("version".into(), "use three numbers, like 1.2.0".into());
        }
        if self.cell.as_ref().is_some_and(|v| !v.starts_with(|c: char| c.is_ascii_digit()) || Version::parse(v).is_none_or(|v| v.is_early())) {
            return err("cell".into(), "give a version of Cell, like 0.1.14. That one and every later one is fine then".into());
        }
        if let Some(i) = self.build.iter().flatten().position(|line| line.trim().is_empty() || line.chars().any(char::is_control)) {
            return err(format!("build[{i}]"), "give one command on one line".into());
        }
        if self.workers.is_empty() {
            return err("workers".into(), "an app needs at least one worker".into());
        }
        match &self.entry {
            None if self.workers.len() > 1 => {
                return err("entry".into(), "say which worker answers the windows".into());
            }
            Some(e) if !self.workers.contains_key(e) => return err("entry".into(), format!("there is no worker \"{e}\"")),
            _ => {}
        }
        for (name, w) in &self.workers {
            if !is_name(name) {
                return err(format!("workers.{name}"), "use letters, digits, - and _ in a worker's name".into());
            }
            self.check_worker(name, w, &format!("workers.{name}"))?;
        }
        let mut keys = std::collections::HashMap::new();
        for (name, w) in &self.workers {
            for (class, o) in &w.objects {
                let at = format!("workers.{name}.objects.{class}");
                self.check_state(name, class, o, &at)?;
                if o.state != State::Created {
                    continue;
                }
                let key = self.storage_key(name, class);
                if !key.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) || key.starts_with('.') {
                    return err(at, "use letters, digits, dots, - and _ in storageKey".into());
                }
                if let Some(other) = keys.insert(key, at.clone()) {
                    return err(at, format!("it has the same storage as {other}"));
                }
            }
        }
        for (name, s) in &self.services {
            let at = format!("services.{name}");
            if !is_name(name) {
                return err(at, "use letters, digits, - and _ in a service's name".into());
            }
            match &s.container {
                None if s.command.first().is_none_or(String::is_empty) => {
                    return err(format!("{at}.command"), "name the program to start, or give it a container".into());
                }
                Some(_) if !s.command.is_empty() => {
                    return err(at, "it's a program or a container. Leave out \"command\" or \"container\"".into());
                }
                Some(_) if !s.env.is_empty() => {
                    return err(format!("{at}.env"), "what a container gets goes in its own \"env\"".into());
                }
                Some(c) => {
                    if let Err((part, why)) = c.check() {
                        return err(format!("{at}.container{part}"), why);
                    }
                }
                None => {}
            }
            let parts = || s.command.iter().chain(s.env.values());
            if !s.is_server() && (!s.env.is_empty() || parts().any(|p| p.contains("{data}") || p.contains("{key}"))) {
                return err(format!("{at}.command"), "say with {socket} or {port} where it has to answer".into());
            }
            if parts().any(|p| p.contains("{socket}")) && parts().any(|p| p.contains("{port}")) {
                return err(format!("{at}.command"), "use {socket} or {port}, not both".into());
            }
            if let Some(name) = s.env.keys().find(|n| !is_identifier(n)) {
                return err(format!("{at}.env.{name}"), "use letters, digits and _ in a variable's name".into());
            }
            if let Some(w) = &s.cloudflare {
                self.check_worker(name, w, &format!("{at}.cloudflare"))?;
                if !w.objects.is_empty() || w.bindings.values().any(|b| matches!(b, Binding::Service(_))) {
                    return err(format!("{at}.cloudflare"), "it can't have Durable Objects or call a native service".into());
                }
                if w.assets.is_some() {
                    return err(format!("{at}.cloudflare.assets"), "this is for the app's own workers".into());
                }
            }
        }
        // A container would get the secret itself, and could send it anywhere.
        for (name, c) in self.standing() {
            for (key, secret) in c.env.iter().filter_map(|(key, v)| if let Setting::Secret(s) = v { Some((key, &s.secret)) } else { None }) {
                if let Some((worker, k)) = self.kept().into_iter().find(|(_, k)| k.name == *secret) {
                    return err(format!("services.{name}.container.env.{key}"), format!("{secret} is only for {} in {worker}, so a container can't have it", k.sites.join(", ")));
                }
            }
        }
        let parts = || self.services.values().flat_map(|s| s.command.iter().chain(s.env.values())).chain(self.jobs.values().flat_map(|j| &j.command));
        for (field, ways, data) in [("programs", &self.programs, false), ("files", &self.files, true)] {
            let stands = if data { "{file:" } else { "{program:" };
            let named: Vec<&str> = parts().flat_map(|part| part.split(stands).skip(1)).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name).collect();
            if let Some(name) = named.iter().find(|name| !ways.contains_key(**name)) {
                return err(field.into(), format!("a command has {stands}{name}}}, and this doesn't say how to get it"));
            }
            for (name, ways) in ways {
                let at = format!("{field}.{name}");
                if name.is_empty() || name.starts_with(['-', '.']) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) {
                    return err(at, "use letters, digits, and - _ . + in the name, like ffmpeg or model.onnx".into());
                }
                if !named.contains(&name.as_str()) && (data || !self.commands().iter().any(|c| c.first() == Some(name))) {
                    return err(at, format!("no service or job has {}{stands}{name}}} in its command", if data { "" } else { "a command that starts with this, or " }));
                }
                if ways.is_empty() {
                    return err(at, "give at least one way to get it".into());
                }
                if let Some((i, (field, why))) = ways.iter().enumerate().find_map(|(i, way)| Some((i, way.wrong(data)?))) {
                    return err(format!("{at}[{i}]{field}"), why);
                }
            }
        }
        if let Some(folder) = self.public.iter().find(|f| !is_folder(f)) {
            return err("public".into(), format!("give a folder of the app, like /files/, not \"{folder}\""));
        }
        for (i, path) in self.outside.iter().flatten().enumerate() {
            let plain = path.bytes().all(|b| b.is_ascii_graphic() && !b"?#%*\\".contains(&b)) && !path.split('/').any(|p| p == "." || p == "..");
            if !is_path(path) || !plain {
                return err(format!("outside[{i}]"), "give a path like /mcp. What's below it counts too".into());
            }
        }
        if let Some(point) = self.accepts.iter().find(|p| !is_name(p)) {
            return err("accepts".into(), format!("use letters, digits, - and _ in a point's name, not \"{point}\""));
        }
        for (name, offer) in &self.offers {
            let (at, worker) = (format!("offers.{name}"), offer.worker());
            if !is_name(name) {
                return err(at, "use letters, digits, - and _ in the name".into());
            }
            if !self.workers.contains_key(worker) {
                return err(at, format!("there is no worker \"{worker}\""));
            }
        }
        // Where one worker gets a secret as it is, keeping it from another has no use.
        for (worker, k) in self.kept() {
            let plain = |b: &Binding| matches!(b, Binding::Secret(Secret::Plain(name)) if *name == k.name);
            if let Some((other, _)) = self.workers.iter().find(|(_, w)| w.bindings.values().any(plain)) {
                return err(format!("workers.{other}.bindings"), format!("{} is only for {} in {worker}. Say so here too", k.name, k.sites.join(", ")));
            }
        }
        if let Some(e) = &self.extends {
            if !is_id(&e.app) || e.app == self.id {
                return err("extends.app".into(), "give the id of the other app".into());
            }
            for (i, a) in e.adds.iter().enumerate() {
                if !is_name(&a.to) {
                    return err(format!("extends.adds[{i}].to"), "name a point that the other app accepts".into());
                }
                if !self.workers.contains_key(&a.worker) {
                    return err(format!("extends.adds[{i}].worker"), format!("there is no worker \"{}\"", a.worker));
                }
            }
        }
        if self.brings.len() > 50 {
            return err("brings".into(), "50 extensions is the most".into());
        }
        for (i, folder) in self.brings.iter().enumerate() {
            let at = format!("brings[{i}]");
            if folder.is_empty() || Path::new(folder).components().any(|c| !matches!(c, Component::Normal(_))) {
                return err(at, "name a folder in the app's own folder, like extensions/clock".into());
            }
            if self.brings[..i].contains(folder) {
                return err(at, format!("{folder} is there already"));
            }
        }
        for (name, j) in &self.jobs {
            let at = |field: &str| format!("jobs.{name}{field}");
            if !is_name(name) {
                return err(at(""), "use letters, digits, - and _ in a job's name".into());
            }
            if j.command.first().is_none_or(String::is_empty) {
                return err(at(".command"), "name the program to start".into());
            }
            for (field, value, most) in [(".timeout", j.timeout, 7 * 86_400), (".memory", j.memory, 1024 * 1024), (".maxConcurrency", j.max_concurrency, 100), (".keepDays", j.keep_days, 3650)] {
                if value.is_some_and(|v| !(1..=most).contains(&v)) {
                    return err(at(field), format!("give a number from 1 to {most}"));
                }
            }
            if let Some(q) = j.done.as_ref().filter(|q| !self.queues.contains_key(*q)) {
                return err(at(".done"), format!("there is no queue \"{q}\". Add it to \"queues\""));
            }
        }
        for (name, f) in &self.folders {
            if !is_name(name) {
                return err(format!("folders.{name}"), "use letters, digits, - and _ in the name. Which folder it is, someone chooses".into());
            }
            if f.about.trim().is_empty() {
                return err(format!("folders.{name}.about"), "say what the app wants it for. People choose a folder by that".into());
            }
        }
        for (name, s) in &self.settings {
            if !is_name(name) {
                return err(format!("settings.{name}"), "use letters, digits, - and _ in the name".into());
            }
            if s.about.trim().is_empty() {
                return err(format!("settings.{name}.about"), "say what it is. People fill it in by that".into());
            }
            if s.default.as_ref().is_some_and(|v| !s.fits(v)) {
                return err(format!("settings.{name}.default"), if s.kind.is_some() { "this isn't of the kind that \"kind\" says".into() } else { "give text, a number, true or false".into() });
            }
        }
        for (name, t) in &self.topics {
            if !is_name(name) {
                return err(format!("topics.{name}"), "use letters, digits, - and _ in a topic's name".into());
            }
            if t.keep_days.is_some_and(|d| !(1..=3650).contains(&d)) {
                return err(format!("topics.{name}.keepDays"), "give a number of days from 1 to 3650".into());
            }
        }
        for (name, q) in &self.queues {
            self.check_queue(name, q)?;
        }
        for (id, k) in &self.kinds {
            let at = format!("kinds.{id}");
            if !is_name(id) {
                return err(at, "use letters, digits, - and _ in a kind's id. Its name can be anything".into());
            }
            if k.name.trim().is_empty() || k.about.trim().is_empty() {
                return err(at, "give it a name, and say in \"about\" what it is. People choose it by those".into());
            }
            match (&k.worker, &k.bucket) {
                (Some(w), None) if !self.workers.contains_key(w) => return err(format!("{at}.worker"), format!("there is no worker \"{w}\"")),
                (Some(_), None) => {}
                (None, Some(_)) if k.gives != Gives::Bucket => return err(format!("{at}.bucket"), "only a kind that gives a bucket can be kept in one".into()),
                (None, Some(b)) if !is_bucket(b) => return err(format!("{at}.bucket"), BUCKET.into()),
                (None, Some(_)) => {}
                _ => return err(at, "say what answers: a \"worker\" of this extension, or a \"bucket\"".into()),
            }
        }
        if let Some(e) = self.frames.iter().find_map(|s| Site::parse(s).err()) {
            return err("frames".into(), e);
        }
        for (name, w) in &self.windows {
            let at = format!("windows.{name}");
            if !is_name(name) {
                return err(at, "use letters, digits, - and _ in a window's name".into());
            }
            if !is_path(&w.path) {
                return err(format!("{at}.path"), "start the path with one /".into());
            }
        }
        Ok(())
    }

    fn check_queue(&self, name: &str, q: &Queue) -> Result<(), (String, String)> {
        let err = |field: &str, why: String| Err((format!("queues.{name}{field}"), why));
        // What a queue is called on Cloudflare.
        if !is_bucket(name) {
            return err("", "use lower-case letters, digits and dashes in a queue's name, at most 63".into());
        }
        if let Some(w) = q.consumer.as_ref().filter(|w| !self.workers.contains_key(*w)) {
            return err(".consumer", format!("there is no worker \"{w}\""));
        }
        if let Some(to) = &q.dead_letter_queue {
            if to == name {
                return err(".deadLetterQueue", "name another queue".into());
            }
            if !self.queues.contains_key(to) {
                return err(".deadLetterQueue", format!("there is no queue \"{to}\". Add it to \"queues\", as \"{to}\": {{}}"));
            }
        }
        let limits = [
            (".maxBatchSize", q.max_batch_size, 1, 100), (".maxBatchTimeout", q.max_batch_timeout, 0, 60), (".maxConcurrency", q.max_concurrency, 1, 250),
            (".maxRetries", q.max_retries, 0, 100), (".retryDelay", q.retry_delay, 0, 86_400),
        ];
        for (field, value, least, most) in limits {
            if value.is_some_and(|v| !(least..=most).contains(&v)) {
                return err(field, format!("give a number from {least} to {most}"));
            }
            if value.is_some() && q.consumer.is_none() {
                return err(field, "this is for a queue with a consumer".into());
            }
        }
        let Some(topic) = &q.topic else {
            return if q.start == Start::Latest { Ok(()) } else { err(".start", "this is for a queue that follows a topic".into()) };
        };
        if q.consumer.is_none() {
            return err(".consumer", "name the worker that gets the events".into());
        }
        match topic.split_once('/') {
            None if !self.topics.contains_key(topic) => err(".topic", format!("there is no topic \"{topic}\" in this app. One that another app shares has that app's id before it, like dev.example.news/found")),
            Some((id, _)) if id == self.id => err(".topic", "leave out this app's own id".into()),
            Some((id, name)) if !is_id(id) || !is_name(name) => err(".topic", "give the other app's id and its topic, like dev.example.news/found".into()),
            _ => Ok(()),
        }
    }

    fn check_worker(&self, name: &str, w: &Worker, at: &str) -> Result<(), (String, String)> {
        let err = |at: String, why: String| Err((at, why));
        if let Some(a) = &w.assets {
            // The worker can hand out what's in there, so it has to be the app's own.
            if a.directory.is_empty() || Path::new(&a.directory).components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
                return err(format!("{at}.assets.directory"), "name a folder in the app's own folder, like public".into());
            }
            if w.main.is_empty() && !a.run_worker_first.is_no() {
                return err(format!("{at}.assets.runWorkerFirst"), "this worker has no script to run".into());
            }
        }
        if w.main.is_empty() {
            let uses = [("bundled", !w.bundled), ("objects", w.objects.is_empty()), ("bindings", w.bindings.is_empty()), ("schedules", w.schedules.is_empty())];
            if w.assets.is_none() {
                return err(format!("{at}.main"), "name the worker's script".into());
            }
            if let Some((what, _)) = uses.iter().find(|(_, none)| !none) {
                return err(format!("{at}.{what}"), "this is for a worker with a script. Add \"main\"".into());
            }
            if let Some((q, _)) = self.queues.iter().find(|(_, q)| q.consumer.as_deref() == Some(name)) {
                return err(format!("queues.{q}.consumer"), format!("{name} has no script to take messages with"));
            }
        }
        if let Some(class) = w.objects.keys().find(|c| !is_identifier(c)) {
            return err(format!("{at}.objects.{class}"), "this isn't a class name".into());
        }
        for (class, c) in w.classes().filter_map(|(n, o)| Some((n, o.container.as_ref()?))) {
            let at = format!("{at}.objects.{class}.container");
            if c.image.is_some() != c.images.is_empty() {
                return err(at, "give it one \"image\", or several \"images\" with a name for each".into());
            }
            if let Some(name) = c.images.keys().find(|n| !is_id(n)) {
                return err(format!("{at}.images.{name}"), "use lower-case letters, digits and dashes in an image's name".into());
            }
            // Docker takes nothing under 6 MB.
            if c.memory.is_some_and(|m| m < 6) {
                return err(format!("{at}.memory"), "give a number of megabytes, 6 or more".into());
            }
            if c.cpus.is_some_and(|n| !(0.01..=1024.0).contains(&n)) {
                return err(format!("{at}.cpus"), "give a number of processors, like 0.5 or 2".into());
            }
            if c.grace.is_some_and(|s| s > 24 * 60 * 60) {
                return err(format!("{at}.grace"), "give a number of seconds, at most a day".into());
            }
            if let Network::None | Network::Sites(_) = c.network {
                return err(format!("{at}.network"), "use \"public\" or \"all\". For one that reaches nothing, the code starts it with enableInternet: false".into());
            }
            if let Network::None | Network::Sites(_) = w.network {
                let which = if w.network == Network::None { "\"network\": \"none\"" } else { "a list of sites in \"network\"" };
                return err(at, format!("{which} doesn't hold for a container, so a worker can't have both"));
            }
        }
        for (i, s) in w.schedules.iter().enumerate() {
            let at = format!("{at}.schedules[{i}].cron");
            if let Err(why) = Cron::parse(&s.cron) {
                return err(at, why);
            }
            if w.schedules[..i].iter().any(|other| other.cron == s.cron) {
                return err(at, "this worker has the same one already".into());
            }
        }
        if let Network::Sites(all) = &w.network {
            if all.is_empty() {
                return err(format!("{at}.network"), "name a site, or use \"none\"".into());
            }
            for (i, site) in all.iter().enumerate() {
                if let Err(why) = Site::parse(site) {
                    return err(format!("{at}.network[{i}]"), why);
                }
            }
        }
        for (key, b) in &w.bindings {
            let at = format!("{at}.bindings.{key}");
            if !is_identifier(key) {
                return err(at, "use letters, digits and _ in a binding's name".into());
            }
            match b {
                Binding::Object(t) if self.object(name, t).is_none() => {
                    return err(at, format!("no worker lists the object \"{t}\""));
                }
                Binding::Worker(t) if !self.workers.contains_key(t) => {
                    return err(at, format!("there is no worker \"{t}\""));
                }
                Binding::Service(t) if !self.services.contains_key(t) => {
                    return err(at, format!("there is no service \"{t}\""));
                }
                Binding::Key(t) if !self.services.get(t).is_some_and(Service::is_server) => {
                    return err(at, format!("there is no service \"{t}\" that Cell makes a key for"));
                }
                Binding::Service(t) if self.services[t].container.as_ref().is_some_and(|c| c.port.is_none()) => {
                    return err(at, format!("the container of \"{t}\" has no \"port\" to call"));
                }
                Binding::Job(t) if !self.jobs.contains_key(t) => return err(at, format!("there is no job \"{t}\"")),
                Binding::Folder(t) if !self.folders.contains_key(t) => {
                    return err(at, format!("there is no folder \"{t}\". Add it to \"folders\", with what it's for. Which one it is, someone chooses in Cell"));
                }
                Binding::Setting(t) if !self.settings.contains_key(t) => {
                    return err(at, format!("there is no setting \"{t}\". Add it to \"settings\", with what it is"));
                }
                Binding::Queue(t) if !self.queues.contains_key(t) => {
                    return err(at, format!("there is no queue \"{t}\". Add it to \"queues\""));
                }
                Binding::Topic(t) if !self.topics.contains_key(t) => {
                    return err(at, format!("there is no topic \"{t}\". Add it to \"topics\""));
                }
                Binding::Bucket(Bucket::Own(t)) if !is_bucket(t) => return err(at, BUCKET.into()),
                Binding::Bucket(Bucket::Added(a)) | Binding::Added(a) => {
                    let (id, kind) = a.parts();
                    if !is_id(id) || !is_name(kind) {
                        return err(format!("{at}.from"), "give the extension's id and its kind, like dev.example.store/bucket".into());
                    }
                    if id == self.id {
                        return err(format!("{at}.from"), "an extension can't use its own kinds".into());
                    }
                    if matches!(b, Binding::Bucket(_)) && !is_bucket(&a.name) {
                        return err(format!("{at}.name"), BUCKET.into());
                    }
                    if !is_name(&a.name) {
                        return err(format!("{at}.name"), "use letters, digits, - and _ in the name".into());
                    }
                }
                Binding::Extensions(t) if !self.accepts.contains(t) => {
                    return err(at, format!("\"accepts\" doesn't list the point \"{t}\""));
                }
                Binding::Offered(_) if self.extends.is_none() => {
                    return err(at, "only an extension is offered something. Add \"extends\" to say what this extends".into());
                }
                Binding::Offered(t) if !is_name(t) => return err(at, "name what the other app offers".into()),
                Binding::Assets(false) => return err(at, "use true, or take the binding out".into()),
                Binding::Assets(_) if w.assets.is_none() => return err(at, "this worker has no \"assets\"".into()),
                Binding::Windows(false) | Binding::Loader(false) | Binding::Busy(false) => return err(at, "use true, or take the binding out".into()),
                Binding::Secret(s) if !is_identifier(s.name()) => {
                    return err(at, "use letters, digits and _ in a secret's name".into());
                }
                Binding::Secret(Secret::Kept(k)) => {
                    if let Err(why) = k.check(&w.network) {
                        return err(at, why);
                    }
                }
                Binding::Connection(to) => match connections::service(to) {
                    Some(service) => {
                        if let Err(why) = service.check(&w.network) {
                            return err(at, why);
                        }
                    }
                    None => return err(at, format!("Cell links accounts at {}, and not at \"{to}\". For another service use a secret, and say with \"for\" which sites get it", connections::ALL.join(" and "))),
                },
                Binding::App(to) => match to.split_once('/') {
                    Some((id, _)) if id == self.id => return err(at, "this is the app itself. Bind to its worker".into()),
                    Some((id, offer)) if is_id(id) && is_name(offer) => {}
                    _ => return err(at, "give the other app's id and what it offers, like dev.example.news/content".into()),
                },
                Binding::Local(text) => {
                    if let Err(why) = Address::parse(text) {
                        return err(at, why);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// What's said of a class that the worker doesn't have any more.
    fn check_state(&self, worker: &str, class: &str, o: &Object, at: &str) -> Result<(), (String, String)> {
        let err = |field: &str, why: String| Err((format!("{at}.{field}"), why));
                for (field, given, state) in [("renamedTo", o.renamed_to.is_some(), State::Renamed), ("transferredTo", o.transferred_to.is_some(), State::Transferred)] {
            if given != (o.state == state) {
                let word = serde_json::to_value(state).expect("a word").as_str().unwrap_or_default().to_owned();
                return err(field, if given { format!("this is for a class with \"state\": \"{word}\"") } else { format!("say it here, since its state is \"{word}\"") });
            }
        }
        if o.state == State::Created {
            return Ok(());
        }
        if o.container.is_some() {
            return err("container", "a class that the worker doesn't have any more can't have this".into());
        }
        let (to, name, field) = match (&o.renamed_to, &o.transferred_to) {
            (Some(name), _) => (worker, name.as_str(), "renamedTo"),
            (_, Some(to)) => (to.as_str(), class, "transferredTo"),
            _ => return Ok(()),
        };
        // One that moved can have got another name there since, and then that worker says so.
        let there = self.workers.get(to).and_then(|w| w.objects.get(name)).filter(|there| there.state == State::Created || (to != worker && there.state != State::Deleted));
        let Some(there) = there.filter(|_| to != worker || o.renamed_to.is_some()) else {
            return err(field, format!("the worker {to} has no class {name} in its objects. Name the one that has the data now"));
        };
        if there.storage_key.is_some() && there.state == State::Created {
            return err(field, format!("{to}.{name} says with storageKey where its data is. Say it in one of the two ways"));
        }
        Ok(())
    }

    pub fn storage_key(&self, worker: &str, class: &str) -> String {
        self.workers[worker].objects[class].storage_key.clone().unwrap_or_else(|| format!("{worker}.{class}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(patch: &str) -> Result<App, String> {
        let mut app: Value = serde_json::from_str(
            r#"{"id":"dev.example.a","name":"A","compatibilityDate":"2026-12-01","workers":{"web":{"main":"web.js","objects":{"Notes":{}},"bindings":{}}}}"#,
        )
        .unwrap();
        fn merge(into: &mut Value, from: Value) {
            match (into, from) {
                (Value::Object(a), Value::Object(b)) => b.into_iter().for_each(|(k, v)| merge(a.entry(k).or_insert(Value::Null), v)),
                (a, b) => *a = b,
            }
        }
        merge(&mut app, serde_json::from_str(patch).unwrap());
        App::parse(&app.to_string())
    }

    #[test]
    fn the_schema_file_is_current() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app.schema.json");
        if std::env::var_os("UPDATE_SCHEMA").is_some() {
            std::fs::write(&file, App::json_schema()).unwrap();
        }
        assert!(std::fs::read_to_string(&file).unwrap() == App::json_schema(), "run: npm run schema");
    }

    #[test]
    fn an_app_can_name_the_cell_it_needs() {
        // Whatever else is in there, and however much of it is new.
        let text = |cell: &str| format!(r#"{{"name":"Later","cell":"{cell}","workers":5,"spells":{{}}}}"#);
        let cell = |needs: &str, this: &str| Needs::of(&text(needs), this).map(|n| n.cell.to_string());
        assert_eq!(cell("0.1.11", "0.1.10").as_deref(), Some("0.1.11"));
        assert_eq!((cell("0.1.11", "0.1.11"), cell("0.1.9", "0.1.10"), cell("0.1.11", "1.0.0")), (None, None, None));
        assert_eq!(App::parse(&text("99.0.0")).unwrap_err(), format!("Later needs Cell 99.0.0 or later, and this is {THIS}. Update Cell first."));
        assert_eq!(with(&format!(r#"{{"cell":"{THIS}"}}"#)).unwrap().cell.as_deref(), Some(THIS));
        for odd in ["0.1", ">=0.1.11", "v0.1.11", "new", ""] {
            assert!(with(&format!(r#"{{"cell":"{odd}"}}"#)).unwrap_err().starts_with("app.json, cell: give a version of Cell"), "{odd}");
        }
    }

    #[test]
    fn what_cell_does_not_know_says_that_a_newer_one_may() {
        let said = with(r#"{"spells":["x"]}"#).unwrap_err();
        assert_eq!(said, format!("app.json, spells: unknown field `spells`. Cell {THIS} doesn't know it. It may be a typing mistake, or something that a newer Cell knows."));
        let said = with(r#"{"workers":{"web":{"bindings":{"M":{"magic":"x"}}}}}"#).unwrap_err();
        assert!(said.contains("unknown variant `magic`, expected one of `object`") && said.contains("a newer Cell knows"), "{said}");
    }

    #[test]
    fn a_mistake_names_its_field() {
        for (patch, expected) in [
            (r#"{"wrokers":{}}"#, "unknown field `wrokers`"),
            (r#"{"id":"My App"}"#, "app.json, id:"),
            (r#"{"workers":{"web":{"mian":"x"}}}"#, "app.json, workers.web.mian: unknown field"),
            (r#"{"workers":{"web":{"bindings":{"N":{"object":"Nope"}}}}}"#, "app.json, workers.web.bindings.N: no worker lists the object \"Nope\""),
            (r#"{"workers":{"web":{"bindings":{"N":{"worker":"api"}}}}}"#, "there is no worker \"api\""),
            (r#"{"workers":{"api":{"main":"b.js"}}}"#, "app.json, entry:"),
            (r#"{"workers":{"web":{"network":"some"}}}"#, "app.json, workers.web.network: unknown variant"),
            (r#"{"workers":{"web":{"network":[]}}}"#, "app.json, workers.web.network: name a site"),
            (r#"{"workers":{"web":{"network":["a.test","b.test/x"]}}}"#, "app.json, workers.web.network[1]: \"b.test/x\" isn't a site"),
            (r#"{"workers":{"web":{"network":7}}}"#, "app.json, workers.web.network: invalid type: integer `7`, expected \"public\""),
            (r#"{"workers":{"web":{"bindings":{"G":{"connection":"example"}}}}}"#, "app.json, workers.web.bindings.G: Cell links accounts at github and cloudflare"),
            (r#"{"workers":{"web":{"network":"none","bindings":{"G":{"connection":"github"}}}}}"#, "so it can't use GitHub"),
            (r#"{"workers":{"web":{"network":["a.test"],"bindings":{"G":{"connection":"github"}}}}}"#, "doesn't list api.github.com"),
            (r#"{"workers":{"web":{"bindings":{"K":{"secret":{"name":"K","for":[]}}}}}}"#, "app.json, workers.web.bindings.K: say in \"for\""),
            (r#"{"workers":{"web":{"bindings":{"K":{"secret":{"name":"K","for":["http://a.test"]}}}}}}"#, "anyone on the way can read"),
            (r#"{"workers":{"web":{"network":"none","bindings":{"K":{"secret":{"name":"K","for":["a.test"]}}}}}}"#, "this worker reaches no site"),
            (r#"{"workers":{"web":{"network":["b.test"],"bindings":{"K":{"secret":{"name":"K","for":["a.test"]}}}}}}"#, "doesn't list a.test"),
            (r#"{"workers":{"web":{"bindings":{"K":{"secret":{"name":"K","for":["a.test"],"seen":true}}}}}}"#, "can only reach the sites that it's for"),
            (r#"{"workers":{"web":{"network":["a.test","b.test"],"bindings":{"K":{"secret":{"name":"K","for":["a.test"],"seen":true}}}}}}"#, "can reach b.test, which isn't in"),
            (r#"{"workers":{"web":{"bindings":{"K":{"secret":{"name":"K","for":["a.test"]}},"L":{"secret":"K"}}}}}"#, "app.json, workers.web.bindings: K is only for a.test in web"),
            (r#"{"workers":{"web":{"bindings":{"A":{"app":"dev.example.a/x"}}}}}"#, "this is the app itself"),
            (r#"{"workers":{"web":{"bindings":{"A":{"app":"dev.example.b"}}}}}"#, "give the other app's id and what it offers"),
            (r#"{"workers":{"web":{"bindings":{"A":{"local":"http://example.com"}}}}}"#, "isn't on this computer or its network"),
            (r#"{"offers":{"x":{"worker":"api","shared":true}}}"#, "app.json, offers.x: there is no worker \"api\""),
            (r#"{"workers":{"web":{"assets":{"directory":"../other"}}}}"#, "app.json, workers.web.assets.directory: name a folder in the app's own folder"),
            (r#"{"workers":{"web":{"bindings":{"F":{"assets":true}}}}}"#, "app.json, workers.web.bindings.F: this worker has no \"assets\""),
            (r#"{"workers":{"web":{"bindings":{"B":{"busy":false}}}}}"#, "app.json, workers.web.bindings.B: use true, or take the binding out"),
            (r#"{"workers":{"web":{"bindings":{"L":{"loader":false}}}}}"#, "app.json, workers.web.bindings.L: use true, or take the binding out"),
            (r#"{"workers":{"web":{"main":"","assets":{"directory":"x","runWorkerFirst":true}}}}"#, "app.json, workers.web.assets.runWorkerFirst: this worker has no script"),
            (r#"{"workers":{"web":{"main":"","assets":{"directory":"x"}}}}"#, "app.json, workers.web.objects: this is for a worker with a script"),
            (r#"{"workers":{"web":{"main":""}}}"#, "app.json, workers.web.main: name the worker's script"),
            (r#"{"workers":{"web":{"schedules":[{"cron":"61 * * * *"}]}}}"#, "app.json, workers.web.schedules[0].cron: 61 isn't a minute"),
            (r#"{"workers":{"web":{"schedules":[{"cron":"0 * * * *"},{"cron":"0 * * * *"}]}}}"#, "app.json, workers.web.schedules[1].cron: this worker has the same"),
            (r#"{"workers":{"web":{"bindings":{"Q":{"queue":"due"}}}}}"#, "app.json, workers.web.bindings.Q: there is no queue \"due\""),
            (r#"{"workers":{"web":{"bindings":{"J":{"job":"make"}}}}}"#, "app.json, workers.web.bindings.J: there is no job \"make\""),
            (r#"{"workers":{"web":{"bindings":{"F":{"folder":"/Users/me/Pictures"}}}}}"#, "app.json, workers.web.bindings.F: there is no folder \"/Users/me/Pictures\""),
            (r#"{"folders":{"../up":{"about":"x"}}}"#, "app.json, folders.../up: use letters"),
            (r#"{"folders":{"photos":{"about":" "}}}"#, "app.json, folders.photos.about: say what"),
            (r#"{"settings":{"../up":{"about":"x"}}}"#, "app.json, settings.../up: use letters"),
            (r#"{"settings":{"server":{"about":" "}}}"#, "app.json, settings.server.about: say what"),
            (r#"{"settings":{"server":{"about":"x","default":["a"]}}}"#, "app.json, settings.server.default: give text, a number"),
            (r#"{"settings":{"server":{"about":"x","default":"a","kind":"number"}}}"#, "app.json, settings.server.default: this isn't of the kind"),
            (r#"{"workers":{"web":{"bindings":{"SERVER":{"setting":"server"}}}}}"#, "app.json, workers.web.bindings.SERVER: there is no setting \"server\""),
            (r#"{"folders":{"photos":{"about":"x","path":"/Users/me"}}}"#, "app.json, folders.photos.path: unknown field"),
            (r#"{"services":{"db":{}}}"#, "app.json, services.db.command: name the program to start, or give it a container"),
            (r#"{"workers":{"web":{"objects":{"Box":{"container":{"image":{"dockerfile":"Dockerfile"},"network":"none"}}}}}}"#, "app.json, workers.web.objects.Box.container.network: use \"public\" or \"all\""),
            (r#"{"services":{"db":{"command":["x"],"container":{"image":"a:1"}}}}"#, "app.json, services.db: it's a program or a container"),
            (r#"{"services":{"db":{"env":{"A":"b"},"container":{"image":"a:1"}}}}"#, "app.json, services.db.env: what a container gets"),
            (r#"{"services":{"db":{"container":{"image":"postgres"}}}}"#, "app.json, services.db.container.image: give an image with its tag or digest"),
            (r#"{"services":{"db":{"container":{"image":"--privileged:1"}}}}"#, "app.json, services.db.container.image: give an image"),
            (r#"{"services":{"db":{"container":{"image":"localhost:5000/postgres"}}}}"#, "app.json, services.db.container.image: give an image"),
            (r#"{"services":{"db":{"container":{"image":"a:1","volumes":{"../x":"/data"}}}}}"#, "app.json, services.db.container.volumes.../x: use letters"),
            (r#"{"services":{"db":{"container":{"image":"a:1","volumes":{"x":"/"}}}}}"#, "app.json, services.db.container.volumes.x: give the whole path"),
            (r#"{"services":{"db":{"container":{"image":"a:1","volumes":{"x":"/a/../b"}}}}}"#, "app.json, services.db.container.volumes.x: give the whole path"),
            (r#"{"services":{"db":{"container":{"image":"a:1","volumes":{"x":"/a","y":"/a/b"}}}}}"#, "app.json, services.db.container.volumes.y: another volume"),
            (r#"{"services":{"db":{"container":{"image":"a:1","network":["a.test"]}}}}"#, "app.json, services.db.container.network: a list of sites doesn't hold for a container"),
            (r#"{"services":{"db":{"container":{"image":"a:1","env":{"K":{"secret":"KEY"}}}}},"workers":{"web":{"bindings":{"K":{"secret":{"name":"KEY","for":["a.test"]}}}}}}"#, "app.json, services.db.container.env.K: KEY is only for a.test in web, so a container can't have it"),
            (r#"{"services":{"db":{"container":{"image":"a:1","grace":61}}}}"#, "app.json, services.db.container.grace: give a number of seconds, at most 60"),
            (r#"{"services":{"db":{"container":{"image":"a:1","privileged":true}}}}"#, "app.json, services.db.container.privileged: unknown field"),
            (r#"{"services":{"db":{"container":{"image":"a:1"}}},"workers":{"web":{"bindings":{"D":{"service":"db"}}}}}"#, "app.json, workers.web.bindings.D: the container of \"db\" has no \"port\""),
            (r#"{"jobs":{"make":{"command":[]}}}"#, "app.json, jobs.make.command: name the program"),
            (r#"{"jobs":{"make":{"command":["x"],"timeout":0}}}"#, "app.json, jobs.make.timeout: give a number from 1"),
            (r#"{"jobs":{"make":{"command":["x"],"done":"due"}}}"#, "app.json, jobs.make.done: there is no queue \"due\""),
            (r#"{"outside":["/mcp","v1"]}"#, "app.json, outside[1]: give a path like /mcp"),
            (r#"{"outside":["/v1/*"]}"#, "app.json, outside[0]: give a path"),
            (r#"{"outside":["/v1/../chat"]}"#, "app.json, outside[0]: give a path"),
            (r#"{"queues":{"Due":{}}}"#, "app.json, queues.Due: use lower-case"),
            (r#"{"queues":{"due":{"consumer":"api"}}}"#, "app.json, queues.due.consumer: there is no worker"),
            (r#"{"queues":{"due":{"consumer":"web","deadLetterQueue":"lost"}}}"#, "app.json, queues.due.deadLetterQueue: there is no queue \"lost\""),
            (r#"{"queues":{"due":{"consumer":"web","maxBatchSize":101}}}"#, "app.json, queues.due.maxBatchSize: give a number from 1 to 100"),
            (r#"{"queues":{"due":{"maxRetries":1}}}"#, "app.json, queues.due.maxRetries: this is for a queue with a consumer"),
            (r#"{"queues":{"due":{"consumer":"web","topic":"found"}}}"#, "app.json, queues.due.topic: there is no topic \"found\" in this app"),
            (r#"{"topics":{"found":{}},"queues":{"due":{"topic":"found"}}}"#, "app.json, queues.due.consumer: name the worker"),
            (r#"{"queues":{"due":{"consumer":"web","topic":"dev.example.a/found"}}}"#, "leave out this app's own id"),
            (r#"{"queues":{"due":{"consumer":"web","start":"earliest"}}}"#, "app.json, queues.due.start: this is for"),
            (r#"{"topics":{"found":{"keepDays":0}}}"#, "app.json, topics.found.keepDays:"),
            (r#"{"windows":{"main":{"path":"//evil.example"}}}"#, "app.json, windows.main.path:"),
            (r#"{"workers":{"web":{"objects":{"B":{"storageKey":"web.Notes"}}}}}"#, "same storage as"),
            (r#"{"workers":{"web":{"objects":{"B":{"storageKey":"../x"}}}}}"#, "in storageKey"),
            (r#"{"workers":{"web":{"objects":{"B":{"state":"renamed"}}}}}"#, "app.json, workers.web.objects.B.renamedTo: say it here"),
            (r#"{"workers":{"web":{"objects":{"B":{"renamedTo":"Notes"}}}}}"#, "B.renamedTo: this is for a class with \"state\": \"renamed\""),
            (r#"{"workers":{"web":{"objects":{"B":{"state":"renamed","renamedTo":"C"},"C":{"state":"deleted"}}}}}"#, "the worker web has no class C"),
            (r#"{"workers":{"web":{"objects":{"B":{"state":"transferred","transferredTo":"web"}}}}}"#, "B.transferredTo: the worker web has no class B"),
            (r#"{"workers":{"web":{"objects":{"B":{"state":"deleted","container":{}}}}}}"#, "B.container: a class that the worker doesn't have any more"),
            (r#"{"workers":{"web":{"objects":{"B":{"state":"renamed","renamedTo":"Notes"},"Notes":{"storageKey":"x"}}}}}"#, "Say it in one of the two ways"),
            (r#"{"workers":{"web":{"objects":{"B":{"state":"deleted"}},"bindings":{"B":{"object":"B"}}}}}"#, "no worker lists the object \"B\""),
            (r#"{"workers":{"web":{"objects":{"Notes":{"container":{"images":{}}}}}}}"#, "app.json, workers.web.objects.Notes.container: give it one"),
            (r#"{"workers":{"web":{"network":["a.test"],"objects":{"Notes":{"container":{"images":{"base":{"dockerfile":"Dockerfile"}}}}}}}}"#, "a list of sites in \"network\" doesn't hold for a container"),
            (r#"{"workers":{"web":{"network":"none","objects":{"Notes":{"container":{"images":{"base":{"dockerfile":"Dockerfile"}}}}}}}}"#, "app.json, workers.web.objects.Notes.container: \"network\""),
            (r#"{"workers":{"web":{"objects":{"Notes":{"container":{"memory":1,"images":{"base":{"dockerfile":"Dockerfile"}}}}}}}}"#, "Notes.container.memory: give a number"),
            (r#"{"workers":{"web":{"objects":{"Notes":{"container":{"cpus":0,"images":{"base":{"dockerfile":"Dockerfile"}}}}}}}}"#, "Notes.container.cpus: give a number"),
            (r#"{"version":"1.2"}"#, "app.json, version:"),
            (r#"{"build":["npm ci"," "]}"#, "app.json, build[1]: give one command"),
            (r#"{"build":["npm ci\nrm x"]}"#, "app.json, build[0]: give one command"),
            (r#"{"services":{"v":{"command":["x"],"cloudflare":{"main":"v.ts","bindings":{"K":{"worker":"api"}}}}}}"#, "app.json, services.v.cloudflare.bindings.K: there is no worker"),
            (r#"{"accepts":["a b"]}"#, "app.json, accepts:"),
            (r#"{"brings":["../other"]}"#, "app.json, brings[0]: name a folder in the app's own folder"),
            (r#"{"brings":["x","x"]}"#, "app.json, brings[1]: x is there already"),
            (r#"{"public":["/files/","/"]}"#, "app.json, public: give a folder of the app, like /files/, not \"/\""),
            (r#"{"public":["/files"]}"#, "app.json, public:"),
            (r#"{"frames":["a.example","https://a.example/post"]}"#, "app.json, frames: \"https://a.example/post\" isn't a site"),
            (r#"{"frames":["*"]}"#, "app.json, frames:"),
            (r#"{"public":["//evil.example/"]}"#, "app.json, public:"),
            (r#"{"public":["/.host/"]}"#, "app.json, public:"),
            (r#"{"public":["/files/../"]}"#, "app.json, public:"),
            (r#"{"public":["/%2e/"]}"#, "app.json, public:"),
            (r#"{"offers":{"all":"api"}}"#, "app.json, offers.all: there is no worker \"api\""),
            (r#"{"workers":{"web":{"bindings":{"X":{"extensions":"page"}}}}}"#, "app.json, workers.web.bindings.X: \"accepts\" doesn't list"),
            (r#"{"workers":{"web":{"bindings":{"X":{"offered":"all"}}}}}"#, "only an extension is offered something"),
            (r#"{"workers":{"web":{"bindings":{"F":{"bucket":"../x"}}}}}"#, "app.json, workers.web.bindings.F: use lower-case letters"),
            (r#"{"workers":{"web":{"bindings":{"F":{"bucket":7}}}}}"#, "app.json, workers.web.bindings.F.bucket: expected a bucket's name, or an object with from and name"),
            (r#"{"workers":{"web":{"bindings":{"F":{"bucket":{"from":"dev.example.s","name":"x"}}}}}}"#, "app.json, workers.web.bindings.F.from: give the extension's id and its kind"),
            (r#"{"workers":{"web":{"bindings":{"F":{"bucket":{"from":"dev.example.s/b","name":"X"}}}}}}"#, "app.json, workers.web.bindings.F.name: use lower-case"),
            (r#"{"workers":{"web":{"bindings":{"F":{"added":{"from":"dev.example.a/b","name":"x"}}}}}}"#, "an extension can't use its own kinds"),
            (r#"{"kinds":{"b":{"name":"B","about":"A b.","gives":"bucket"}}}"#, "app.json, kinds.b: say what answers"),
            (r#"{"kinds":{"b":{"name":"B","about":"A b.","gives":"bucket","worker":"api"}}}"#, "app.json, kinds.b.worker: there is no worker \"api\""),
            (r#"{"kinds":{"b":{"name":"B","about":"A b.","gives":"fetch","bucket":"b"}}}"#, "app.json, kinds.b.bucket: only a kind that gives a bucket"),
            (r#"{"kinds":{"b":{"name":"B","about":" ","gives":"bucket","bucket":"b"}}}"#, "app.json, kinds.b: give it a name"),
            (r#"{"extends":{"app":"dev.example.a"}}"#, "app.json, extends.app:"),
            (r#"{"extends":{"app":"dev.example.b","adds":[{"to":"page","worker":"api"}]}}"#, "app.json, extends.adds[0].worker: there is no worker"),
        ] {
            let e = with(patch).unwrap_err();
            assert!(e.contains(expected), "{patch}\n  gave {e}\n  not  {expected}");
        }
    }

    #[test]
    fn objects_of_another_worker_can_be_bound() {
        let app = with(r#"{"entry":"web","workers":{"api":{"main":"b.js","bindings":{"N":{"object":"web.Notes"}}}}}"#).unwrap();
        assert_eq!(app.object("api", "web.Notes"), Some(("web", "Notes")));
        assert_eq!(app.object("api", "Notes"), None);
    }

    #[test]
    fn a_path_from_outside_has_to_be_listed() {
        let listed = with(r#"{"outside":["/mcp","/v1/","/files"]}"#).unwrap();
        for (path, yes) in [("/mcp", true), ("/mcp/x", true), ("/mcpx", false), ("/", false), ("/v1", false), ("/v1/a", true), ("/files", true), ("/start", false), ("/MCP", false)] {
            assert_eq!(listed.is_outside(path), yes, "{path}");
        }
        assert!(with(r#"{"outside":["/"]}"#).unwrap().is_outside("/a"));
        assert!(!with("{}").unwrap().is_outside("/") && !with(r#"{"outside":[]}"#).unwrap().is_outside("/"));
    }
}
