//! The online SoundFont catalogue. This module accepts only entries with an explicit,
//! redistributable open licence. The registry is metadata; bank bytes are always fetched
//! from the listed author/host, verified, and parsed before being installed.

use serde::Deserialize;

pub const REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/heshengtao/ai-daw-soundfont-registry/main/registry.json";
pub const MAX_REGISTRY_BYTES: u64 = 4 * 1024 * 1024;
/// Keep one download below 128 MiB: a whole SF2 is held briefly while its checksum and tables are verified.
pub const MAX_BANK_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRIES: usize = 2_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    All,
    GeneralMidi,
    Instrument,
    DrumKit,
    Collection,
}

impl Kind {
    pub const FILTERS: [Self; 5] = [
        Self::All,
        Self::GeneralMidi,
        Self::Instrument,
        Self::DrumKit,
        Self::Collection,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::GeneralMidi => "GM banks",
            Self::Instrument => "Instruments",
            Self::DrumKit => "Drum kits",
            Self::Collection => "Collections",
        }
    }

    fn matches(self, other: Self) -> bool {
        self == Self::All || self == other
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider {
    #[default]
    All,
    FreePats,
    Community,
}

impl Provider {
    pub const FILTERS: [Self; 3] = [Self::All, Self::FreePats, Self::Community];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All providers",
            Self::FreePats => "FreePats",
            Self::Community => "Other providers",
        }
    }

    fn matches(self, vendor: &str) -> bool {
        match self {
            Self::All => true,
            Self::FreePats => vendor.to_ascii_lowercase().contains("freepats"),
            Self::Community => !vendor.to_ascii_lowercase().contains("freepats"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DownloadFile {
    pub url: String,
    pub expected_bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundFont {
    pub slug: String,
    pub name: String,
    pub vendor: String,
    pub description: String,
    pub kind: Kind,
    pub license: String,
    pub license_url: Option<String>,
    pub source_url: String,
    pub homepage: Option<String>,
    pub preset_count: Option<usize>,
    pub tags: Vec<String>,
    /// None means the entry is a source reference only: archive extraction, author download page,
    /// or a file too large for a safe in-app download.
    pub download: Option<DownloadFile>,
    pub source_only_reason: Option<String>,
}

impl SoundFont {
    pub fn matches(&self, query: &str, kind: Kind, provider: Provider) -> bool {
        if !kind.matches(self.kind) || !provider.matches(&self.vendor) {
            return false;
        }
        let query = query.trim().to_ascii_lowercase();
        query.is_empty()
            || self.name.to_ascii_lowercase().contains(&query)
            || self.vendor.to_ascii_lowercase().contains(&query)
            || self.description.to_ascii_lowercase().contains(&query)
            || self
                .tags
                .iter()
                .any(|tag| tag.to_ascii_lowercase().contains(&query))
    }

    pub fn size_label(&self) -> String {
        self.download.as_ref().map_or_else(
            || "Source page only".to_owned(),
            |file| format_bytes(file.expected_bytes),
        )
    }
}

#[derive(Deserialize)]
struct Registry {
    schema_version: u32,
    soundfonts: Vec<Bank>,
}

#[derive(Deserialize)]
struct Bank {
    slug: String,
    name: String,
    #[serde(default)]
    vendor: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    homepage: Option<String>,
    source: String,
    license: String,
    #[serde(default)]
    license_url: Option<String>,
    #[serde(default)]
    redistributable: bool,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    presets: Option<usize>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    files: Vec<BankFile>,
}

#[derive(Deserialize)]
struct BankFile {
    url: String,
    format: String,
    install: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    archive: Option<String>,
}

pub fn parse_registry(bytes: &[u8]) -> Result<Vec<SoundFont>, String> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_REGISTRY_BYTES {
        return Err("The SoundFont catalogue is empty or exceeds the 4 MiB safety limit.".into());
    }
    let registry: Registry = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid SoundFont catalogue: {error}"))?;
    if registry.schema_version != 1 {
        return Err(format!(
            "Unsupported SoundFont catalogue schema version {}.",
            registry.schema_version
        ));
    }
    if registry.soundfonts.len() > MAX_ENTRIES {
        return Err("The SoundFont catalogue has too many entries.".into());
    }

    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for bank in registry.soundfonts {
        if !bank.redistributable || !is_open_license(&bank.license) {
            continue;
        }
        if !valid_slug(&bank.slug)
            || bank.name.trim().is_empty()
            || bank.name.len() > 160
            || bank.vendor.len() > 120
            || !https_url(&bank.source)
        {
            continue;
        }
        if !bank
            .files
            .iter()
            .any(|file| file.format.eq_ignore_ascii_case("sf2"))
        {
            continue;
        }
        let direct = bank.files.iter().find_map(direct_file);
        let source_only_reason = if direct.is_some() {
            None
        } else {
            Some(
                bank.files
                    .iter()
                    .find(|file| file.format.eq_ignore_ascii_case("sf2"))
                    .map_or("No verified SF2 download is listed.".to_owned(), |file| {
                        if file.install.eq_ignore_ascii_case("archive") {
                            format!(
                                "This bank is packaged as an archive ({}); open the source page to get it.",
                                file.archive.as_deref().unwrap_or("archive")
                            )
                        } else if file.install.eq_ignore_ascii_case("external") {
                            "The author provides a download page, not a direct SF2 file.".to_owned()
                        } else {
                            "The direct file is missing a trusted size/hash or exceeds the 128 MiB in-app limit."
                                .to_owned()
                        }
                    }),
            )
        };
        if !seen.insert(bank.slug.clone()) {
            continue;
        }
        entries.push(SoundFont {
            slug: bank.slug,
            name: bank.name.trim().to_owned(),
            vendor: if bank.vendor.trim().is_empty() {
                "Unknown author".to_owned()
            } else {
                bank.vendor.trim().to_owned()
            },
            description: bank.description.chars().take(600).collect(),
            kind: parse_kind(bank.kind.as_deref()),
            license: bank.license,
            license_url: bank.license_url.filter(|url| https_url(url)),
            source_url: bank.source,
            homepage: bank.homepage.filter(|url| https_url(url)),
            preset_count: bank.presets.filter(|count| (1..=10_000).contains(count)),
            tags: bank
                .tags
                .into_iter()
                .filter(|tag| !tag.trim().is_empty())
                .take(40)
                .collect(),
            download: direct,
            source_only_reason,
        });
    }
    entries.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    Ok(entries)
}

fn direct_file(file: &BankFile) -> Option<DownloadFile> {
    if !file.format.eq_ignore_ascii_case("sf2")
        || !file.install.eq_ignore_ascii_case("file")
        || !https_url(&file.url)
        || !file
            .url
            .split(['?', '#'])
            .next()
            .is_some_and(|path| path.to_ascii_lowercase().ends_with(".sf2"))
    {
        return None;
    }
    let expected_bytes = file
        .size
        .filter(|size| (1..=MAX_BANK_BYTES).contains(size))?;
    let sha256 = file.sha256.as_deref()?.to_ascii_lowercase();
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(DownloadFile {
        url: file.url.clone(),
        expected_bytes,
        sha256,
    })
}

fn parse_kind(value: Option<&str>) -> Kind {
    match value.unwrap_or_default().to_ascii_lowercase().as_str() {
        "gm" => Kind::GeneralMidi,
        "drumkit" => Kind::DrumKit,
        "collection" => Kind::Collection,
        _ => Kind::Instrument,
    }
}

fn valid_slug(slug: &str) -> bool {
    let parts: Vec<_> = slug.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && part.len() <= 80
                && part.bytes().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
                })
        })
}

