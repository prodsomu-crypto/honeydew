//! ccMixter searchable-upload adapter. Only explicit CC/public-domain licences and direct media enclosures are admitted.
use super::sounds::{SoundAsset, category_from_tags, extract_music_metadata};

pub const SEARCH_ENDPOINT: &str = "https://ccmixter.org/api/pool/search";

pub fn search_url(query: &str, page: u32, page_size: u8) -> String {
    format!(
        "{SEARCH_ENDPOINT}?query={}&type=all&limit={}&offset={}&format=rss",
        encode_query(query.trim()),
        page_size.clamp(1, 20),
        page.saturating_sub(1) * u32::from(page_size.clamp(1, 20))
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

pub fn parse_feed(xml: &str) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    if !xml.trim_start().starts_with("<?xml") && !xml.contains("<rss") && !xml.contains("<feed") {
        return Err("ccMixter returned a response that is not an RSS/Atom feed.".into());
    }
    let mut assets = Vec::new();
    let mut scanned = 0usize;
    for item in xml.split("</item>").filter(|s| s.contains("<item")) {
        scanned += 1;
        if let Some(asset) = parse_item(item) {
            assets.push(asset);
        }
    }
    if scanned == 0 {
        for item in xml.split("</entry>").filter(|s| s.contains("<entry")) {
            scanned += 1;
            if let Some(asset) = parse_item(item) {
                assets.push(asset);
            }
        }
    }
    let total = find_tag(xml, &["total", "opensearch:totalresults"])
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(scanned as u64);
    Ok((total, scanned, assets))
}

fn parse_item(block: &str) -> Option<SoundAsset> {
    let title = find_tag(block, &["title"])?;
    let page_raw = find_tag(block, &["guid", "id"])
        .or_else(|| find_tag(block, &["link"]))
        .or_else(|| find_atom_link_attribute(block, "alternate", "href"))?;
    let page_url = normalize_ccmixter_url(&page_raw)?;
    let download_raw = find_attribute(block, &["enclosure", "media:content", "content"], "url")
        .or_else(|| find_atom_enclosure(block))?;
    let download_url = normalize_ccmixter_url(&download_raw)?;
    let mime = find_attribute(block, &["enclosure", "media:content"], "type")
        .or_else(|| find_atom_link_attribute(block, "enclosure", "type"));
    if !supported_audio_resource(&download_url, mime.as_deref()) {
        return None;
    }
    let license_raw = find_license_url(block)?;
    let license_id = normalize_license(&license_raw)?;
    let creator = find_tag(block, &["dc:creator", "creator", "author"])
        .unwrap_or_else(|| "Unknown creator".into());
    let description = find_tag(block, &["description", "summary"]).unwrap_or_default();
    let mut tags = if description.is_empty() {
        Vec::new()
    } else {
        vec![description.chars().take(80).collect()]
    };
    if let Some(subject) = find_tag(block, &["dc:subject", "subject", "media:keywords"]) {
        tags.push(subject);
    }
    let mut music_texts = tags.clone();
    if !description.is_empty() {
        music_texts.push(description);
    }
    let (tempo_bpm, musical_key) = extract_music_metadata(&music_texts);
    let attribution = find_tag(block, &["cc:license", "license"]);
    let asset = SoundAsset {
        id: format!("ccmixter:{}", stable_id(&page_url)),
        title,
        creator,
        category: category_from_tags(&tags),
        duration_seconds: None,
        sample_rate: None,
        tempo_bpm,
        musical_key,
        page_url,
        download_url,
        license_id,
        license_url: Some(secure_url(&license_raw)),
        attribution,
        tags,
    };
    asset.is_downloadable().then_some(asset)
}

fn find_tag(block: &str, names: &[&str]) -> Option<String> {
    for name in names {
        let prefix = format!("<{name}");
        let Some(start) = block.find(&prefix) else {
            continue;
        };
        let Some(open_end) = block[start..].find('>').map(|n| n + start + 1) else {
            continue;
        };
        let close = format!("</{name}>");
        let Some(end) = block[open_end..].find(&close).map(|n| n + open_end) else {
            continue;
        };
        let value = block[open_end..end].trim();
        if !value.is_empty() {
            return Some(xml_unescape(value));
        }
    }
    None
}

fn find_attribute(block: &str, tags: &[&str], attribute: &str) -> Option<String> {
    for tag in tags {
        let needle = format!("<{tag}");
        let Some(start) = block.find(&needle) else {
            continue;
        };
        let Some(end) = block[start..].find('>').map(|n| n + start) else {
            continue;
        };
        let open = &block[start..=end];
        let attr = format!("{attribute}=");
        let Some(at) = open.find(&attr).map(|n| n + attr.len()) else {
            continue;
        };
        let Some(quote) = open.as_bytes().get(at).copied() else {
            continue;
        };
        if quote != b'\'' && quote != b'"' {
            continue;
        }
        let rest = &open[at + 1..];
        let Some(stop) = rest.find(quote as char) else {
            continue;
        };
        return Some(xml_unescape(&rest[..stop]));
    }
    None
}

fn find_atom_link_attribute(block: &str, relation: &str, attribute: &str) -> Option<String> {
    for open in block.split("<link").skip(1) {
        let Some(end) = open.find('>') else {
            continue;
        };
        let tag = &open[..end];
        if attribute_value(tag, "rel").as_deref() == Some(relation)
            && let Some(value) = attribute_value(tag, attribute)
        {
            return Some(xml_unescape(&value));
        }
    }
    None
}

fn supported_audio_resource(url: &str, mime: Option<&str>) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    let extension_ok = [".wav", ".wave", ".flac", ".ogg", ".mp3", ".aif", ".aiff"]
        .iter()
        .any(|extension| path.ends_with(extension));
    let mime_ok = mime.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "audio/wav"
                | "audio/x-wav"
                | "audio/flac"
                | "audio/x-flac"
                | "audio/ogg"
                | "application/ogg"
                | "audio/mpeg"
                | "audio/mp3"
                | "audio/aiff"
                | "audio/x-aiff"
        )
    });
    extension_ok || mime_ok
}

