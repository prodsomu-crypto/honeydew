//! Wikimedia Commons audio search adapter. Only explicitly reusable CC/public-domain items are admitted.
use super::sounds::{SoundAsset, category_from_tags, extract_music_metadata};
use serde::Deserialize;

pub const SEARCH_ENDPOINT: &str = "https://commons.wikimedia.org/w/api.php";

pub fn search_url(query: &str, page: u32, page_size: u8) -> String {
    format!(
        "{SEARCH_ENDPOINT}?action=query&generator=search&gsrnamespace=6&gsrsearch={}&gsrlimit={}&gsroffset={}&prop=imageinfo%7Ccategories&iiprop=url%7Cmime%7Csize%7Cextmetadata&iilimit=1&cllimit=10&format=json&formatversion=2",
        encode_query(&format!("filetype:audio {}", query.trim())),
        page_size.clamp(1, 50),
        page.saturating_sub(1) * u32::from(page_size.clamp(1, 50)),
    )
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
    pub query: Option<Query>,
}
#[derive(Debug, Deserialize)]
pub struct Query {
    #[serde(default)]
    pub searchinfo: Option<SearchInfo>,
    #[serde(default)]
    pub pages: Vec<Page>,
}
#[derive(Debug, Deserialize)]
pub struct SearchInfo {
    #[serde(default)]
    pub totalhits: u64,
}
#[derive(Debug, Deserialize)]
pub struct Page {
    pub pageid: u64,
    pub title: String,
    #[serde(default)]
    pub imageinfo: Vec<ImageInfo>,
    #[serde(default)]
    pub categories: Vec<CategoryInfo>,
}
#[derive(Debug, Deserialize)]
pub struct CategoryInfo {
    pub title: String,
}
#[derive(Debug, Deserialize)]
pub struct ImageInfo {
    pub url: String,
    pub descriptionurl: String,
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub extmetadata: ExtMetadata,
}
#[derive(Debug, Default, Deserialize)]
pub struct ExtMetadata {
    #[serde(rename = "Artist", default)]
    pub artist: Option<MetadataValue>,
    #[serde(rename = "Credit", default)]
    pub credit: Option<MetadataValue>,
    #[serde(rename = "LicenseShortName", default)]
    pub license_short_name: Option<MetadataValue>,
    #[serde(rename = "LicenseUrl", default)]
    pub license_url: Option<MetadataValue>,
    #[serde(rename = "Attribution", default)]
    pub attribution: Option<MetadataValue>,
    #[serde(rename = "ImageDescription", default)]
    pub image_description: Option<MetadataValue>,
}
#[derive(Debug, Deserialize)]
pub struct MetadataValue {
    pub value: String,
}

impl Page {
    pub fn into_asset(self) -> Option<SoundAsset> {
        let info = self.imageinfo.into_iter().next()?;
        if !is_audio_mime(&info.mime) || info.size == 0 || info.size > 32 * 1024 * 1024 {
            return None;
        }
        if !trusted_host(&info.url, "upload.wikimedia.org")
            || !trusted_host(&info.descriptionurl, "commons.wikimedia.org")
        {
            return None;
        }
        let license_raw = info
            .extmetadata
            .license_url
            .as_ref()
            .map(|v| v.value.trim())
            .filter(|v| !v.is_empty());
        let short = info
            .extmetadata
            .license_short_name
            .as_ref()
            .map(|v| v.value.as_str())
            .unwrap_or("");
        let license_id = normalize_license(license_raw.unwrap_or(short))?;
        let license_url = license_raw.map(|s| s.replace("http://", "https://"));
        let creator = info
            .extmetadata
            .artist
            .as_ref()
            .map(|v| clean_html(&v.value))
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                info.extmetadata
                    .credit
                    .as_ref()
                    .map(|v| clean_html(&v.value))
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| "Unknown creator".into());
        let tags = self
            .categories
            .into_iter()
            .map(|c| c.title.trim_start_matches("Category:").to_owned())
            .take(128)
            .collect::<Vec<_>>();
        let title = self
            .title
            .strip_prefix("File:")
            .unwrap_or(&self.title)
            .to_owned();
        let mut music_texts = tags.clone();
        if let Some(description) = info.extmetadata.image_description.as_ref() {
            let description = clean_html(&description.value);
            if !description.trim().is_empty() {
                music_texts.push(description);
            }
        }
        let (tempo_bpm, musical_key) = extract_music_metadata(&music_texts);
        let attribution = info
            .extmetadata
            .attribution
            .as_ref()
            .map(|v| clean_html(&v.value))
            .filter(|s| !s.trim().is_empty());
        let asset = SoundAsset {
            id: format!("wikimedia:{}", self.pageid),
            title,
            creator,
            category: category_from_tags(&tags),
            duration_seconds: None,
            sample_rate: None,
            tempo_bpm,
            musical_key,
            page_url: info.descriptionurl,
            download_url: info.url,
            license_id,
            license_url,
            attribution,
            tags,
        };
        asset.is_downloadable().then_some(asset)
    }
}

