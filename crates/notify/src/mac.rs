//! macOS: its notification center. That only takes notifications from an app, a bundle with a signature of its own, and
//! Cell is often a bare program in a folder. So a small app beside Cell's data shows them, which is this same program
//! over again. Where Cell or a published app is a bundle already, it's started from in there, and has its name.
//!
//! The two talk in lines of JSON, and the small one ends when the other does.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Instant, UNIX_EPOCH};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{NSArray, NSError, NSObject, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction, UNNotificationActionOptions, UNNotificationCategory,
    UNNotificationCategoryOptions, UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use serde::{Deserialize, Serialize};

use crate::{Ask, Notice, Pressed};

/// The word that starts this program as the one that shows them.
pub const NOTIFIER: &str = "notifier";

#[derive(Serialize, Deserialize)]
enum To {
    Show(u64, Notice),
    Remove(String),
}

#[derive(Serialize, Deserialize)]
enum From {
    /// The one with this number shows, or why not.
    Shown(u64, Option<String>),
    Pressed(String, Option<String>),
}

// --- Cell's side ---

const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.example.cell.notifications</string>
  <key>CFBundleName</key><string>Cell</string>
  <key>CFBundleDisplayName</key><string>Cell</string>
  <key>CFBundleExecutable</key><string>Cell</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>LSMinimumSystemVersion</key><string>13.5</string>
  <key>LSUIElement</key><true/>
</dict></plist>
"#;

/// The program to start: this one where it's in an app, and otherwise a copy in an app that's made for it.
fn program(folder: &Path) -> Result<PathBuf, String> {
    let this = std::env::current_exe().map_err(|e| e.to_string())?;
    if this.parent().is_some_and(|p| p.ends_with("Contents/MacOS")) {
        return Ok(this);
    }
    let app = folder.join("Cell.app");
    let (made, program) = (app.join("Contents/Resources/made-from"), app.join("Contents/MacOS/Cell"));
    let about = fs::metadata(&this).map_err(|e| e.to_string())?;
    let when = about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    let from = format!("{} {} {}", this.display(), about.len(), when.as_millis());
    if fs::read_to_string(&made).is_ok_and(|m| m == from) && program.exists() {
        return Ok(program);
    }
    let at = |e: std::io::Error| format!("{}: {e}", app.display());
    let _ = fs::remove_dir_all(&app);
    fs::create_dir_all(app.join("Contents/MacOS")).and_then(|()| fs::create_dir_all(app.join("Contents/Resources"))).map_err(at)?;
    fs::copy(&this, &program).map_err(at)?;
    fs::write(app.join("Contents/Info.plist"), PLIST).map_err(at)?;
    fs::write(app.join("Contents/Resources/icon.icns"), include_bytes!("../../manager/icons/icon.icns")).map_err(at)?;
    // It's in the signature, so it has to be there before that.
    fs::write(&made, from).map_err(at)?;
    let signed = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output().map_err(|e| format!("codesign: {e}"))?;
    if !signed.status.success() {
        let _ = fs::remove_dir_all(&app);
        return Err(format!("the app that shows notifications can't be signed: {}", String::from_utf8_lossy(&signed.stderr).trim()));
    }
    // macOS takes notifications only from apps that it knows of, and it doesn't look in this folder by itself.
    let _ = Command::new("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister").arg("-f").arg(&app).output();
    // It takes a moment to be known everywhere, and who asks before that hears no for as long as it runs.
    thread::sleep(std::time::Duration::from_millis(1500));
    Ok(program)
}

type Waiting = Arc<Mutex<HashMap<u64, Sender<Result<(), String>>>>>;

/// The other program, and who waits for a word from it.
struct Runs {
    child: Child,
    waiting: Waiting,
}

impl Runs {
    fn start(folder: &Path, pressed: &Pressed) -> Result<Self, String> {
        let program = program(folder)?;
        let mut child = Command::new(&program).arg(NOTIFIER).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", program.display()))?;
        let (from, waiting, tell) = (child.stdout.take().expect("piped"), Waiting::default(), pressed.clone());
        let here = waiting.clone();
        thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                match serde_json::from_str(&line) {
                    Ok(From::Shown(n, problem)) => {
                        if let Some(to) = here.lock().unwrap().remove(&n) {
                            let _ = to.send(problem.map_or(Ok(()), Err));
                        }
                    }
                    Ok(From::Pressed(key, button)) => tell(key, button),
                    Err(_) => {}
                }
            }
            // It ended, so whoever waits hears so at once.
            here.lock().unwrap().clear();
        });
        Ok(Self { child, waiting })
    }

    fn say(&mut self, what: &To) -> std::io::Result<()> {
        let mut line = serde_json::to_string(what)?;
        line.push('\n');
        self.child.stdin.as_mut().expect("piped").write_all(line.as_bytes())
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        // That's how it knows.
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

pub fn work(folder: &Path, asks: &Receiver<Ask>, pressed: &Pressed) {
    let (mut runs, mut n) = (None::<Runs>, 0);
    for ask in asks {
        if runs.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))) {
            runs = None;
        }
        match ask {
            Ask::Show(notice, to) => {
                if runs.is_none() {
                    match Runs::start(folder, pressed) {
                        Ok(r) => runs = Some(r),
                        Err(e) => {
                            let _ = to.send(Err(e));
                            continue;
                        }
                    }
                }
                let r = runs.as_mut().expect("it runs");
                n += 1;
                r.waiting.lock().unwrap().insert(n, to);
                if r.say(&To::Show(n, *notice)).is_err() {
                    r.waiting.lock().unwrap().remove(&n);
                }
            }
            Ask::Remove(key) => {
                if let Some(r) = &mut runs {
                    let _ = r.say(&To::Remove(key));
                }
            }
        }
    }
}