fn find_atom_enclosure(block: &str) -> Option<String> {
    for open in block.split("<link").skip(1) {
        let Some(end) = open.find('>') else {
            continue;
        };
        let tag = &open[..end];
        if attribute_value(tag, "rel").as_deref() != Some("enclosure") {
            continue;
        }
        if let Some(href) = attribute_value(tag, "href") {
            return Some(xml_unescape(&href));
        }
    }
    None
}

fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let at = tag.find(&format!("{name}="))? + name.len() + 1;
    let quote = tag.as_bytes().get(at).copied()?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let rest = &tag[at + 1..];
    let stop = rest.find(quote as char)?;
    Some(rest[..stop].to_owned())
}

fn find_license_url(block: &str) -> Option<String> {
    if let Some(value) = find_attribute(block, &["cc:license", "license"], "rdf:resource") {
        return Some(value);
    }
    for open in block.split("<link").skip(1) {
        let Some(end) = open.find('>') else {
            continue;
        };
        let tag = &open[..end];
        if attribute_value(tag, "rel").as_deref() == Some("license")
            && let Some(href) = attribute_value(tag, "href")
        {
            return Some(xml_unescape(&href));
        }
    }
    if let Some(value) = find_tag(block, &["cc:license", "license", "rights"])
        && (value.contains("creativecommons.org") || value.contains("publicdomain"))
    {
        return Some(value);
    }
    for prefix in [
        "https://creativecommons.org/licenses/",
        "http://creativecommons.org/licenses/",
        "https://creativecommons.org/publicdomain/zero/",
        "http://creativecommons.org/publicdomain/zero/",
    ] {
        if let Some(start) = block.find(prefix) {
            let rest = &block[start..];
            let end = rest.find(['"', '\'', '<', ' ', '&']).unwrap_or(rest.len());
            return Some(rest[..end].to_owned());
        }
    }
    None
}

fn normalize_license(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let prefix = if value.contains("publicdomain/zero") || value == "cc0" {
        "CC0"
    } else if value.contains("publicdomain/mark") || value.contains("public domain mark") {
        "PDM"
    } else if value.contains("/by-nc-sa/") || value.contains("cc-by-nc-sa") {
        "CC-BY-NC-SA"
    } else if value.contains("/by-nc/") || value.contains("cc-by-nc") {
        "CC-BY-NC"
    } else if value.contains("/by-sa/") || value.contains("cc-by-sa") {
        "CC-BY-SA"
    } else if value.contains("/by/") || value.contains("cc-by") {
        "CC-BY"
    } else {
        return None;
    };
    if prefix == "CC0" {
        Some("CC0-1.0".into())
    } else if prefix == "PDM" {
        Some("PDM".into())
    } else {
        let version = if value.contains("2.5") {
            "2.5"
        } else if value.contains("2.0") {
            "2.0"
        } else if value.contains("3.0") {
            "3.0"
        } else if value.contains("4.0") {
            "4.0"
        } else {
            return None;
        };
        Some(format!("{prefix}-{version}"))
    }
}

