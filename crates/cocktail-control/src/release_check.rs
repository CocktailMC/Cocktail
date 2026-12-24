use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const STAGE_ORDER: &[&str] = &[
    "DT", "DP", "AT-D", "AT", "BT-D", "BT", "RC-D", "RC", "GA", "HF", "LTS",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CocktailVersion {
    pub year: u32,
    pub quarter: u32,
    pub major: u32,
    pub stage: String,
    pub stage_rank: usize,
    /// 小版本号；旧格式（`26Q4.11.DP`、`26.4.11-DP`）没有小版本时为 None。
    pub minor: Option<u32>,
    pub build: u32,
}

impl CocktailVersion {
    pub fn stage_rank(stage: &str) -> usize {
        STAGE_ORDER
            .iter()
            .position(|s| s.eq_ignore_ascii_case(stage))
            .unwrap_or(0)
    }

    /// 解析产品版本、Git tag 或 Cargo/npm semver：
    /// - 产品/tag：`26Q4.08.AT-D.01`、`v26Q4.08.AT-D.01+B1842`
    /// - semver：`26.4.8-AT-D-01`、`26.4.8-AT-D-01+B1842`
    /// - 旧格式：`26Q4.11.DP`（无小版本）、`26.4.11-DP`
    pub fn parse(raw: &str) -> Option<Self> {
        let text = raw.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let (body, build) = match text.split_once('+') {
            Some((b, n)) => {
                let clean = n.strip_prefix(['B', 'b']).unwrap_or(n);
                (b, clean.parse::<u32>().ok()?)
            }
            None => (text, 0),
        };
        let (year, quarter, major, stage, minor) = if body.contains(['Q', 'q']) {
            Self::parse_compact(body)?
        } else {
            Self::parse_semver(body)?
        };
        let stage = stage.to_ascii_uppercase();
        if !(1..=4).contains(&quarter) || !STAGE_ORDER.contains(&stage.as_str()) {
            return None;
        }
        Some(Self {
            year,
            quarter,
            major,
            stage_rank: Self::stage_rank(&stage),
            stage,
            minor,
            build,
        })
    }

    /// 产品版本形态：`26Q4.08.AT-D.01`；旧格式 `26Q4.11.DP` 没有小版本。
    fn parse_compact(body: &str) -> Option<(u32, u32, u32, String, Option<u32>)> {
        let parts: Vec<&str> = body.split('.').collect();
        if !(2..=4).contains(&parts.len()) {
            return None;
        }
        let head = parts[0];
        let qpos = head.find(['Q', 'q'])?;
        let year = head[..qpos].parse::<u32>().ok()?;
        let quarter = head[qpos + 1..].parse::<u32>().ok()?;
        let major = parts.get(1)?.parse::<u32>().ok()?;
        let stage = parts.get(2).copied().unwrap_or("DT").to_string();
        let minor = match parts.get(3) {
            Some(raw_minor) => Some(raw_minor.parse::<u32>().ok()?),
            None => None,
        };
        Some((year, quarter, major, stage, minor))
    }

    /// semver 形态：`26.4.8-AT-D-01`；旧格式 `26.4.11-DP` 没有小版本。
    fn parse_semver(body: &str) -> Option<(u32, u32, u32, String, Option<u32>)> {
        let (core, pre) = match body.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (body, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        let year = parts[0].parse::<u32>().ok()?;
        let quarter = parts[1].parse::<u32>().ok()?;
        let major = parts[2].parse::<u32>().ok()?;
        let (stage, minor) = match pre {
            Some(pre) => split_stage_minor(pre)?,
            _ => ("DT".to_string(), None),
        };
        Some((year, quarter, major, stage, minor))
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        (
            self.year,
            self.quarter,
            self.major,
            self.stage_rank,
            self.minor.unwrap_or(0),
            self.build,
        ) > (
            other.year,
            other.quarter,
            other.major,
            other.stage_rank,
            other.minor.unwrap_or(0),
            other.build,
        )
    }

    pub fn is_stable(&self) -> bool {
        self.stage == "GA" || self.stage == "HF" || self.stage == "LTS"
    }

    /// 产品版本号（不含 build metadata）：`26Q4.08.AT-D.01`。
    pub fn display_base(&self) -> String {
        let mut base = format!(
            "{}Q{}.{:02}.{}",
            self.year, self.quarter, self.major, self.stage
        );
        if let Some(minor) = self.minor {
            base.push_str(&format!(".{minor:02}"));
        }
        base
    }

    /// 产品版本号加构建号：`26Q4.08.AT-D.01+B1842`。
    pub fn display(&self) -> String {
        let base = self.display_base();
        if self.build > 0 {
            format!("{base}+B{}", self.build)
        } else {
            base
        }
    }
}

/// 从 prerelease 标识符拆出阶段和小版本：`AT-D-01` → (`AT-D`, 1)，`AT-D` → (`AT-D`, None)。
fn split_stage_minor(pre: &str) -> Option<(String, Option<u32>)> {
    if let Some((stage, minor)) = pre.rsplit_once('-') {
        if !minor.is_empty() && minor.chars().all(|c| c.is_ascii_digit()) {
            return Some((stage.to_string(), Some(minor.parse::<u32>().ok()?)));
        }
    }
    Some((pre.to_string(), None))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub size: u64,
    pub download_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag: String,
    pub name: String,
    pub body: String,
    pub published_at: String,
    pub prerelease: bool,
    pub html_url: String,
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub latest_is_stable: bool,
    pub checked_at: String,
    pub source: String,
    pub notes_url: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlatformPick {
    pub platform: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub size: u64,
}

pub fn pick_asset(release: &ReleaseInfo, platform: &str) -> PlatformPick {
    let mut pick = PlatformPick {
        platform: platform.to_string(),
        ..Default::default()
    };
    let Some((os, rest)) = platform.split_once('-') else {
        return pick;
    };
    let Some((arch, kind)) = rest.split_once('-') else {
        return pick;
    };
    let aliases = match arch {
        "x64" | "x86_64" => &["x86_64", "amd64", "x64"][..],
        "arm64" | "aarch64" => &["aarch64", "arm64"][..],
        _ => return pick,
    };
    let extension = match (os, kind) {
        ("linux", "deb") => ".deb",
        ("linux", "rpm") => ".rpm",
        ("linux", "tar.gz") => ".tar.gz",
        ("windows", "zip") => ".zip",
        ("windows", "msi") => ".msi",
        _ => return pick,
    };
    for asset in &release.assets {
        let lower = asset.name.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(extension) else {
            continue;
        };
        let platform_ok =
            stem.contains(os) || (os == "linux" && !stem.contains("windows") && kind != "tar.gz");
        if platform_ok
            && aliases.iter().any(|alias| {
                stem.strip_suffix(alias)
                    .is_some_and(|prefix| prefix.ends_with(['.', '-', '_']))
            })
        {
            pick.asset_name = Some(asset.name.clone());
            pick.download_url = Some(asset.download_url.clone());
            pick.size = asset.size;
            return pick;
        }
    }
    pick
}

#[derive(Clone, Debug)]
pub struct RepoConfig {
    pub owner: String,
    pub repo: String,
    pub ttl: Duration,
}

impl Default for RepoConfig {
    fn default() -> Self {
        Self {
            owner: "CocktailMC".into(),
            repo: "Cocktail".into(),
            ttl: Duration::from_secs(6 * 3600),
        }
    }
}

impl RepoConfig {
    pub fn api_url(&self) -> String {
        format!(
            "https://api.github.com/repos/{}/{}/releases?per_page=20",
            self.owner, self.repo
        )
    }

    pub fn page_url(&self) -> String {
        format!("https://github.com/{}/{}/releases", self.owner, self.repo)
    }
}

pub struct ReleaseCache {
    inner: Mutex<Option<(Instant, Vec<ReleaseInfo>)>>,
}

impl ReleaseCache {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    pub fn fresh(&self, ttl: Duration) -> Option<Vec<ReleaseInfo>> {
        let guard = self.inner.lock().ok()?;
        match guard.as_ref() {
            Some((at, list)) if at.elapsed() < ttl => Some(list.clone()),
            _ => None,
        }
    }

    pub fn store(&self, list: Vec<ReleaseInfo>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some((Instant::now(), list));
        }
    }

    #[cfg(test)]
    pub fn invalidate(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }
}

impl Default for ReleaseCache {
    fn default() -> Self {
        Self::new()
    }
}

pub fn parse_releases(json: &str) -> Option<Vec<ReleaseInfo>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let arr = value.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let tag = item.get("tag_name")?.as_str()?.to_string();
        let assets = item
            .get("assets")
            .and_then(|a| a.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|a| {
                        Some(ReleaseAsset {
                            name: a.get("name")?.as_str()?.to_string(),
                            size: a.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                            download_url: a
                                .get("browser_download_url")
                                .and_then(|u| u.as_str())
                                .unwrap_or("")
                                .to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(ReleaseInfo {
            tag,
            name: item
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string(),
            body: item
                .get("body")
                .and_then(|b| b.as_str())
                .unwrap_or("")
                .to_string(),
            published_at: item
                .get("published_at")
                .and_then(|p| p.as_str())
                .unwrap_or("")
                .to_string(),
            prerelease: item
                .get("prerelease")
                .and_then(|p| p.as_bool())
                .unwrap_or(false),
            html_url: item
                .get("html_url")
                .and_then(|h| h.as_str())
                .unwrap_or("")
                .to_string(),
            assets,
        });
    }
    Some(out)
}

pub fn newest(
    releases: &[ReleaseInfo],
    include_prerelease: bool,
) -> Option<(&ReleaseInfo, CocktailVersion)> {
    let mut best: Option<(&ReleaseInfo, CocktailVersion)> = None;
    for rel in releases {
        if rel.prerelease && !include_prerelease {
            continue;
        }
        let Some(ver) = CocktailVersion::parse(&rel.tag) else {
            continue;
        };
        match &best {
            Some((_, cur)) if !ver.is_newer_than(cur) => {}
            _ => best = Some((rel, ver)),
        }
    }
    best
}

pub fn evaluate(
    current_raw: &str,
    releases: &[ReleaseInfo],
    include_prerelease: bool,
    source: &str,
) -> UpdateStatus {
    let now = chrono::Utc::now().to_rfc3339();
    let current = CocktailVersion::parse(current_raw);
    let latest = newest(releases, include_prerelease);
    match (current, latest.clone()) {
        (Some(cur), Some((rel, ver))) => UpdateStatus {
            current: cur.display(),
            latest: Some(ver.display()),
            update_available: ver.is_newer_than(&cur),
            latest_is_stable: ver.is_stable(),
            checked_at: now,
            source: source.to_string(),
            notes_url: rel.html_url.clone(),
            error: None,
        },
        (None, _) => UpdateStatus {
            current: current_raw.to_string(),
            latest: latest.map(|(_, v)| v.display()),
            update_available: false,
            latest_is_stable: false,
            checked_at: now,
            source: source.to_string(),
            notes_url: String::new(),
            error: Some("当前版本号无法解析".into()),
        },
        (_, None) => UpdateStatus {
            current: current_raw.to_string(),
            latest: None,
            update_available: false,
            latest_is_stable: false,
            checked_at: now,
            source: source.to_string(),
            notes_url: String::new(),
            error: Some("没有可解析的发布版本".into()),
        },
    }
}

pub fn channel_filter(releases: &[ReleaseInfo], channel: &str) -> Vec<ReleaseInfo> {
    match channel {
        "stable" => releases
            .iter()
            .filter(|r| {
                CocktailVersion::parse(&r.tag)
                    .map(|v| v.is_stable())
                    .unwrap_or(false)
            })
            .cloned()
            .collect(),
        "beta" => releases.to_vec(),
        _ => releases.to_vec(),
    }
}

pub fn summarize_channels(releases: &[ReleaseInfo]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for rel in releases {
        let key = CocktailVersion::parse(&rel.tag)
            .map(|v| v.stage)
            .unwrap_or_else(|| "unknown".into());
        *out.entry(key).or_insert(0) += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cocktail_version_formats() {
        let v = CocktailVersion::parse("26Q4.11.DP").unwrap();
        assert_eq!((v.year, v.quarter, v.major, v.build), (26, 4, 11, 0));
        assert_eq!(v.stage, "DP");
        let with_build = CocktailVersion::parse("v26Q4.11.GA+B1842").unwrap();
        assert_eq!(with_build.stage, "GA");
        assert_eq!(with_build.build, 1842);
        let semver = CocktailVersion::parse("26.4.11-DP").unwrap();
        assert_eq!((semver.year, semver.quarter, semver.major), (26, 4, 11));
    }

    #[test]
    fn rejects_garbage_versions() {
        assert!(CocktailVersion::parse("").is_none());
        assert!(CocktailVersion::parse("abc").is_none());
        assert!(CocktailVersion::parse("26").is_none());
        for bad in [
            "v26Q5.09.GA.01",
            "v26Q4.10.GA.01.extra",
            "26.4.9.5-GA",
            "26.4.9-",
            "26.4.9-GA+bad",
            "26.0.9-GA",
            "26.4.9-GA-99999999999",
        ] {
            assert!(CocktailVersion::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn stage_ordering() {
        let dt = CocktailVersion::parse("26Q4.11.DT").unwrap();
        let ga = CocktailVersion::parse("26Q4.11.GA").unwrap();
        assert!(ga.is_newer_than(&dt));
        assert!(ga.is_stable());
        assert!(!dt.is_stable());
    }

    #[test]
    fn build_number_breaks_ties() {
        let a = CocktailVersion::parse("26Q4.11.GA+B100").unwrap();
        let b = CocktailVersion::parse("26Q4.11.GA+B200").unwrap();
        assert!(b.is_newer_than(&a));
        assert!(!a.is_newer_than(&b));
    }

    #[test]
    fn display_roundtrip() {
        let v = CocktailVersion::parse("26Q4.11.DP+B42").unwrap();
        assert_eq!(v.display(), "26Q4.11.DP+B42");
    }

    #[test]
    fn parses_atd_with_minor_and_zero_padding() {
        let compact = CocktailVersion::parse("v26Q4.08.AT-D.01+B1842").unwrap();
        assert_eq!(
            (compact.year, compact.quarter, compact.major, compact.build),
            (26, 4, 8, 1842)
        );
        assert_eq!(compact.stage, "AT-D");
        assert_eq!(compact.stage_rank, 2);
        assert_eq!(compact.minor, Some(1));
        assert_eq!(compact.display_base(), "26Q4.08.AT-D.01");
        assert_eq!(compact.display(), "26Q4.08.AT-D.01+B1842");

        let semver = CocktailVersion::parse("26.4.8-AT-D-01").unwrap();
        assert_eq!((semver.year, semver.quarter, semver.major), (26, 4, 8));
        assert_eq!(semver.stage, "AT-D");
        assert_eq!(semver.minor, Some(1));
        assert_eq!(semver.build, 0);
        assert_eq!(semver.display(), "26Q4.08.AT-D.01");
        assert_eq!(semver.display_base(), "26Q4.08.AT-D.01");

        let semver_build = CocktailVersion::parse("26.4.8-AT-D-01+B7").unwrap();
        assert_eq!(semver_build.build, 7);
        assert_eq!(semver_build.display(), "26Q4.08.AT-D.01+B7");
    }

    #[test]
    fn parses_developer_channels_and_legacy_shapes() {
        let btd = CocktailVersion::parse("26Q4.09.BT-D.02").unwrap();
        assert_eq!((btd.stage.as_str(), btd.minor), ("BT-D", Some(2)));
        assert_eq!(btd.display(), "26Q4.09.BT-D.02");
        let rcd = CocktailVersion::parse("26.4.9-RC-D-02").unwrap();
        assert_eq!((rcd.stage.as_str(), rcd.minor), ("RC-D", Some(2)));
        assert_eq!(rcd.display(), "26Q4.09.RC-D.02");

        let legacy_compact = CocktailVersion::parse("26Q4.11.DP").unwrap();
        assert_eq!(
            (legacy_compact.stage.as_str(), legacy_compact.minor),
            ("DP", None)
        );
        assert_eq!(legacy_compact.display(), "26Q4.11.DP");
        let legacy_semver = CocktailVersion::parse("26.4.11-DP").unwrap();
        assert_eq!(
            (legacy_semver.stage.as_str(), legacy_semver.minor),
            ("DP", None)
        );
        assert_eq!(legacy_semver.display(), "26Q4.11.DP");
        let legacy_atd = CocktailVersion::parse("26Q4.20.AT-D").unwrap();
        assert_eq!(
            (legacy_atd.stage.as_str(), legacy_atd.minor),
            ("AT-D", None)
        );
        assert_eq!(legacy_atd.display(), "26Q4.20.AT-D");
    }

    #[test]
    fn minor_and_stage_ordering() {
        let dp = CocktailVersion::parse("26Q4.08.DP.01").unwrap();
        let atd1 = CocktailVersion::parse("26Q4.08.AT-D.01").unwrap();
        let atd2 = CocktailVersion::parse("26.4.8-AT-D-02").unwrap();
        let at = CocktailVersion::parse("26Q4.08.AT.01").unwrap();
        let nine = CocktailVersion::parse("26Q4.09.AT-D.01").unwrap();
        let ga = CocktailVersion::parse("26Q4.08.GA.01").unwrap();

        assert!(atd1.is_newer_than(&dp));
        assert!(atd2.is_newer_than(&atd1));
        assert!(!atd1.is_newer_than(&atd2));
        assert!(at.is_newer_than(&atd2));
        assert!(nine.is_newer_than(&atd2));
        assert!(ga.is_newer_than(&atd2));
        assert!(ga.is_stable());
        assert!(!atd2.is_stable());
    }

    #[test]
    fn newest_orders_atd_minor_ids() {
        let json = r#"[
          {"tag_name":"v26Q4.08.AT-D.01","name":"","body":"","published_at":"","prerelease":true,"html_url":"","assets":[]},
          {"tag_name":"v26Q4.08.AT-D.02","name":"","body":"","published_at":"","prerelease":true,"html_url":"","assets":[]},
          {"tag_name":"v26Q4.07.DT.01","name":"","body":"","published_at":"","prerelease":true,"html_url":"","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        let latest = newest(&list, true).unwrap().1;
        assert_eq!(latest.display(), "26Q4.08.AT-D.02");
        let stable = newest(&list, false);
        assert!(stable.is_none());
    }

    #[test]
    fn evaluate_maps_semver_and_atd_release_tags() {
        let json = r#"[
          {"tag_name":"v26Q4.08.AT-D.02","name":"","body":"","published_at":"","prerelease":true,"html_url":"https://x/atd2","assets":[]},
          {"tag_name":"v26Q4.08.AT-D.01","name":"","body":"","published_at":"","prerelease":true,"html_url":"https://x/atd1","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        let newer = evaluate("26.4.8-AT-D-01", &list, true, "github");
        assert_eq!(newer.current, "26Q4.08.AT-D.01");
        assert_eq!(newer.latest.as_deref(), Some("26Q4.08.AT-D.02"));
        assert!(newer.update_available);
        assert!(!newer.latest_is_stable);

        let same = evaluate("26.4.8-AT-D-01", &list[1..], true, "github");
        assert!(!same.update_available);
        assert_eq!(same.latest.as_deref(), Some("26Q4.08.AT-D.01"));
    }

    #[test]
    fn parse_releases_from_github_json() {
        let json = r#"[
          {"tag_name":"26Q4.11.GA","name":"GA","body":"notes","published_at":"2026-11-01T00:00:00Z","prerelease":false,"html_url":"https://x/1",
           "assets":[{"name":"cocktail_26Q4.11_amd64.deb","size":1024,"browser_download_url":"https://x/a.deb"}]},
          {"tag_name":"26Q4.12.DP","name":"DP","body":"","published_at":"2026-11-05T00:00:00Z","prerelease":true,"html_url":"https://x/2","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].assets.len(), 1);
        assert_eq!(list[0].assets[0].size, 1024);
        assert!(list[1].prerelease);
    }

    #[test]
    fn newest_respects_channel() {
        let json = r#"[
          {"tag_name":"26Q4.11.GA","name":"","body":"","published_at":"","prerelease":false,"html_url":"","assets":[]},
          {"tag_name":"26Q4.12.DP","name":"","body":"","published_at":"","prerelease":true,"html_url":"","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        let stable = newest(&list, false).unwrap().1;
        assert_eq!(stable.stage, "GA");
        let any = newest(&list, true).unwrap().1;
        assert_eq!(any.major, 12);
    }

    #[test]
    fn evaluate_detects_update() {
        let json = r#"[
          {"tag_name":"26Q4.30.GA","name":"","body":"","published_at":"","prerelease":false,"html_url":"https://x/new","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        let st = evaluate("26Q4.11.DP", &list, false, "github");
        assert!(st.update_available);
        assert_eq!(st.latest.as_deref(), Some("26Q4.30.GA"));
        assert!(st.latest_is_stable);
        assert_eq!(st.notes_url, "https://x/new");
    }

    #[test]
    fn evaluate_no_update_when_current_newer() {
        let json = r#"[
          {"tag_name":"26Q4.5.GA","name":"","body":"","published_at":"","prerelease":false,"html_url":"","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        let st = evaluate("26Q4.11.DP", &list, false, "github");
        assert!(!st.update_available);
    }

    #[test]
    fn evaluate_reports_errors() {
        let st = evaluate("garbage", &[], false, "github");
        assert!(!st.update_available);
        assert!(st.error.is_some());
        assert_eq!(st.current, "garbage");
    }

    #[test]
    fn asset_picking_by_platform() {
        let rel = ReleaseInfo {
            tag: "26Q4.11.GA".into(),
            name: String::new(),
            body: String::new(),
            published_at: String::new(),
            prerelease: false,
            html_url: String::new(),
            assets: vec![
                ReleaseAsset {
                    name: "Cocktail.v1.Windows.aarch64.zip".into(),
                    size: 40,
                    download_url: "https://x/arm".into(),
                },
                ReleaseAsset {
                    name: "cocktail_26Q4.11_amd64.deb".into(),
                    size: 10,
                    download_url: "https://x/deb".into(),
                },
                ReleaseAsset {
                    name: "cocktail-26Q4.11-windows-x64.zip".into(),
                    size: 20,
                    download_url: "https://x/zip".into(),
                },
                ReleaseAsset {
                    name: "cocktail-26Q4.11-windows-x64.msi".into(),
                    size: 30,
                    download_url: "https://x/msi".into(),
                },
            ],
        };
        assert_eq!(
            pick_asset(&rel, "linux-x64-deb").download_url.as_deref(),
            Some("https://x/deb")
        );
        assert_eq!(pick_asset(&rel, "windows-x64-msi").size, 30);
        assert_eq!(pick_asset(&rel, "windows-x64-zip").size, 20);
        assert_eq!(pick_asset(&rel, "windows-arm64-zip").size, 40);
        assert!(pick_asset(&rel, "linux-arm64-deb").asset_name.is_none());
    }

    #[test]
    fn cache_ttl_behaviour() {
        let cache = ReleaseCache::new();
        assert!(cache.fresh(Duration::from_secs(60)).is_none());
        cache.store(vec![]);
        assert!(cache.fresh(Duration::from_secs(60)).is_some());
        assert!(cache.fresh(Duration::from_secs(0)).is_none());
        cache.invalidate();
        assert!(cache.fresh(Duration::from_secs(60)).is_none());
    }

    #[test]
    fn channel_filtering_and_summary() {
        let json = r#"[
          {"tag_name":"26Q4.11.GA","name":"","body":"","published_at":"","prerelease":false,"html_url":"","assets":[]},
          {"tag_name":"26Q4.12.DP","name":"","body":"","published_at":"","prerelease":true,"html_url":"","assets":[]}
        ]"#;
        let list = parse_releases(json).unwrap();
        assert_eq!(channel_filter(&list, "stable").len(), 1);
        assert_eq!(channel_filter(&list, "beta").len(), 2);
        let summary = summarize_channels(&list);
        assert_eq!(summary.get("GA"), Some(&1));
        assert_eq!(summary.get("DP"), Some(&1));
    }

    #[test]
    fn repo_config_urls() {
        let cfg = RepoConfig::default();
        assert!(cfg.api_url().contains("CocktailMC/Cocktail"));
        assert!(cfg.page_url().ends_with("/releases"));
    }
}