// --- The program that shows them ---

fn say(what: &From) {
    let mut line = serde_json::to_string(what).unwrap_or_default();
    line.push('\n');
    // Nobody to hear it means that Cell is gone, and then this ends too.
    let _ = std::io::stdout().write_all(line.as_bytes());
}

define_class!(
    // SAFETY: NSObject has no rules for classes below it, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Hears;

    unsafe impl NSObjectProtocol for Hears {}

    unsafe impl UNUserNotificationCenterDelegate for Hears {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _: &UNUserNotificationCenter, _: &UNNotification, done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            let (key, action) = (response.notification().request().identifier().to_string(), response.actionIdentifier().to_string());
            match action.strip_prefix("button/") {
                Some(button) => say(&From::Pressed(key, Some(button.to_owned()))),
                None if action == "com.apple.UNNotificationDefaultActionIdentifier" => say(&From::Pressed(key, None)),
                None => {}
            }
            done.call(());
        }
    }
);

impl Hears {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(());
        // SAFETY: it's NSObject's own init.
        unsafe { msg_send![super(this), init] }
    }
}

/// Every set of buttons has to be known by a name before one shows with them. The sets so far stay, since those that
/// show already need theirs.
fn category(center: &UNUserNotificationCenter, known: &mut Vec<Retained<UNNotificationCategory>>, buttons: &[(String, String)]) -> Retained<NSString> {
    let name = NSString::from_str(&serde_json::to_string(buttons).unwrap_or_default());
    if !buttons.is_empty() && !known.iter().any(|c| c.identifier() == name) {
        let actions: Vec<_> = buttons
            .iter()
            .map(|(id, label)| UNNotificationAction::actionWithIdentifier_title_options(&NSString::from_str(&format!("button/{id}")), &NSString::from_str(label), UNNotificationActionOptions::empty()))
            .collect();
        known.push(UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(&name, &NSArray::from_retained_slice(&actions), &NSArray::new(), UNNotificationCategoryOptions::empty()));
        center.setNotificationCategories(&NSSet::from_retained_slice(known));
    }
    name
}

fn why(e: *mut NSError) -> Option<String> {
    // SAFETY: the system gives an error that lives as long as the call, or nothing.
    unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string())
}

fn show(center: &UNUserNotificationCenter, known: &mut Vec<Retained<UNNotificationCategory>>, n: u64, notice: &Notice) {
    let text = NSString::from_str;
    let content = UNMutableNotificationContent::new();
    content.setTitle(&text(&notice.title));
    content.setBody(&text(&notice.body));
    // The picture is Cell's own, and the title is the app's to write. So this says whose it is.
    if std::env::current_exe().is_ok_and(|p| p.ends_with("Cell.app/Contents/MacOS/Cell")) {
        content.setSubtitle(&text(&notice.app));
    }
    content.setThreadIdentifier(&text(&notice.app));
    content.setCategoryIdentifier(&category(center, known, &notice.buttons));
    if !notice.silent {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&text(&notice.key), &content, None);
    let add = move |center: &UNUserNotificationCenter| {
        let done = RcBlock::new(move |e: *mut NSError| say(&From::Shown(n, why(e))));
        center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    };
    // The first time, the system asks whoever is there, and that can take a while. It answers at once after that. Once
    // Cell has given up on it, it isn't to show either.
    let since = Instant::now();
    let asked = RcBlock::new(move |yes: Bool, e: *mut NSError| {
        if yes.as_bool() && since.elapsed() >= crate::PATIENCE {
            say(&From::Shown(n, Some("it was too late for this one".into())));
        } else if yes.as_bool() {
            add(&UNUserNotificationCenter::currentNotificationCenter());
        } else {
            say(&From::Shown(n, Some(why(e).unwrap_or_else(|| "macOS doesn't let Cell show notifications. Allow it in System Settings, under Notifications".into()))));
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &asked);
}

pub fn notifier() -> ! {
    let main = MainThreadMarker::new().expect("this is the main thread");
    let app = NSApplication::sharedApplication(main);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let hears = Hears::new(main);
    center.setDelegate(Some(ProtocolObject::from_ref(&*hears)));
    thread::spawn(|| {
        let (center, mut known) = (UNUserNotificationCenter::currentNotificationCenter(), Vec::new());
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            match serde_json::from_str(&line) {
                Ok(To::Show(n, notice)) => show(&center, &mut known, n, &notice),
                Ok(To::Remove(key)) => center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&[NSString::from_str(&key)])),
                Err(_) => {}
            }
        }
        // Cell has ended, and nobody would hear of a press any more.
        center.removeAllDeliveredNotifications();
        thread::sleep(std::time::Duration::from_millis(200));
        std::process::exit(0);
    });
    app.run();
    std::process::exit(0)
}
