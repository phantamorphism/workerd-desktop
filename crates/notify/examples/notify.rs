//! Shows one notification and says what becomes of it, to try this by hand: `cargo run -p cell-notify --example notify`.

use std::time::Duration;

use cell_notify::{Notice, Notifier};

fn main() {
    cell_notify::init();
    let folder = std::env::args_os().nth(1).map_or_else(std::env::temp_dir, Into::into);
    let notifier = Notifier::new(folder, |key, button| println!("pressed {key} {button:?}"));
    let notice = Notice {
        key: "dev.example.timer/tea".into(), app: "Timer".into(), icon: None, title: "Tea is ready".into(), body: "4 minutes & <b>some</b> seconds".into(),
        buttons: vec![("more".into(), "1 more minute".into())], silent: false,
    };
    for _ in 0..30 {
        let said = notifier.show(notice.clone());
        println!("{said:?}");
        if said.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    std::thread::sleep(Duration::from_secs(20));
    notifier.remove(&notice.key);
    std::thread::sleep(Duration::from_secs(1));
}
