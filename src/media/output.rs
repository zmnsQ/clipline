//! Map an active macOS output client to its user-facing player. A running
//! application or the name of the foreground window isn't a playback signal.
use super::Track;

const WEB: &str = "网页媒体";

// Bundle identifiers may include a channel, a sandbox suffix or a nested
// renderer (e.g. com.google.Chrome.helper). Match complete components.
const PLAYERS: &[(&str, &str)] = &[
    ("com.bilibili.bilibilipc", "哔哩哔哩"),
    ("com.bilibili.bilibili", "哔哩哔哩"),
    ("tv.danmaku.bilibilihd", "哔哩哔哩"),
    ("tv.danmaku.bili", "哔哩哔哩"),
    ("com.google.chrome", "Google Chrome"),
    ("org.chromium.chromium", "Chromium"),
    ("com.apple.safari", "Safari"),
    (
        "com.apple.safaritechnologypreview",
        "Safari Technology Preview",
    ),
    ("com.microsoft.edgemac", "Microsoft Edge"),
    ("org.mozilla.firefox", "Firefox"),
    ("com.brave.browser", "Brave Browser"),
    ("company.thebrowser.browser", "Arc"),
    ("com.operasoftware.opera", "Opera"),
    ("com.vivaldi.vivaldi", "Vivaldi"),
    ("com.kagi.kagimac", "Orion"),
    ("app.zen-browser.zen", "Zen"),
    ("com.apple.quicktimeplayerx", "QuickTime Player"),
    ("com.colliderli.iina", "IINA"),
    ("org.videolan.vlc", "VLC"),
    ("io.mpv", "mpv"),
    ("com.apple.music", "音乐"),
    ("com.spotify.client", "Spotify"),
];

pub(super) fn player(bundle: &str, path: &str) -> Option<&'static str> {
    let bundle = bundle.to_ascii_lowercase();
    let matches = |id: &str| {
        bundle
            .strip_prefix(id)
            .is_some_and(|s| s.is_empty() || s.starts_with('.'))
    };
    if let Some((_, name)) = PLAYERS.iter().find(|(id, _)| matches(id)) {
        return Some(name);
    }
    // Electron and Chromium can give the audio service a different bundle ID
    // from its host. Use the outer .app only, never its command line or URLs.
    if let Some((outer, _)) = path.split_once(".app/Contents/") {
        let name = outer.rsplit('/').next()?;
        if name.eq_ignore_ascii_case("bilibili") {
            return Some("哔哩哔哩");
        }
        if let Some((_, label)) = PLAYERS
            .iter()
            .find(|(_, label)| name.eq_ignore_ascii_case(label))
        {
            return Some(label);
        }
    }
    // WebKit XPC services are shared by Safari and embedded web players.
    // Don't attribute a detached service to whatever browser happens to be open.
    (matches("com.apple.webkit.gpu") || matches("com.apple.webkit.webcontent")).then_some(WEB)
}

pub(super) struct Source {
    pub label: &'static str,
    pub foreground: bool,
    pub pid: i32,
}

impl Source {
    fn key(&self) -> String {
        format!("output\0{}\0{}", self.pid, self.label)
    }

    // Prefer an active foreground player, then keep an existing player
    // stable when the system changes the order of its audio clients.
    pub fn priority(&self, previous: Option<&str>) -> (bool, bool, bool) {
        (
            self.foreground,
            self.label != WEB,
            previous.is_some_and(|s| s == self.key()),
        )
    }

    pub fn track(&self) -> Track {
        Track {
            key: self.key(),
            title: String::new(),
            source: self.label.into(),
            artist: String::new(),
            image: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_players_and_browser_audio_helpers_resolve_to_their_hosts() {
        for (id, name) in [
            ("com.bilibili.bilibiliPC", "哔哩哔哩"),
            ("com.bilibili.bilibiliPC.helper.Renderer", "哔哩哔哩"),
            ("com.google.Chrome.helper", "Google Chrome"),
            ("com.microsoft.edgemac.helper", "Microsoft Edge"),
            ("org.mozilla.firefox", "Firefox"),
            ("com.apple.Safari", "Safari"),
            ("com.apple.WebKit.GPU", WEB),
            ("com.apple.WebKit.WebContent.CaptivePortal", WEB),
        ] {
            assert_eq!(player(id, ""), Some(name));
        }
        assert_eq!(
            player(
                "",
                "/Applications/哔哩哔哩.app/Contents/Frameworks/Helper.app/Contents/MacOS/Helper"
            ),
            Some("哔哩哔哩")
        );
        assert_eq!(
            player(
                "other.helper",
                "/Applications/Google Chrome.app/Contents/MacOS/Helper"
            ),
            Some("Google Chrome")
        );
        for id in [
            "com.apple.systemsoundserverd",
            "com.apple.Finder",
            "com.google.ChromeImpostor",
            "com.clipline.desktop",
            "",
        ] {
            assert_eq!(player(id, ""), None);
        }
    }

    #[test]
    fn missing_title_still_yields_a_card_and_source_switches_are_stable() {
        let mut app = Source {
            label: "哔哩哔哩",
            pid: 28,
            foreground: false,
        };
        let key = app.track().key;
        let card = app.track().prepare();
        assert_eq!(card.title, "哔哩哔哩");
        assert_eq!(card.detail, "正在播放");
        let mut second = Source {
            label: "Safari",
            pid: 16,
            foreground: false,
        };
        assert!(app.priority(Some(&key)) > second.priority(Some(&key)));
        second.foreground = true;
        assert!(app.priority(Some(&key)) < second.priority(Some(&key)));
        app.pid = 29;
        assert_ne!(key, app.track().key);
    }
}
