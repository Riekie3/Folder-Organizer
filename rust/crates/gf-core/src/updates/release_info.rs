//! Port of `Core/Updates/ReleaseInfo.cs`.
//!
//! Reads GitHub's "latest release" answer, picks the installer and its
//! `SHA256SUMS.txt` asset when they come from this repository, and checks a
//! downloaded installer against the checksum list.

use std::fmt;
use std::io::{self, Read};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// `.NET` `System.Version` as far as [`ReleaseInfo`] uses it: up to four
/// non-negative `Int32` components; `build` and `revision` are `-1` when the
/// parsed text did not give them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    major: i32,
    minor: i32,
    build: i32,
    revision: i32,
}

impl Version {
    pub fn major(&self) -> i32 {
        self.major
    }

    pub fn minor(&self) -> i32 {
        self.minor
    }

    pub fn build(&self) -> i32 {
        self.build
    }

    pub fn revision(&self) -> i32 {
        self.revision
    }

    /// `Version.TryParse`: two to four dot-separated components, each a
    /// non-negative `Int32` with optional surrounding whitespace and leading
    /// sign (like `int.TryParse` with `NumberStyles.Integer`).
    pub fn try_parse(text: &str) -> Option<Version> {
        let components: Vec<&str> = text.split('.').collect();
        if !(2..=4).contains(&components.len()) {
            return None;
        }
        let mut values = [-1i32; 4];
        for (index, component) in components.iter().enumerate() {
            let value: i32 = component.trim().parse().ok()?;
            if value < 0 {
                return None;
            }
            values[index] = value;
        }
        Some(Version {
            major: values[0],
            minor: values[1],
            build: values[2],
            revision: values[3],
        })
    }

    /// `Version.ToString(3)`: `major.minor.build`.
    fn text_3(&self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.build)
    }
}

/// `Version.ToString()`: the components the version defines.
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)?;
        if self.build >= 0 {
            write!(f, ".{}", self.build)?;
        }
        if self.revision >= 0 {
            write!(f, ".{}", self.revision)?;
        }
        Ok(())
    }
}

/// A published release that can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: Version,
    /// `html_url`: the release page.
    pub page: String,
    /// The installer asset's `browser_download_url`.
    pub installer: String,
    /// The `SHA256SUMS.txt` asset's `browser_download_url`.
    pub checksums: String,
    pub installer_size: i64,
}

impl ReleaseInfo {
    pub const REPOSITORY: &'static str = "Riekie3/Folder-Organizer";
    pub const CHECKSUMS_NAME: &'static str = "SHA256SUMS.txt";

    /// A release asset larger than this is not one of ours.
    pub const MAX_INSTALLER_BYTES: i64 = 200 * 1024 * 1024;

    pub const LATEST_RELEASE_API: &'static str =
        "https://api.github.com/repos/Riekie3/Folder-Organizer/releases/latest";

    /// `Version.ToString(3)`, e.g. `"1.4.0"`.
    pub fn version_text(&self) -> String {
        self.version.text_3()
    }

    /// `GlassFolders-Setup-v1.4.0.exe`.
    pub fn installer_name(&self) -> String {
        Self::name_for(&self.version)
    }

    fn name_for(version: &Version) -> String {
        format!("GlassFolders-Setup-v{}.exe", version.text_3())
    }

    /// Reads GitHub's "latest release" answer. `None` when it is a draft or
    /// pre-release, has no version tag, or does not carry both the installer
    /// and its checksums from this repository.
    pub fn parse(json: &str) -> Option<ReleaseInfo> {
        let root: Value = serde_json::from_str(json).ok()?;
        let root = root.as_object()?;

        if required_bool(root, "draft")? || required_bool(root, "prerelease")? {
            return None;
        }
        let tag = string_or_null(root.get("tag_name")?)?;
        let version = Self::parse_tag(tag?)?;

        let installer_name = Self::name_for(&version);
        let mut installer: Option<String> = None;
        let mut checksums: Option<String> = None;
        let mut size: i64 = 0;
        for asset in root.get("assets")?.as_array()? {
            let asset = asset.as_object()?;
            let name = string_or_null(asset.get("name")?)?;
            let download_url = string_or_null(asset.get("browser_download_url")?)?;
            let Some(link) = release_link(download_url) else {
                continue;
            };

            if name.is_some_and(|name| eq_ignore_case(name, &installer_name)) {
                installer = Some(link);
                size = asset.get("size")?.as_i64()?;
            } else if name == Some(Self::CHECKSUMS_NAME) {
                checksums = Some(link);
            }
        }

        let installer = installer?;
        let checksums = checksums?;
        if size <= 0 || size > Self::MAX_INSTALLER_BYTES {
            return None;
        }
        let page_text = string_or_null(root.get("html_url")?)?;
        let page = release_link(page_text)?;
        Some(ReleaseInfo {
            version,
            page,
            installer,
            checksums,
            installer_size: size,
        })
    }

