//! Internet Archive audio search adapter. Each item is licence-checked against its own metadata record.
use super::sounds::{SoundAsset, category_from_tags, extract_music_metadata};
use serde::Deserialize;
use serde_json::Value;

pub const SEARCH_ENDPOINT: &str = "https://archive.org/advancedsearch.php";
pub const METADATA_ENDPOINT: &str = "https://archive.org/metadata/";

pub fn search_url(query: &str, page: u32, page_size: u8) -> String {
    let escaped = query.trim().replace('\\', "\\\\").replace('"', "\\\"");
    let q = format!("mediatype:audio AND \"{escaped}\"");
    format!(
        "{SEARCH_ENDPOINT}?q={}&fl%5B%5D=identifier&rows={}&page={}&output=json",
        encode_query(&q),
        page_size.clamp(1, 20),
        page.max(1)
    )
}

pub fn metadata_url(identifier: &str) -> Option<String> {
    is_safe_identifier(identifier).then(|| format!("{METADATA_ENDPOINT}{identifier}"))
}

fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[derive(Debug, Deserialize)]
pub struct SearchResponse {
    #[serde(default)]
    pub response: Option<SearchEnvelope>,
}
#[derive(Debug, Deserialize)]
pub struct SearchEnvelope {
    #[serde(default, rename = "numFound")]
    pub num_found: u64,
    #[serde(default)]
    pub docs: Vec<SearchDoc>,
}
#[derive(Debug, Deserialize)]
pub struct SearchDoc {
    pub identifier: String,
}
#[derive(Debug, Deserialize)]
pub struct MetadataResponse {
    #[serde(default)]
    pub metadata: Option<ItemMetadata>,
    #[serde(default)]
    pub files: Vec<ItemFile>,
}
#[derive(Debug, Deserialize)]
pub struct ItemMetadata {
    #[serde(default)]
    pub title: Option<Value>,
    #[serde(default)]
    pub creator: Option<Value>,
    #[serde(default)]
    pub licenseurl: Option<String>,
    #[serde(default)]
    pub rights: Option<String>,
    #[serde(default)]
    pub subject: Option<Value>,
    #[serde(default)]
    pub description: Option<Value>,
    #[serde(default)]
    pub bpm: Option<Value>,
    #[serde(default)]
    pub tempo: Option<Value>,
    #[serde(default)]
    pub key: Option<Value>,
    #[serde(default)]
    pub musical_key: Option<Value>,
}
#[derive(Debug, Deserialize)]
pub struct ItemFile {
    pub name: String,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub size: Option<Value>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub private: Option<Value>,
}

impl MetadataResponse {
    pub fn into_asset(self, identifier: &str) -> Option<SoundAsset> {
        if !is_safe_identifier(identifier) {
            return None;
        }
        let metadata = self.metadata?;
        let license_raw = metadata
            .licenseurl
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(metadata.rights.as_deref())?;
        let license_id = normalize_license(license_raw)?;
        let license_url = metadata
            .licenseurl
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.replace("http://", "https://"));
        let title = value_to_string(metadata.title)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| identifier.to_owned());
        let creator = value_to_string(metadata.creator)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Unknown creator".to_owned());
        let tags = value_to_strings(metadata.subject.clone())
            .into_iter()
            .take(128)
            .collect::<Vec<_>>();
        let mut music_texts = tags.clone();
        if let Some(description) = value_to_string(metadata.description.clone()) {
            music_texts.push(description);
        }
        if let Some(tempo) = metadata.bpm.as_ref().or(metadata.tempo.as_ref()) {
            music_texts.push(format!(
                "Tempo: {} BPM",
                value_to_string(Some(tempo.clone())).unwrap_or_default()
            ));
        }
        if let Some(key) = metadata.key.as_ref().or(metadata.musical_key.as_ref()) {
            music_texts.push(format!(
                "Key: {}",
                value_to_string(Some(key.clone())).unwrap_or_default()
            ));
        }
        let (tempo_bpm, musical_key) = extract_music_metadata(&music_texts);
        let selected = self
            .files
            .into_iter()
            .filter(|f| {
                !is_private(f.private.as_ref())
                    && f.source.as_deref().is_none_or(|s| s == "original")
                    && file_size(f.size.as_ref()).is_none_or(|n| n <= 32 * 1024 * 1024 && n > 0)
                    && audio_extension(&f.name, f.format.as_deref()).is_some()
                    && !f.name.contains('/')
                    && !f.name.contains('\\')
                    && f.name != "."
                    && f.name != ".."
            })
            .min_by_key(|f| std::cmp::Reverse(file_size(f.size.as_ref()).unwrap_or(0)))?;
        let download_url = format!(
            "https://archive.org/download/{identifier}/{}",
            encode_query(&selected.name)
        );
        let asset = SoundAsset {
            id: format!("archive:{identifier}"),
            title,
            creator,
            category: category_from_tags(&tags),
            duration_seconds: None,
            sample_rate: None,
            tempo_bpm,
            musical_key,
            page_url: format!("https://archive.org/details/{identifier}"),
            download_url,
            license_id,
            license_url,
            attribution: None,
            tags,
        };
        asset.is_downloadable().then_some(asset)
    }
}

