//! Which app does a name name? A live probe of this computer's apps.
//!
//! It is a probe, not a test: the names it finds depend on the machine it
//! runs on. It is how the resolver is checked against the real Start
//! menu, the real registry and the real running processes.
//!
//! Run with:
//! cargo test -p freefall-windows --test appindex_probe -- --ignored --nocapture

#[test]
#[ignore]
fn probe_the_apps_of_this_computer() {
    // COM is needed to read a shortcut's target.
    freefall_windows::win::init().expect("COM and DPI awareness");
    let candidates = freefall_windows::win::appindex::candidates();
    println!("candidates: {}", candidates.len());
    for name in [
        "微信",
        "Weixin",
        "WeChat",
        "GitHub",
        "GitHub Desktop",
        "Firefox",
        "Chrome",
        "Google Chrome",
        "Notepad",
        "Typora",
    ] {
        let hit = freefall_windows::apnames::choose(name, &candidates);
        match hit {
            Some(app) => println!(
                "{name:>16} -> {:<58} display={:?} names={:?}",
                app.path, app.display, app.names
            ),
            None => println!("{name:>16} -> (no match)"),
        }
    }
    println!("--- every app, by the name the user calls it ---");
    let mut rows: Vec<_> = candidates.iter().map(|c| (c.display.clone(), c.path.clone())).collect();
    rows.sort();
    for (name, path) in rows {
        println!("  {name:<34} {path}");
    }
}