    /// `"v1.4.0"` or `"1.4.0"`. Anything else, such as `"v1.4.0-beta"` or a
    /// version with a fourth component, is not offered.
    pub fn parse_tag(tag: &str) -> Option<Version> {
        let text = tag.strip_prefix('v').unwrap_or(tag);
        let version = Version::try_parse(text)?;
        (version.build >= 0 && version.revision < 0).then_some(version)
    }

    /// True when this release is newer than `current` (Build treated as 0
    /// when the running build does not define it).
    pub fn is_newer_than(&self, current: &Version) -> bool {
        self.version
            > Version {
                major: current.major,
                minor: current.minor,
                build: current.build.max(0),
                revision: -1,
            }
    }

    /// True when `file` (read from its current position) has the hash the
    /// checksum list gives for the installer. The first line naming the
    /// installer decides, as in C#.
    pub fn matches(&self, checksum_list: &str, file: &mut impl Read) -> io::Result<bool> {
        let installer_name = self.installer_name();
        for line in checksum_list
            .split('\n')
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let Some((hash, rest)) = line.split_once(' ') else {
                continue;
            };
            let name = rest.trim().trim_start_matches('*');
            if !eq_ignore_case(name, &installer_name) {
                continue;
            }

            let mut hasher = Sha256::new();
            let mut buffer = [0u8; 8192];
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
            let actual = format!("{:x}", hasher.finalize());
            return Ok(actual.eq_ignore_ascii_case(hash.trim()));
        }
        Ok(false)
    }
}

fn required_bool(object: &Map<String, Value>, key: &str) -> Option<bool> {
    object.get(key)?.as_bool()
}

/// `Some(None)` for JSON `null`, `Some(Some(text))` for a string, `None` for
/// any other JSON type (`GetString()` throws `InvalidOperationException`).
fn string_or_null(value: &Value) -> Option<Option<&str>> {
    match value {
        Value::String(text) => Some(Some(text.as_str())),
        Value::Null => Some(None),
        _ => None,
    }
}

/// C# `ReleaseLink`: an absolute `https://github.com` URL whose path starts
/// with `/<Repository>/releases/` (case-insensitive). The URL text is kept
/// as given.
fn release_link(text: Option<&str>) -> Option<String> {
    let text = text?;
    let (scheme, rest) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];

    // `Uri.Host` drops any user info and port.
    let host_port = match authority.rfind('@') {
        Some(index) => &authority[index + 1..],
        None => authority,
    };
    let host = match host_port.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|byte| byte.is_ascii_digit()) => host,
        _ => host_port,
    };
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }

    let path_and_more = &rest[authority_end..];
    let path_end = path_and_more
        .find(['?', '#'])
        .unwrap_or(path_and_more.len());
    let path = &path_and_more[..path_end];
    let prefix = format!("/{}/releases/", ReleaseInfo::REPOSITORY);
    if path.len() < prefix.len()
        || !path.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    {
        return None;
    }
    Some(text.to_owned())
}

