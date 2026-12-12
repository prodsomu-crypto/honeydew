//! Openverse's anonymous audio-search adapter. Result URLs, licences and metadata are untrusted.
use serde::Deserialize;
use serde_json::Value;

use super::sounds::{SoundAsset, category_from_tags, extract_music_metadata};

pub const SEARCH_ENDPOINT: &str = "https://api.openverse.org/v1/audio/";

pub fn search_url(query: &str, page: u32, page_size: u8) -> String {
    format!(
        "{SEARCH_ENDPOINT}?q={}&page={}&page_size={}&license=cc0,pdm,by,by-sa,by-nc,by-nc-sa&extension=wav,flac,ogg,mp3,aif,aiff&mature=false",
        encode_query(query),
        page.max(1),
        page_size.clamp(1, 50),
    )
}

fn encode_query(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[derive(Debug, Deserialize)]
pub struct SearchResponse {
    #[serde(default)]
    pub result_count: u64,
    #[serde(default)]
    pub results: Vec<AudioResult>,
}

#[derive(Debug, Deserialize)]
pub struct AudioResult {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub foreign_landing_url: Option<String>,
    pub license: String,
    #[serde(default)]
    pub license_version: Option<String>,
    #[serde(default)]
    pub license_url: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    /// Openverse returns this value in milliseconds.
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default, alias = "bpm", alias = "tempo")]
    pub tempo_bpm: Option<Value>,
    #[serde(default, alias = "musical_key")]
    pub key: Option<Value>,
    #[serde(default)]
    pub tags: Vec<Tag>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Tag {
    Text(String),
    Named { name: String },
}

impl Tag {
    fn into_name(self) -> String {
        match self {
            Self::Text(name) | Self::Named { name } => name,
        }
    }
}

impl AudioResult {
    pub fn into_asset(self) -> Option<SoundAsset> {
        let license_id = normalized_license(
            &self.license,
            self.license_version.as_deref().unwrap_or_default(),
        )?;
        let title = self.title.filter(|title| !title.trim().is_empty())?;
        let download_url = self.url.filter(|url| !url.trim().is_empty())?;
        let page_url = self
            .foreign_landing_url
            .filter(|url| !url.trim().is_empty())?;
        let mut tags: Vec<String> = self.tags.into_iter().map(Tag::into_name).collect();
        if let Some(source) = self.source.filter(|value| !value.trim().is_empty()) {
            tags.push(format!("source:{source}"));
        }
        if let Some(provider) = self.provider.filter(|value| !value.trim().is_empty()) {
            tags.push(format!("provider:{provider}"));
        }
        let license_url = self.license_url.filter(|url| !url.trim().is_empty());
        let mut music_texts = tags.clone();
        if let Some(tempo) = self.tempo_bpm.as_ref() {
            music_texts.push(format!("Tempo: {} BPM", provider_value_text(tempo)));
        }
        if let Some(key) = self.key.as_ref() {
            music_texts.push(format!("Key: {}", provider_value_text(key)));
        }
        let (tempo_bpm, musical_key) = extract_music_metadata(&music_texts);
        let asset = SoundAsset {
            id: format!("openverse:{}", self.id),
            title,
            creator: self
                .creator
                .filter(|creator| !creator.trim().is_empty())
                .unwrap_or_else(|| "Unknown creator".into()),
            category: category_from_tags(&tags),
            duration_seconds: self
                .duration
                .filter(|ms| ms.is_finite() && (0.0..=86_400_000.0).contains(ms))
                .map(|ms| (ms / 1000.0) as f32),
            sample_rate: self.sample_rate,
            tempo_bpm,
            musical_key,
            page_url,
            download_url,
            license_id,
            license_url,
            attribution: self.attribution,
            tags,
        };
        asset.is_downloadable().then_some(asset)
    }
}

