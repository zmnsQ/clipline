//! macOS WebKit's desktop default ends after "(KHTML, like Gecko)".
//! Some browser-version checks require both the Version and Safari products.
//! Keep the system engine's own UA prefix, and append the installed release.
#[cfg(target_os = "macos")]
pub(super) fn application_name() -> Option<String> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSBundle, NSString, ns_string};

    // Resolve Safari without launching it or accessing any browsing data.
    // On recent macOS the app may be in a separately updated system volume.
    let id = ns_string!("com.apple.Safari");
    let bundle = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(id)
        .and_then(|url| NSBundle::bundleWithURL(&url))
        .or_else(|| NSBundle::bundleWithPath(ns_string!("/Applications/Safari.app")))?;
    let value = bundle.objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))?;
    suffix(&value.downcast_ref::<NSString>()?.to_string())
}

fn suffix(release: &str) -> Option<String> {
    // Only a numeric product version can become part of a request header.
    // If it is unavailable, leave the platform default intact.
    let mut parts = release.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let valid = |p: &str| (1..=3).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit());
    if !valid(major)
        || !valid(minor)
        || major.starts_with('0')
        || release.len() > 20
        || !parts.all(valid)
    {
        return None;
    }
    // 605.1.15 is the frozen compatibility token used by desktop WebKit
    // (WebCore/platform/mac/UserAgentMac.mm), not a hardcoded Safari release.
    Some(format!("Version/{major}.{minor} Safari/605.1.15"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_webkit_advertises_the_installed_safari_version_before_loading() {
        let prefix = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
        let parsed = |ua: &str| {
            let (_, tail) = ua.split_once(" Version/")?;
            let (version, _) = tail.split_once(" Safari/")?;
            version.split('.').next()?.parse::<u32>().ok()
        };
        assert_eq!(parsed(prefix), None);
        for (release, major) in [("16.6.1", 16), ("18.5", 18), ("26.2.3", 26)] {
            let ua = format!("{prefix} {}", suffix(release).unwrap());
            assert_eq!(parsed(&ua), Some(major));
        }
    }

    #[test]
    fn unreadable_releases_keep_the_engine_default() {
        for release in [
            "",
            "0.0",
            "26",
            "17.x",
            "18.0.",
            "18.1\r\nX: y",
            "19.0 beta",
        ] {
            assert!(suffix(release).is_none());
        }
    }
}