pub fn parse_search(bytes: &[u8]) -> Result<(u64, Vec<String>), String> {
    let response: SearchResponse = serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid Internet Archive search response: {e}"))?;
    let response = response
        .response
        .ok_or_else(|| "Internet Archive returned no search response.".to_owned())?;
    Ok((
        response.num_found,
        response
            .docs
            .into_iter()
            .filter(|d| is_safe_identifier(&d.identifier))
            .map(|d| d.identifier)
            .collect(),
    ))
}

pub fn parse_metadata(bytes: &[u8], identifier: &str) -> Result<Option<SoundAsset>, String> {
    let response: MetadataResponse = serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid Internet Archive metadata for {identifier}: {e}"))?;
    Ok(response.into_asset(identifier))
}

fn is_safe_identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn value_to_strings(value: Option<Value>) -> Vec<String> {
    match value {
        Some(Value::String(s)) => vec![s],
        Some(Value::Array(values)) => values
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

fn is_private(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(true)))
        || value
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1")
}

fn file_size(value: Option<&Value>) -> Option<u64> {
    value.and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
}

fn value_to_string(value: Option<Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s),
        Value::Array(values) => Some(
            values
                .into_iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn normalize_license(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let (prefix, version) = if value.contains("creativecommons.org/publicdomain/zero") {
        ("CC0", None)
    } else if value.contains("creativecommons.org/publicdomain/mark")
        || value.contains("public domain mark")
    {
        ("PDM", None)
    } else if value.contains("creativecommons.org/licenses/by-nc-sa/")
        || value.contains("cc by-nc-sa")
    {
        ("CC-BY-NC-SA", license_version(&value))
    } else if value.contains("creativecommons.org/licenses/by-nc/") || value.contains("cc by-nc") {
        ("CC-BY-NC", license_version(&value))
    } else if value.contains("creativecommons.org/licenses/by-sa/") || value.contains("cc by-sa") {
        ("CC-BY-SA", license_version(&value))
    } else if value.contains("creativecommons.org/licenses/by/") || value.contains("cc by") {
        ("CC-BY", license_version(&value))
    } else {
        return None;
    };
    Some(match (prefix, version) {
        ("CC0", _) => "CC0-1.0".to_owned(),
        ("PDM", _) => "PDM".to_owned(),
        (p, Some(v)) => format!("{p}-{v}"),
        (_, None) => return None,
    })
}

fn license_version(value: &str) -> Option<&'static str> {
    if value.contains("2.0") {
        Some("2.0")
    } else if value.contains("3.0") {
        Some("3.0")
    } else if value.contains("4.0") {
        Some("4.0")
    } else {
        None
    }
}

fn audio_extension(name: &str, format: Option<&str>) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".wav")
        || lower.ends_with(".wave")
        || format.is_some_and(|f| f.eq_ignore_ascii_case("wave") || f.eq_ignore_ascii_case("wav"))
    {
        Some("wav")
    } else if lower.ends_with(".flac") || format.is_some_and(|f| f.eq_ignore_ascii_case("flac")) {
        Some("flac")
    } else if lower.ends_with(".ogg")
        || format.is_some_and(|f| f.to_ascii_lowercase().contains("ogg"))
    {
        Some("ogg")
    } else if lower.ends_with(".mp3")
        || format.is_some_and(|f| f.to_ascii_lowercase().contains("mp3"))
    {
        Some("mp3")
    } else if lower.ends_with(".aif")
        || lower.ends_with(".aiff")
        || format.is_some_and(|f| f.to_ascii_lowercase().contains("aiff"))
    {
        Some("aiff")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_url_scopes_to_audio_and_bounds_pagination() {
        let url = search_url("drum loop & bass", 2, 20);
        assert!(url.contains("mediatype%3Aaudio"));
        assert!(url.contains("rows=20&page=2"));
        assert!(url.contains("%26"));
    }
    #[test]
    fn rejects_unsafe_identifiers_and_builds_safe_metadata_urls() {
        assert_eq!(metadata_url("../x"), None);
        assert_eq!(
            metadata_url("good-item_2").unwrap(),
            "https://archive.org/metadata/good-item_2"
        );
    }
    #[test]
    fn converts_public_cc_audio_item_and_filters_restricted_files() {
        let json = br#"{"metadata":{"title":"Studio drum hit","creator":["Maker"],"licenseurl":"http://creativecommons.org/licenses/by/4.0/","subject":["drums","one-shot"],"description":"Tempo: 110 BPM; Key: D minor"},"files":[{"name":"secret.wav","format":"WAVE","size":"100","private":"true","source":"original"},{"name":"song.wav","format":"WAVE","size":"1024","source":"original"}]}"#;
        let asset = parse_metadata(json, "asset-123").unwrap().unwrap();
        assert_eq!(asset.id, "archive:asset-123");
        assert_eq!(asset.license_id, "CC-BY-4.0");
        assert_eq!(asset.tempo_bpm, Some(110.0));
        assert_eq!(asset.musical_key.as_deref(), Some("D minor"));
        assert!(asset.download_url.ends_with("song.wav"));
        assert!(asset.attribution_text().unwrap().contains("Maker"));
    }
    #[test]
    fn refuses_unknown_licenses_and_unsafe_item_names() {
        let json = br#"{"metadata":{"title":"Unknown","licenseurl":"All Rights Reserved"},"files":[{"name":"../../bad.wav","format":"WAVE","size":"100"}]}"#;
        assert!(parse_metadata(json, "item").unwrap().is_none());
    }
}
