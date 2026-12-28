//! Which app does a name refer to.
//!
//! The Mac client matches an app by its filename, its bundle identifier,
//! its Info.plist name and its localized names
//! (`app/Sources/FreefallClient/ApplicationNames.swift`). Windows has the
//! same kind of names, spread over several places:
//!
//! - the Start menu shortcut's own file name (`微信.lnk`, `Firefox.lnk`);
//! - the executable the shortcut points at (`Weixin.exe`, `firefox.exe`);
//! - the executable's published name (`ProductName`: `Weixin`, `Firefox`,
//!   `Google Chrome`, `GitHub Desktop`);
//! - the name the installed program published (`DisplayName`: `微信`).
//!
//! A brain that writes `open "WeChat"` must find the app a user calls
//! 微信, and one that writes `open "微信"` must find it too: the same
//! app under either of its names. Only an exact match counts, and two
//! apps that answer to the same name are never guessed between.
//!
//! An app also has ONE name of its own, the one the user calls it and
//! the one both `open` and `client.state` report: the name it shows in
//! the Start menu. The brain compares those two (its `same_app`), so
//! they must speak the same word or it would refuse to believe that the
//! app it opened is in front.

/// One name an app answers to, and where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The path to open: the executable the shortcut points at.
    pub path: String,
    /// The names this app answers to.
    pub names: Vec<String>,
    /// The name the user calls this app, and the one both `open` and
    /// `client.state` report.
    pub display: String,
    /// True when the app was already running (the Mac client prefers a
    /// running app, so `open` switches to it instead of starting a second
    /// copy).
    pub running: bool,
}

/// The names of one app, lowercased and without the extensions Windows
/// adds, so "WeChat", "wechat.exe" and "WeChat.exe" are one name.
pub fn normalize(name: &str) -> String {
    let trimmed = name.trim().trim_matches('"').trim();
    let lower = trimmed.to_lowercase();
    let stripped = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".lnk"))
        .unwrap_or(&lower);
    stripped.trim().to_string()
}

/// Does the query name this candidate? An exact match on any of its
/// names, the way the Mac client compares names.
pub fn matches(query: &str, candidate: &Candidate) -> bool {
    let want = normalize(query);
    !want.is_empty() && candidate.names.iter().any(|name| normalize(name) == want)
}

/// The one candidate a name names, or None.
///
/// The name the user would say is the name on screen, so a candidate
/// whose display name is exactly the query wins over one that only
/// answers to it in another name: `open "Firefox"` is the browser, not
/// its private window, which shows up as "Firefox 隐私浏览".
///
/// Then a running app wins over an installed one (the Mac client looks
/// for a running app first, so `open` switches to the window that is
/// already there). Among the rest, a single candidate wins; two that
/// answer to the same name are never guessed between, exactly as on
/// the Mac.
pub fn choose<'a>(query: &str, candidates: &'a [Candidate]) -> Option<&'a Candidate> {
    let hits: Vec<&Candidate> = candidates.iter().filter(|c| matches(query, c)).collect();
    if hits.is_empty() {
        return None;
    }
    let named: Vec<&Candidate> = hits
        .iter()
        .copied()
        .filter(|c| normalize(&c.display) == normalize(query))
        .collect();
    if named.len() == 1 {
        return Some(named[0]);
    }
    let running: Vec<&Candidate> = hits.iter().copied().filter(|c| c.running).collect();
    if running.len() == 1 {
        return Some(running[0]);
    }
    (hits.len() == 1).then_some(hits[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(path: &str, names: &[&str], running: bool) -> Candidate {
        named(path, names, names.first().copied().unwrap_or_default(), running)
    }

    fn named(path: &str, names: &[&str], display: &str, running: bool) -> Candidate {
        Candidate {
            path: path.into(),
            names: names.iter().map(|n| (*n).into()).collect(),
            display: display.into(),
            running,
        }
    }

    #[test]
    fn a_name_matches_an_app_by_any_of_its_names() {
        let weixin = candidate(
            r"C:\Program Files\Tencent\Weixin\Weixin.exe",
            &["微信", "Weixin", "Weixin.exe"],
            false,
        );
        assert!(matches("微信", &weixin));
        assert!(matches("weixin", &weixin));
        assert!(matches("Weixin.exe", &weixin));
        assert!(matches("WEIXIN", &weixin));
        assert!(!matches("wechat", &weixin), "a different name is a different app");
        assert!(!matches("", &weixin));
    }

    #[test]
    fn a_running_app_wins_over_an_installed_one() {
        let installed = candidate(r"C:\Program Files\Tencent\Weixin\Weixin.exe", &["Weixin"], false);
        let running = candidate(r"C:\Program Files\Tencent\Weixin\Weixin.exe", &["Weixin"], true);
        let both = vec![installed, running.clone()];
        assert_eq!(choose("Weixin", &both), Some(&running));
    }

    #[test]
    fn two_installed_apps_with_the_same_name_are_never_guessed_between() {
        let one = candidate(r"C:\A\Chat.exe", &["Chat"], false);
        let other = candidate(r"C:\B\Chat.exe", &["Chat"], false);
        assert_eq!(choose("Chat", &[one.clone(), other.clone()]), None);
        assert_eq!(choose("Chat", &[one.clone()]), Some(&one));
    }

    #[test]
    fn a_name_no_app_answers_to_resolves_to_nothing() {
        let weixin = candidate(r"C:\Weixin.exe", &["Weixin"], false);
        assert_eq!(choose("Firefox", &[weixin]), None);
    }

    #[test]
    fn the_name_on_screen_wins_over_another_name_the_app_answers_to() {
        // "Firefox" is the browser; "Firefox 隐私浏览" is its private
        // window, which answers to the name too. The one the user says
        // is the one meant.
        let browser = candidate(
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            &["Firefox", "firefox"],
            false,
        );
        let private = named(
            r"C:\Program Files\Mozilla Firefox\private_browsing.exe",
            &["Firefox", "Firefox 隐私浏览"],
            "Firefox 隐私浏览",
            false,
        );
        let both = vec![private, browser.clone()];
        assert_eq!(choose("Firefox", &both), Some(&browser));
    }

    #[test]
    fn a_running_app_wins_when_no_entry_carries_the_name() {
        let installed = candidate(r"C:\A\Chat.exe", &["Chat"], false);
        let running = candidate(r"C:\B\Chat.exe", &["Chat"], true);
        let both = vec![installed, running.clone()];
        assert_eq!(choose("Chat", &both), Some(&running));
    }

    #[test]
    fn names_normalize_the_way_windows_spell_them() {
        assert_eq!(normalize("WeChat.exe"), "wechat");
        assert_eq!(normalize("WeChat.lnk"), "wechat");
        assert_eq!(normalize("  \"微信\"  "), "微信");
        assert_eq!(normalize(".EXE"), "");
    }
}