fn secure_url(url: &str) -> String {
    url.replace("http://", "https://")
}

fn normalize_ccmixter_url(url: &str) -> Option<String> {
    let secure = if url.starts_with("https://") {
        url.to_owned()
    } else if url.starts_with("http://") {
        url.replacen("http://", "https://", 1)
    } else {
        return None;
    };
    let rest = secure.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    (host == "ccmixter.org" || host.ends_with(".ccmixter.org")).then_some(secure)
}

fn stable_id(url: &str) -> String {
    let path = url.strip_prefix("https://ccmixter.org/").unwrap_or(url);
    let clean = path
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect::<String>();
    if clean.is_empty() {
        "sound".into()
    } else {
        clean
    }
}

fn xml_unescape(s: &str) -> String {
    let trimmed = s.trim();
    let value = trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|inner| inner.strip_suffix("]]>"))
        .unwrap_or(trimmed);
    let mut clean = String::with_capacity(value.len());
    let mut in_tag = false;
    for ch in value.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => clean.push(ch),
            _ => {}
        }
    }
    clean
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_url_uses_query_api_and_pagination() {
        let url = search_url("piano & tape", 2, 20);
        assert!(url.contains("format=rss"));
        assert!(url.contains("type=all"));
        assert!(url.contains("query=piano%20%26%20tape"));
        assert!(url.contains("piano%20%26%20tape"));
        assert!(url.contains("offset=20"));
    }
    #[test]
    fn parses_enclosed_cc_audio_and_preserves_attribution() {
        let xml = r#"<?xml version="1.0"?><rss><channel><item><title>Warm Keys</title><link>https://ccmixter.org/files/maker/123</link><guid>https://ccmixter.org/files/maker/123</guid><dc:creator>maker</dc:creator><description>Tempo: 94 BPM; Key: F minor</description><enclosure url="https://ccmixter.org/content/maker/123.mp3" type="audio/mpeg"/><cc:license rdf:resource="http://creativecommons.org/licenses/by/4.0/"/></item></channel></rss>"#;
        let (total, scanned, assets) = parse_feed(xml).unwrap();
        assert_eq!((total, scanned, assets.len()), (1, 1, 1));
        assert!(assets[0].id.starts_with("ccmixter:"));
        assert_eq!(assets[0].license_id, "CC-BY-4.0");
        assert_eq!(assets[0].tempo_bpm, Some(94.0));
        assert_eq!(assets[0].musical_key.as_deref(), Some("F minor"));
        assert!(assets[0].attribution_text().unwrap().contains("maker"));
    }
    #[test]
    fn accepts_atom_enclosures_and_upgrades_only_trusted_http_urls() {
        let atom = r#"<?xml version="1.0"?><feed><entry><title><![CDATA[Soft Piano]]></title><id>https://ccmixter.org/files/artist/55</id><author><name>Maker</name></author><link rel="enclosure" href="http://ccmixter.org/content/artist/55.mp3"/><link rel="license" href="https://creativecommons.org/licenses/by/4.0/"/><rights>CC BY</rights></entry></feed>"#;
        let (_, scanned, assets) = parse_feed(atom).unwrap();
        assert_eq!(scanned, 1);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].title, "Soft Piano");
        assert_eq!(assets[0].creator, "Maker");
        assert_eq!(assets[0].page_url, "https://ccmixter.org/files/artist/55");
        assert_eq!(
            assets[0].download_url,
            "https://ccmixter.org/content/artist/55.mp3"
        );
    }
    #[test]
    fn skips_unlicensed_unsupported_and_untrusted_feed_entries() {
        let bad = r#"<?xml version="1.0"?><rss><channel><item><title>x</title><link>https://ccmixter.org/files/x/1</link><enclosure url="https://ccmixter.org/x.mp3"/><cc:license rdf:resource="https://creativecommons.org/licenses/by-nd/4.0/"/></item></channel></rss>"#;
        assert!(parse_feed(bad).unwrap().2.is_empty());
        let untrusted = r#"<?xml version="1.0"?><rss><channel><item><title>x</title><link>https://evil.test/x</link><enclosure url="https://evil.test/x.mp3"/><cc:license rdf:resource="https://creativecommons.org/licenses/by/4.0/"/></item></channel></rss>"#;
        assert!(parse_feed(untrusted).unwrap().2.is_empty());
    }
}