pub fn parse_search(bytes: &[u8]) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let response: SearchResponse = serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid Wikimedia Commons response: {e}"))?;
    let query = response
        .query
        .ok_or_else(|| "Wikimedia Commons returned no search data.".to_owned())?;
    let total = query.searchinfo.map_or(0, |info| info.totalhits);
    let scanned = query.pages.len();
    let assets = query
        .pages
        .into_iter()
        .filter_map(Page::into_asset)
        .collect();
    Ok((total, scanned, assets))
}

fn normalize_license(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let (prefix, version) = if value.contains("creativecommons.org/publicdomain/zero")
        || value == "cc0"
    {
        ("CC0", None)
    } else if value.contains("creativecommons.org/publicdomain/mark")
        || value.contains("public domain mark")
    {
        ("PDM", None)
    } else if value.contains("/by-nc-sa/")
        || value.starts_with("cc by-nc-sa")
        || value.starts_with("cc-by-nc-sa")
    {
        ("CC-BY-NC-SA", license_version(&value))
    } else if value.contains("/by-nc/")
        || value.starts_with("cc by-nc")
        || value.starts_with("cc-by-nc")
    {
        ("CC-BY-NC", license_version(&value))
    } else if value.contains("/by-sa/")
        || value.starts_with("cc by-sa")
        || value.starts_with("cc-by-sa")
    {
        ("CC-BY-SA", license_version(&value))
    } else if value.contains("/by/") || value.starts_with("cc by") || value.starts_with("cc-by") {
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

fn trusted_host(url: &str, expected: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.eq_ignore_ascii_case(expected)
}
fn is_audio_mime(mime: &str) -> bool {
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "audio/wav"
            | "audio/x-wav"
            | "audio/wave"
            | "audio/flac"
            | "audio/x-flac"
            | "audio/ogg"
            | "application/ogg"
            | "audio/vorbis"
            | "audio/x-vorbis+ogg"
            | "audio/mpeg"
            | "audio/mp3"
            | "audio/aiff"
            | "audio/x-aiff"
    )
}
fn clean_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_tag = false;
    for ch in value.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_url_escapes_query_and_paginates() {
        let url = search_url("kick & snare", 2, 20);
        assert!(url.contains("gsroffset=20"));
        assert!(url.contains("kick%20%26%20snare"));
        assert!(url.contains("prop=imageinfo%7Ccategories"));
    }
    #[test]
    fn converts_only_licensed_audio_from_trusted_commons_hosts() {
        let json = br#"{"query":{"searchinfo":{"totalhits":1},"pages":[{"pageid":42,"title":"File:Studio kick.wav","imageinfo":[{"url":"https://upload.wikimedia.org/audio/kick.wav","descriptionurl":"https://commons.wikimedia.org/wiki/File:Studio_kick.wav","mime":"audio/wav","size":1024,"extmetadata":{"Artist":{"value":"Producer"},"LicenseShortName":{"value":"CC BY 4.0"},"LicenseUrl":{"value":"https://creativecommons.org/licenses/by/4.0/"},"ImageDescription":{"value":"Tempo: 104 BPM; Key: A minor"}}}],"categories":[{"title":"Category:Drum sounds"}]}]}}"#;
        let (total, scanned, assets) = parse_search(json).unwrap();
        assert_eq!((total, scanned, assets.len()), (1, 1, 1));
        assert_eq!(assets[0].id, "wikimedia:42");
        assert_eq!(assets[0].license_id, "CC-BY-4.0");
        assert_eq!(assets[0].tempo_bpm, Some(104.0));
        assert_eq!(assets[0].musical_key.as_deref(), Some("A minor"));
        assert!(assets[0].attribution_text().unwrap().contains("Producer"));
    }
    #[test]
    fn rejects_untrusted_download_urls_and_unsupported_licenses() {
        let json = br#"{"query":{"pages":[{"pageid":1,"title":"File:bad.mp3","imageinfo":[{"url":"https://evil.example/bad.mp3","descriptionurl":"https://commons.wikimedia.org/wiki/File:bad.mp3","mime":"audio/mpeg","size":50,"extmetadata":{"LicenseUrl":{"value":"https://creativecommons.org/licenses/by-nd/4.0/"}}}]}]}}"#;
        let (_, _, assets) = parse_search(json).unwrap();
        assert!(assets.is_empty());
    }
}
