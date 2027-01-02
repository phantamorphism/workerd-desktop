//! Stands in for the part of a desktop that shows icons in a tray, so that a test can read and press one. It says
//! `{"items":[...]}` whenever that changes, and a line on stdin with an item's label presses that one. Linux only.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    use std::io::BufRead;
    use std::sync::mpsc;
    use std::time::Duration;

    use dbus::arg::{PropMap, RefArg, Variant};
    use dbus::blocking::LocalConnection;
    use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
    use dbus::channel::{MatchingReceiver, Sender};
    use dbus::message::MatchRule;

    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const ITEM: &str = "org.kde.StatusNotifierItem";
    const MENU: &str = "com.canonical.dbusmenu";
    const SOON: Duration = Duration::from_secs(1);

    let bus = LocalConnection::new_session().expect("a D-Bus session");
    bus.request_name(WATCHER, false, true, false).expect("the name of a tray");
    let (tell, told) = mpsc::channel::<(String, String)>();
    bus.start_receive(MatchRule::new_method_call(), Box::new(move |call, bus| {
        let answer = match call.member().as_deref() {
            Some("RegisterStatusNotifierItem") => {
                let what: String = call.read1().unwrap_or_default();
                let sender = call.sender().map(|s| s.to_string()).unwrap_or_default();
                // Some give their path, and others their name.
                let _ = tell.send(if what.starts_with('/') { (sender, what) } else { (what, "/StatusNotifierItem".into()) });
                call.method_return()
            }
            Some("Get") => call.method_return().append1(Variant(true)),
            Some("GetAll") => {
                let mut all = PropMap::new();
                all.insert("IsStatusNotifierHostRegistered".into(), Variant(Box::new(true)));
                all.insert("ProtocolVersion".into(), Variant(Box::new(0i32)));
                call.method_return().append1(all)
            }
            _ => call.method_return(),
        };
        let _ = bus.send(answer);
        true
    }));
    let (typed, lines) = mpsc::channel();
    std::thread::spawn(move || std::io::stdin().lock().lines().map_while(Result::ok).for_each(|l| drop(typed.send(l))));

    /// A menu's items below this one: number, label, whether it can be chosen, and a tick.
    fn walk(node: &dyn RefArg, depth: usize, out: &mut Vec<(i32, String, bool, Option<bool>)>) {
        let Some(mut parts) = node.as_iter() else { return };
        let (Some(id), Some(props), Some(children)) = (parts.next().and_then(RefArg::as_i64), parts.next(), parts.next()) else { return };
        let (mut label, mut enabled, mut tick, mut is_line) = (String::new(), true, None, false);
        let mut all = props.as_iter().into_iter().flatten();
        while let (Some(key), Some(value)) = (all.next(), all.next()) {
            let inner = value.as_iter().and_then(|mut v| v.next());
            let text = inner.and_then(RefArg::as_str).or_else(|| value.as_str());
            let number = inner.and_then(RefArg::as_i64).or_else(|| value.as_i64());
            match key.as_str() {
                Some("label") => label = text.unwrap_or_default().replace('_', ""),
                Some("enabled") => enabled = number != Some(0),
                Some("toggle-state") => tick = number.map(|n| n == 1),
                Some("type") => is_line = text == Some("separator"),
                _ => {}
            }
        }
        if depth > 0 {
            out.push((id as i32, if is_line { "-".into() } else { label }, enabled, tick));
        }
        for child in children.as_iter().into_iter().flatten() {
            walk(child.as_iter().and_then(|mut v| v.next()).unwrap_or(child), depth + 1, out);
        }
    }

    let (mut icons, mut said) = (Vec::<(String, String)>::new(), String::new());
    loop {
        let _ = bus.process(Duration::from_millis(100));
        icons.extend(told.try_iter());
        icons.dedup();
        let mut all = Vec::new();
        icons.retain(|(name, path)| {
            let item = bus.with_proxy(name.clone(), path.clone(), SOON);
            let Ok(menu) = item.get::<dbus::Path>(ITEM, "Menu") else { return false };
            // One that was taken away stays known, and isn't to be seen.
            if item.get::<String>(ITEM, "Status").is_ok_and(|s| s == "Passive") {
                return true;
            }
            let title: String = item.get(ITEM, "XAyatanaLabel").unwrap_or_default();
            let icon: String = item.get(ITEM, "IconName").unwrap_or_default();
            let at = bus.with_proxy(name.clone(), menu.to_string(), SOON);
            let _: Result<(bool,), _> = at.method_call(MENU, "AboutToShow", (0i32,));
            let got: Result<(u32, (i32, PropMap, Vec<Variant<Box<dyn RefArg>>>)), _> = at.method_call(MENU, "GetLayout", (0i32, -1i32, Vec::<String>::new()));
            let mut items = Vec::new();
            if let Ok((_, (_, _, children))) = got {
                children.iter().for_each(|c| walk(&c.0, 1, &mut items));
            }
            all.push((name.clone(), menu.to_string(), title, icon, items));
            true
        });
        let now = all.iter().map(|(_, _, title, icon, items)| {
            let items: Vec<_> = items.iter().map(|(_, label, enabled, tick)| format!("{{\"label\":{label:?},\"enabled\":{enabled},\"checked\":{}}}", tick.map_or("null".into(), |t| t.to_string()))).collect();
            format!("{{\"title\":{title:?},\"icon\":{icon:?},\"items\":[{}]}}", items.join(","))
        }).collect::<Vec<_>>().join(",");
        if now != said {
            println!("[{now}]");
            said = now;
        }
        for label in lines.try_iter() {
            for (name, menu, _, _, items) in &all {
                if let Some((id, ..)) = items.iter().find(|(_, l, ..)| *l == label) {
                    let data: Variant<Box<dyn RefArg>> = Variant(Box::new(0i32));
                    let _: Result<(), _> = bus.with_proxy(name.clone(), menu.clone(), SOON).method_call(MENU, "Event", (*id, "clicked", data, 0u32));
                }
            }
        }
    }
}