fn provider_value_text(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

fn normalized_license(license: &str, version: &str) -> Option<String> {
    let license = license.trim().to_ascii_lowercase();
    let version = version.trim();
    let version = if version.is_empty() { "4.0" } else { version };
    match license.as_str() {
        "cc0" | "zero" => Some("CC0-1.0".into()),
        "pdm" | "publicdomainmark" => Some("PDM".into()),
        "by" | "cc-by" => {
            matches!(version, "2.0" | "3.0" | "4.0").then(|| format!("CC-BY-{version}"))
        }
        "by-sa" | "cc-by-sa" => {
            matches!(version, "2.0" | "3.0" | "4.0").then(|| format!("CC-BY-SA-{version}"))
        }
        "by-nc-sa" | "cc-by-nc-sa" => {
            matches!(version, "2.0" | "3.0" | "4.0").then(|| format!("CC-BY-NC-SA-{version}"))
        }
        "by-nc" | "cc-by-nc" => {
            matches!(version, "2.0" | "3.0" | "4.0").then(|| format!("CC-BY-NC-{version}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_query_is_encoded_and_license_and_file_filters_are_restrictive() {
        let url = search_url("one shot drums & fills", 0, 90);
        assert!(url.contains("q=one%20shot%20drums%20%26%20fills"));
        assert!(url.contains("page=1&page_size=50"));
        assert!(url.contains("license=cc0,pdm,by,by-sa,by-nc,by-nc-sa"));
        assert!(url.contains("extension=wav,flac,ogg,mp3,aif,aiff"));
    }

    #[test]
    fn only_supported_editable_licenses_are_normalized() {
        assert_eq!(normalized_license("cc0", ""), Some("CC0-1.0".into()));
        assert_eq!(normalized_license("by", "4.0"), Some("CC-BY-4.0".into()));
        assert_eq!(
            normalized_license("by-nc", "3.0"),
            Some("CC-BY-NC-3.0".into())
        );
        assert_eq!(
            normalized_license("by-sa", "4.0"),
            Some("CC-BY-SA-4.0".into())
        );
        assert_eq!(
            normalized_license("by-nc-sa", "4.0"),
            Some("CC-BY-NC-SA-4.0".into())
        );
        assert_eq!(normalized_license("pdm", ""), Some("PDM".into()));
        assert_eq!(normalized_license("by-nd", "4.0"), None);
        assert_eq!(normalized_license("sampling+", "1.0"), None);
    }

    #[test]
    fn converts_provider_and_source_metadata_and_millisecond_duration() {
        let json = r#"{
            "id":"abc-123","title":"Studio kick one shot","creator":"Maker",
            "url":"https://media.example.org/kick.wav",
            "foreign_landing_url":"https://source.example.org/kick",
            "license":"by","license_version":"4.0",
            "license_url":"https://creativecommons.org/licenses/by/4.0/",
            "source":"Example Archive","provider":"archive",
            "duration":800,"sample_rate":44100,"tempo_bpm":124,"key":"F minor",
            "tags":[{"name":"kick"},{"name":"drum"}]
        }"#;
        let result: AudioResult = serde_json::from_str(json).unwrap();
        let asset = result.into_asset().unwrap();
        assert_eq!(asset.id, "openverse:abc-123");
        assert_eq!(asset.category, crate::content::sounds::Category::Drums);
        assert!(asset.tags.iter().any(|tag| tag == "source:Example Archive"));
        assert!(asset.tags.iter().any(|tag| tag == "provider:archive"));
        assert_eq!(asset.duration_seconds, Some(0.8));
        assert_eq!(asset.tempo_bpm, Some(124.0));
        assert_eq!(asset.musical_key.as_deref(), Some("F minor"));
        assert_eq!(
            asset.accepted_license(),
            Some(crate::content::sounds::SoundLicense::CcBy)
        );
    }

    #[test]
    fn converts_openverse_sharealike_response_without_dropping_it() {
        let json = r#"{
            "id":"share-alike-id","title":"Percussion loop","creator":"Maker",
            "url":"https://media.example.org/loop.ogg",
            "foreign_landing_url":"https://archive.example.org/loop",
            "license":"by-nc-sa","license_version":"4.0",
            "license_url":"https://creativecommons.org/licenses/by-nc-sa/4.0/",
            "duration":2400,"sample_rate":48000,"tags":["loop","percussion"]
        }"#;
        let asset = serde_json::from_str::<AudioResult>(json)
            .unwrap()
            .into_asset()
            .expect("Openverse BY-NC-SA results are reusable with their terms retained");
        assert_eq!(asset.license_id, "CC-BY-NC-SA-4.0");
        assert_eq!(
            asset.accepted_license(),
            Some(crate::content::sounds::SoundLicense::CcByNcSa)
        );
        assert!(asset.attribution_text().unwrap().contains("Maker"));
    }

    #[test]
    fn accepts_string_tags_and_skips_missing_media_urls() {
        let json = r#"{
            "id":"id-2","title":"Percussion","url":"https://media.example.org/hat.ogg",
            "foreign_landing_url":"https://archive.example.org/hat","license":"cc0",
            "tags":["hat","percussion"]
        }"#;
        let parsed: AudioResult = serde_json::from_str(json).unwrap();
        let asset = parsed.into_asset().unwrap();
        assert_eq!(asset.category, crate::content::sounds::Category::Drums);

        let missing = r#"{"id":"id-3","title":"No audio","license":"cc0"}"#;
        let parsed: AudioResult = serde_json::from_str(missing).unwrap();
        assert!(parsed.into_asset().is_none());
    }
}
