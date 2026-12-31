//! Only metadata is fetched automatically; neither HTML nor URLs from the
//! release description are evaluated. A missing GitHub asset digest is fatal.
use super::Result;
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use std::time::Duration;

const API: &str = "https://api.github.com/repos/zmnsQ/clipline/releases/latest";
const MAX: u64 = 96 * 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

pub(super) struct Offer {
    pub version: String,
    url: String,
    size: u64,
    hash: String,
}

fn number(version: &str) -> Result<[u32; 3]> {
    let mut parts = version.split('.');
    let error = "版本号无效";
    let mut result = [0; 3];
    for item in &mut result {
        let part = parts.next().ok_or(error)?;
        *item = part.parse().map_err(|_| error)?;
        if item.to_string() != part {
            return Err(error);
        }
    }
    if parts.next().is_some() {
        return Err(error);
    }
    Ok(result)
}

fn select(bytes: &[u8], current: &str, platform: &str) -> Result<Option<Offer>> {
    let release: Release = serde_json::from_slice(bytes).map_err(|_| "版本信息无效")?;
    let Some(version) = release.tag_name.strip_prefix('v') else {
        return Ok(None);
    };
    if release.prerelease || release.draft || number(version)? <= number(current)? {
        return Ok(None);
    }
    let extension = if platform == "win32-x64" {
        "exe"
    } else {
        "zip"
    };
    let name = format!("Clipline-{version}-{platform}.{extension}");
    let file = release
        .assets
        .into_iter()
        .find(|a| a.name == name && (1..=MAX).contains(&a.size))
        .ok_or("暂无适配的更新包")?;
    let hash = file
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("更新包缺少校验信息")?
        .to_ascii_lowercase();
    Ok(Some(Offer {
        version: version.to_owned(),
        url: format!("https://github.com/zmnsQ/clipline/releases/download/v{version}/{name}"),
        size: file.size,
        hash,
    }))
}

fn github_asset(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && matches!(
                u.host_str(),
                Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            )
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && u.fragment().is_none()
    })
}

fn fetch(url: &str, limit: u64, download: bool) -> Result<Vec<u8>> {
    #[allow(deprecated, reason = "Use Clipline's existing ring provider")]
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
        .build();
    let client = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(if download { 180 } else { 12 })))
        .build()
        .new_agent();
    let get = |url: &str| {
        client
            .get(url)
            .header(
                "User-Agent",
                concat!("Clipline/", env!("CARGO_PKG_VERSION")),
            )
            .call()
            .map_err(|_| "无法连接 GitHub")
    };
    let mut response = get(url)?;
    if download && matches!(response.status().as_u16(), 302 | 307) {
        let next = response
            .headers()
            .get("Location")
            .and_then(|v| v.to_str().ok())
            .filter(|s| github_asset(s))
            .ok_or("更新来源不可信")?;
        response = get(next)?;
    }
    if response.status().as_u16() != 200 {
        return Err("GitHub 更新暂不可用");
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| "下载失败或文件过大")
}

pub(super) fn check(platform: &str) -> Result<Option<Offer>> {
    select(
        &fetch(API, 1024 * 1024, false)?,
        env!("CARGO_PKG_VERSION"),
        platform,
    )
}

impl Offer {
    pub fn download(&self) -> Result<Vec<u8>> {
        self.verify(fetch(&self.url, self.size, true)?)
    }
    fn verify(&self, data: Vec<u8>) -> Result<Vec<u8>> {
        let hex: String = digest(&SHA256, &data)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if data.len() as u64 != self.size || hex != self.hash {
            return Err("更新校验失败");
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_strict_stable_newer_exact_platform_and_intact_bytes() {
        let mut j = serde_json::json!({"draft":false,"prerelease":false,"tag_name":"v1.10.0","assets":[{"name":"Clipline-1.10.0-win32-x64.exe","size":3,"digest":"sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]});
        let offer = |j: &serde_json::Value, current, platform| {
            select(j.to_string().as_bytes(), current, platform)
        };
        let a = offer(&j, "1.9.9", "win32-x64").unwrap().unwrap();
        assert!(a.verify(b"abc".to_vec()).is_ok());
        assert!(a.verify(b"abd".to_vec()).is_err());
        assert!(a.verify(b"ab".to_vec()).is_err());
        assert!(offer(&j, "1.9.9", "darwin-arm64").is_err());
        assert!(offer(&j, "1.10.0", "win32-x64").unwrap().is_none());
        assert!(offer(&j, "2.0.0", "win32-x64").unwrap().is_none());
        j["assets"][0]["digest"] = serde_json::Value::Null;
        assert!(offer(&j, "1.9.9", "win32-x64").is_err());
        j["prerelease"] = true.into();
        assert!(offer(&j, "1.9.9", "win32-x64").unwrap().is_none());
        for s in ["1.02.3", "2.0", "1.2.3-beta", "1.2.3/evil", "1.2.3.4"] {
            assert!(number(s).is_err());
        }
    }
    #[test]
    fn rejects_untrusted_redirects() {
        assert!(github_asset(
            "https://release-assets.githubusercontent.com/download?token=x"
        ));
        for u in [
            "http://objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com.evil/a",
            "https://user@objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com:8080/a",
            "file:///tmp/evil",
        ] {
            assert!(!github_asset(u));
        }
    }
}