/// `StringComparison.OrdinalIgnoreCase`, approximated by lowercasing (the
/// names compared here are ASCII).
fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const BASE: &str = "https://github.com/Riekie3/Folder-Organizer/releases";

    struct ReleaseJson {
        tag: &'static str,
        draft: bool,
        prerelease: bool,
        installer: &'static str,
        host: &'static str,
        size: i64,
        sums: bool,
    }

    impl Default for ReleaseJson {
        fn default() -> Self {
            Self {
                tag: "v1.4.0",
                draft: false,
                prerelease: false,
                installer: "GlassFolders-Setup-v1.4.0.exe",
                host: BASE,
                size: 1000,
                sums: true,
            }
        }
    }

    fn json(release: &ReleaseJson) -> String {
        let tag = release.tag;
        let installer = release.installer;
        let host = release.host;
        let sums = if release.sums {
            format!(
                r#",{{"name":"SHA256SUMS.txt","size":90,"browser_download_url":"{BASE}/download/{tag}/SHA256SUMS.txt"}}"#
            )
        } else {
            String::new()
        };
        format!(
            r#"{{"tag_name":"{tag}","draft":{},"prerelease":{},
 "html_url":"{BASE}/tag/{tag}",
 "assets":[{{"name":"{installer}","size":{},"browser_download_url":"{host}/download/{tag}/{installer}"}}{sums}]}}"#,
            release.draft, release.prerelease, release.size
        )
    }

    // -----------------------------------------------------------------------
    // ReleaseInfoTests (5 tests, 9 xUnit cases)
    // -----------------------------------------------------------------------

    #[test]
    fn parse_a_full_release_gives_version_and_links() {
        let release = ReleaseInfo::parse(&json(&ReleaseJson::default())).unwrap();

        assert_eq!(release.version_text(), "1.4.0");
        assert_eq!(
            release.installer,
            format!("{BASE}/download/v1.4.0/GlassFolders-Setup-v1.4.0.exe")
        );
        assert_eq!(release.installer_size, 1000);
        assert_eq!(release.page, format!("{BASE}/tag/v1.4.0"));
        assert_eq!(
            release.checksums,
            format!("{BASE}/download/v1.4.0/SHA256SUMS.txt")
        );
        assert_eq!(release.installer_name(), "GlassFolders-Setup-v1.4.0.exe");
    }

    #[test]
    fn parse_a_tag_that_is_not_a_plain_version_is_not_offered() {
        for tag in ["v1.4.0-beta", "v1.4", "latest"] {
            let release = ReleaseInfo::parse(&json(&ReleaseJson {
                tag,
                ..Default::default()
            }));
            assert!(release.is_none(), "{tag} should not be offered");
        }
    }

    #[test]
    fn parse_unfinished_or_foreign_releases_are_not_offered() {
        let cases = [
            (
                "draft",
                json(&ReleaseJson {
                    draft: true,
                    ..Default::default()
                }),
            ),
            (
                "prerelease",
                json(&ReleaseJson {
                    prerelease: true,
                    ..Default::default()
                }),
            ),
            (
                "no checksums",
                json(&ReleaseJson {
                    sums: false,
                    ..Default::default()
                }),
            ),
            (
                "other installer",
                json(&ReleaseJson {
                    installer: "Other.exe",
                    ..Default::default()
                }),
            ),
            (
                "foreign host",
                json(&ReleaseJson {
                    host: "https://example.com/releases",
                    ..Default::default()
                }),
            ),
            (
                "too large",
                json(&ReleaseJson {
                    size: ReleaseInfo::MAX_INSTALLER_BYTES + 1,
                    ..Default::default()
                }),
            ),
            ("not json", "not json".to_owned()),
            ("message only", r#"{"message":"rate limited"}"#.to_owned()),
        ];
        for (label, body) in cases {
            assert!(
                ReleaseInfo::parse(&body).is_none(),
                "{label} should be rejected"
            );
        }
    }

    #[test]
    fn is_newer_than_compares_versions() {
        let release = ReleaseInfo::parse(&json(&ReleaseJson::default())).unwrap();
        for (current, newer) in [("1.3.0", true), ("1.4.0", false), ("1.5.0", false)] {
            let current = Version::try_parse(&format!("{current}.0")).unwrap();
            assert_eq!(release.is_newer_than(&current), newer, "current {current}");
        }
    }

    #[test]
    fn matches_only_the_listed_hash_of_the_installer() {
        let release = ReleaseInfo::parse(&json(&ReleaseJson::default())).unwrap();
        let bytes = b"installer";
        let hash: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hash.len(), 64);

        let mut good_file = Cursor::new(&bytes[..]);
        assert!(
            release
                .matches(
                    &format!("{hash}  GlassFolders-Setup-v1.4.0.exe\r\n"),
                    &mut good_file
                )
                .unwrap()
        );
        let mut other_file = Cursor::new(&bytes[..]);
        assert!(
            !release
                .matches(&format!("{hash}  other.exe\r\n"), &mut other_file)
                .unwrap()
        );
        let mut changed = Cursor::new([1u8, 2, 3]);
        assert!(
            !release
                .matches(
                    &format!("{hash}  GlassFolders-Setup-v1.4.0.exe\r\n"),
                    &mut changed
                )
                .unwrap()
        );
    }

    // -----------------------------------------------------------------------
    // Extra R1.10 tests
    // -----------------------------------------------------------------------

    #[test]
    fn parse_tag_requires_exactly_three_non_negative_components() {
        for good in ["v1.4.0", "1.4.0", "v0.0.0", "v10.20.30"] {
            let version = ReleaseInfo::parse_tag(good).unwrap();
            assert_eq!(version.to_string(), good.trim_start_matches('v'));
        }
        for bad in [
            "V1.4.0",
            "1.4.0.0",
            "1.4",
            "1.4.0.0.0",
            "1.4.0-beta",
            "1.4.-1",
            "v",
            "",
            "1.4.2147483648",
        ] {
            assert_eq!(
                ReleaseInfo::parse_tag(bad),
                None,
                "{bad} should be rejected"
            );
        }
    }

    #[test]
    fn version_text_display_and_constants_match_csharp() {
        let release = ReleaseInfo::parse(&json(&ReleaseJson::default())).unwrap();
        assert_eq!(release.version.major(), 1);
        assert_eq!(release.version.minor(), 4);
        assert_eq!(release.version.build(), 0);
        assert_eq!(release.version.revision(), -1);
        assert_eq!(release.version_text(), "1.4.0");

        assert_eq!(Version::try_parse("1.4").unwrap().to_string(), "1.4");
        assert_eq!(Version::try_parse("1.4.0").unwrap().to_string(), "1.4.0");
        assert_eq!(
            Version::try_parse("1.4.0.7").unwrap().to_string(),
            "1.4.0.7"
        );
        assert_eq!(
            Version::try_parse("1.4.0.0").unwrap().to_string(),
            "1.4.0.0"
        );
        assert_eq!(Version::try_parse("+1. 4 .0").unwrap().to_string(), "1.4.0");
        assert_eq!(Version::try_parse("01.04.00").unwrap().to_string(), "1.4.0");
        assert_eq!(Version::try_parse("1"), None);
        assert_eq!(Version::try_parse("1.2.3.4.5"), None);
        assert_eq!(Version::try_parse("1..3"), None);
        assert_eq!(Version::try_parse("1.4.0."), None);
        assert_eq!(Version::try_parse("2147483648.1.1"), None);

        assert_eq!(ReleaseInfo::REPOSITORY, "Riekie3/Folder-Organizer");
        assert_eq!(ReleaseInfo::CHECKSUMS_NAME, "SHA256SUMS.txt");
        assert_eq!(ReleaseInfo::MAX_INSTALLER_BYTES, 200 * 1024 * 1024);
        assert_eq!(
            ReleaseInfo::LATEST_RELEASE_API,
            "https://api.github.com/repos/Riekie3/Folder-Organizer/releases/latest"
        );
    }

    #[test]
    fn links_must_be_https_github_and_inside_the_repository_releases() {
        let good = vec![
            format!("{BASE}/download/v1.4.0/file.exe"),
            "https://GitHub.com/riekie3/folder-organizer/releases/download/v1.4.0/file.exe"
                .to_owned(),
            "https://github.com:443/Riekie3/Folder-Organizer/releases/asset?x=1#frag".to_owned(),
        ];
        for url in &good {
            assert_eq!(release_link(Some(url)), Some(url.clone()), "{url}");
        }

        let bad = [
            None,
            Some("http://github.com/Riekie3/Folder-Organizer/releases/x"),
            Some("https://example.com/Riekie3/Folder-Organizer/releases/x"),
            Some("https://notgithub.com/Riekie3/Folder-Organizer/releases/x"),
            Some("https://github.com/Other/Repo/releases/x"),
            Some("https://github.com/Riekie3/Folder-Organizer/tags/v1.4.0"),
            Some("https://github.com/Riekie3/Folder-Organizer/releases"),
            Some("not a url"),
            Some("/Riekie3/Folder-Organizer/releases/x"),
        ];
        for url in bad {
            assert_eq!(release_link(url), None, "{url:?} should be rejected");
        }
    }

    #[test]
    fn installer_size_boundaries_and_checksum_name_case() {
        let at_limit = ReleaseInfo::parse(&json(&ReleaseJson {
            size: ReleaseInfo::MAX_INSTALLER_BYTES,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(at_limit.installer_size, ReleaseInfo::MAX_INSTALLER_BYTES);

        for size in [0, -5, ReleaseInfo::MAX_INSTALLER_BYTES + 1] {
            assert!(
                ReleaseInfo::parse(&json(&ReleaseJson {
                    size,
                    ..Default::default()
                }))
                .is_none()
            );
        }

        // Installer asset names compare without regard to case; the checksums
        // asset name is compared exactly like C#'s `name == ChecksumsName`.
        let upper = ReleaseInfo::parse(&json(&ReleaseJson {
            installer: "GLASSFOLDERS-SETUP-V1.4.0.EXE",
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(upper.installer_name(), "GlassFolders-Setup-v1.4.0.exe");

        let lower_sums = json(&ReleaseJson::default()).replace("SHA256SUMS.txt", "sha256sums.txt");
        assert!(ReleaseInfo::parse(&lower_sums).is_none());
    }

    #[test]
    fn malformed_json_shapes_are_not_offered() {
        let full = json(&ReleaseJson::default());
        let cases = [
            ("missing draft", full.replace(r#""draft":false,"#, "")),
            ("draft not bool", full.replace(r#""draft":false"#, r#""draft":"no""#)),
            ("missing tag", full.replace(r#""tag_name":"v1.4.0","#, "")),
            ("null tag", full.replace(r#""tag_name":"v1.4.0""#, r#""tag_name":null"#)),
            ("numeric tag", full.replace(r#""tag_name":"v1.4.0""#, r#""tag_name":14"#)),
            ("missing assets", full.replace(r#""assets""#, r#""other""#)),
            ("assets not array", full.replace(r#""assets":["#, r#""assets":"x","unused":["#)),
            (
                "missing asset name",
                full.replace(
                    r#"{"name":"GlassFolders-Setup-v1.4.0.exe","size":1000"#,
                    r#"{"size":1000"#,
                ),
            ),
            ("asset name number", full.replace(r#""name":"GlassFolders-Setup-v1.4.0.exe""#, r#""name":7"#)),
            (
                "missing download url",
                full.replace(r#","browser_download_url":"https://github.com/Riekie3/Folder-Organizer/releases/download/v1.4.0/GlassFolders-Setup-v1.4.0.exe""#, ""),
            ),
            ("size not number", full.replace(r#""size":1000"#, r#""size":"1000""#)),
            ("size float", full.replace(r#""size":1000"#, r#""size":1000.0"#)),
            ("missing size", full.replace(r#","size":1000"#, "")),
            ("missing html_url", full.replace(r#""html_url":"https://github.com/Riekie3/Folder-Organizer/releases/tag/v1.4.0","#, "")),
            ("html_url foreign", full.replace(r#""html_url":"https://github.com/"#, r#""html_url":"https://example.com/"#)),
            ("root is array", "[]".to_owned()),
        ];
        for (label, body) in cases {
            assert_ne!(body, full, "{label} replacement did not apply");
            assert!(
                ReleaseInfo::parse(&body).is_none(),
                "{label} should be rejected"
            );
        }
    }

    #[test]
    fn null_download_url_is_skipped_like_csharp() {
        let body = json(&ReleaseJson::default()).replace(
            r#""browser_download_url":"https://github.com/Riekie3/Folder-Organizer/releases/download/v1.4.0/GlassFolders-Setup-v1.4.0.exe""#,
            r#""browser_download_url":null"#,
        );
        assert!(ReleaseInfo::parse(&body).is_none());
    }

    #[test]
    fn matches_handles_binary_marker_lines_upper_case_and_first_match_wins() {
        let release = ReleaseInfo::parse(&json(&ReleaseJson::default())).unwrap();
        let bytes = b"installer";
        let hash = format!("{:x}", Sha256::digest(bytes));
        let upper = hash.to_uppercase();

        // sha256sum binary-mode `*name`, LF-only lines, and a decoy line first.
        let list = format!("{hash}  other.exe\n{upper} *GlassFolders-Setup-v1.4.0.exe\n");
        assert!(
            release
                .matches(&list, &mut Cursor::new(&bytes[..]))
                .unwrap()
        );

        // The first line naming the installer decides, even when a later line
        // would match.
        let first_wrong = format!(
            "{}  GlassFolders-Setup-v1.4.0.exe\n{hash}  GlassFolders-Setup-v1.4.0.exe\n",
            "0".repeat(64)
        );
        assert!(
            !release
                .matches(&first_wrong, &mut Cursor::new(&bytes[..]))
                .unwrap()
        );

        // Lines without a space are skipped; whitespace around the fields is
        // trimmed.
        let spaced = format!(
            "  \r\n{nohash}\n  {hash}   GlassFolders-Setup-v1.4.0.exe  \r\n",
            nohash = "no-space-here"
        );
        assert!(
            release
                .matches(&spaced, &mut Cursor::new(&bytes[..]))
                .unwrap()
        );

        assert!(!release.matches("", &mut Cursor::new(&bytes[..])).unwrap());
    }

    #[test]
    fn is_newer_than_treats_an_unspecified_current_build_as_zero() {
        let release = ReleaseInfo::parse(&json(&ReleaseJson::default())).unwrap();
        let two_part = Version::try_parse("1.4").unwrap();
        assert_eq!(two_part.build(), -1);
        assert!(!release.is_newer_than(&two_part));
        assert!(release.is_newer_than(&Version::try_parse("1.3.9.9").unwrap()));
        assert!(!release.is_newer_than(&Version::try_parse("1.4.0.0").unwrap()));
        assert!(release.is_newer_than(&Version::try_parse("1.3").unwrap()));
    }
}