fn https_url(url: &str) -> bool {
    if url.len() > 4096 || url.trim() != url || !url.starts_with("https://") {
        return false;
    }
    let host = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or_default();
    !host.is_empty() && !host.contains('@') && !host.chars().any(char::is_whitespace)
}

fn is_open_license(license: &str) -> bool {
    matches!(
        license.trim(),
        "CC0-1.0"
            | "PDM-1.0"
            | "MIT"
            | "Apache-2.0"
            | "BSD-2-Clause"
            | "BSD-3-Clause"
            | "ISC"
            | "Zlib"
            | "Unlicense"
            | "MPL-2.0"
            | "LGPL-2.1-only"
            | "LGPL-2.1-or-later"
            | "LGPL-3.0-only"
            | "LGPL-3.0-or-later"
            | "GPL-2.0-only"
            | "GPL-2.0-or-later"
            | "GPL-3.0-only"
            | "GPL-3.0-or-later"
            | "AGPL-3.0-only"
            | "AGPL-3.0-or-later"
            | "CC-BY-2.0"
            | "CC-BY-2.5"
            | "CC-BY-3.0"
            | "CC-BY-4.0"
            | "CC-BY-SA-2.0"
            | "CC-BY-SA-2.5"
            | "CC-BY-SA-3.0"
            | "CC-BY-SA-4.0"
    )
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{:.1} MiB", bytes as f64 / (1u64 << 20) as f64)
    } else {
        format!("{:.0} KiB", bytes.max(1) as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(
        url: &str,
        install: &str,
        size: Option<u64>,
        sha256: Option<&str>,
    ) -> serde_json::Value {
        let mut value = json!({
            "url": url,
            "format": "sf2",
            "install": install
        });
        if let Some(size) = size {
            value["size"] = json!(size);
        }
        if let Some(sha256) = sha256 {
            value["sha256"] = json!(sha256);
        }
        value
    }

    fn bank(
        license: &str,
        redistributable: bool,
        files: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        json!({
            "slug":"test/bank",
            "name":"Warm Keys",
            "vendor":"FreePats",
            "description":"A test bank",
            "source":"https://example.org/source",
            "license":license,
            "license_url":"https://example.org/license",
            "redistributable":redistributable,
            "kind":"instrument",
            "tags":["piano","keys"],
            "files":files
        })
    }

    fn registry(banks: Vec<serde_json::Value>) -> Vec<u8> {
        serde_json::to_vec(&json!({"schema_version":1,"soundfonts":banks})).unwrap()
    }

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn parses_verified_direct_banks_and_keeps_archive_banks_as_source_links() {
        let direct = bank(
            "CC0-1.0",
            true,
            vec![file(
                "https://cdn.example.org/warm.sf2",
                "file",
                Some(10_000),
                Some(HASH),
            )],
        );
        let mut archive = bank(
            "CC-BY-4.0",
            true,
            vec![file(
                "https://cdn.example.org/warm.7z",
                "archive",
                Some(10_000),
                Some(HASH),
            )],
        );
        archive["slug"] = json!("test/archive");
        let items = parse_registry(&registry(vec![direct, archive])).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|item| item.download.is_some()));
        assert!(items.iter().any(|item| item.download.is_none()));
        assert!(items.iter().all(|item| item.vendor == "FreePats"));
    }

    #[test]
    fn refuses_non_open_non_redistributable_and_unknown_licences() {
        let licenses = [
            ("CC-BY-NC-4.0", true),
            ("CC-BY-ND-4.0", true),
            ("LicenseRef-custom", true),
            ("MIT", false),
        ];
        let banks = licenses
            .iter()
            .map(|(license, redistributable)| {
                bank(
                    license,
                    *redistributable,
                    vec![file(
                        "https://cdn.example.org/warm.sf2",
                        "file",
                        Some(10_000),
                        Some(HASH),
                    )],
                )
            })
            .collect();
        assert!(parse_registry(&registry(banks)).unwrap().is_empty());
    }

    #[test]
    fn direct_download_requires_https_sf2_size_and_sha256() {
        let bad = [
            file(
                "http://cdn.example.org/warm.sf2",
                "file",
                Some(10_000),
                Some(HASH),
            ),
            file(
                "https://cdn.example.org/warm.sf3",
                "file",
                Some(10_000),
                Some(HASH),
            ),
            file(
                "https://cdn.example.org/warm.sf2",
                "file",
                Some(10_000),
                None,
            ),
            file(
                "https://cdn.example.org/warm.sf2",
                "file",
                Some(MAX_BANK_BYTES + 1),
                Some(HASH),
            ),
            file(
                "https://cdn.example.org/warm.sf2",
                "archive",
                Some(10_000),
                Some(HASH),
            ),
        ];
        for entry in bad {
            let items =
                parse_registry(&registry(vec![bank("CC0-1.0", true, vec![entry])])).unwrap();
            assert_eq!(items.len(), 1);
            assert!(items[0].download.is_none());
        }
    }

    #[test]
    fn rejects_registry_ids_with_path_segments_and_urls_without_https_sources() {
        let mut invalid = bank(
            "CC0-1.0",
            true,
            vec![file(
                "https://cdn.example.org/warm.sf2",
                "file",
                Some(10_000),
                Some(HASH),
            )],
        );
        invalid["slug"] = json!("../bank");
        assert!(parse_registry(&registry(vec![invalid])).unwrap().is_empty());

        let mut invalid_source = bank(
            "CC0-1.0",
            true,
            vec![file(
                "https://cdn.example.org/warm.sf2",
                "file",
                Some(10_000),
                Some(HASH),
            )],
        );
        invalid_source["source"] = json!("http://example.org/bank");
        assert!(
            parse_registry(&registry(vec![invalid_source]))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn validates_schema_and_registry_size() {
        assert!(parse_registry(br#"{"schema_version":2,"soundfonts":[]}"#).is_err());
        assert!(parse_registry(&vec![b' '; MAX_REGISTRY_BYTES as usize + 1]).is_err());
    }

    #[test]
    fn filters_search_by_name_vendor_tags_provider_and_kind() {
        let entry = parse_registry(&registry(vec![bank(
            "CC0-1.0",
            true,
            vec![file(
                "https://cdn.example.org/warm.sf2",
                "file",
                Some(10_000),
                Some(HASH),
            )],
        )]))
        .unwrap()
        .remove(0);
        assert!(entry.matches("piano", Kind::All, Provider::FreePats));
        assert!(entry.matches("warm", Kind::Instrument, Provider::All));
        assert!(!entry.matches("warm", Kind::DrumKit, Provider::All));
        assert!(!entry.matches("warm", Kind::All, Provider::Community));
    }
}
