//! Honeydew Sounds: in-panel sound discovery, preview, source download and local sample browsing.

use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::mpsc::Receiver;

use eframe::egui;

use super::sample_picker;
use crate::audio_link::AudioLink;
use crate::content::sounds::{Category, SoundAsset};
use crate::project_files::ProjectFiles;
use crate::ui::UiCtx;
use crate::ui::preset_picker::{PickerAction, PresetPicker};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use honeydew_audio::device::AudioCommand;

const SEARCH_PAGE_SIZE: u8 = 20;
const MAX_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ORIGINAL_BYTES: u64 = 256 * 1024 * 1024;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::Arc;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::thread;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogProvider {
    Openverse,
    WikimediaCommons,
    InternetArchive,
    CcMixter,
}
impl CatalogProvider {
    fn label(self) -> &'static str {
        match self {
            Self::Openverse => "Openverse",
            Self::WikimediaCommons => "Wikimedia Commons",
            Self::InternetArchive => "Internet Archive",
            Self::CcMixter => "ccMixter",
        }
    }
}
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
struct ProviderReport {
    provider: CatalogProvider,
    total: u64,
    scanned: usize,
    accepted: usize,
    error: Option<String>,
}
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
struct AggregateSearch {
    reports: Vec<ProviderReport>,
    assets: Vec<SoundAsset>,
    total: u64,
    has_more: bool,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
struct DownloadReady {
    sample: honeydew_audio::sample::SampleData,
    bytes: Vec<u8>,
    extension: String,
    original: bool,
    tempo_bpm: Option<f32>,
    key: Option<String>,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
struct CachedDownload {
    id: String,
    bytes: Vec<u8>,
    extension: String,
    original: bool,
    tempo_bpm: Option<f32>,
    key: Option<String>,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
type SearchResult = Result<AggregateSearch, String>;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
type DownloadResult = Result<DownloadReady, String>;

/// State for the provider catalogue and the existing local sample browser.
#[derive(Default)]
pub struct State {
    query: String,
    category: Option<Category>,
    results: Vec<SoundAsset>,
    selected: Option<usize>,
    page: u32,
    total: u64,
    has_more: bool,
    provider_status: String,
    status: String,
    local_browser: bool,
    local_picker: Option<PresetPicker>,
    local_loading: Option<(PathBuf, sample_picker::Decoding)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    search: Option<Receiver<SearchResult>>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    download: Option<(String, Receiver<DownloadResult>)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    cached_download: Option<CachedDownload>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    playing: bool,
}

impl State {
    pub(super) fn stop_sample(&mut self, audio: &mut AudioLink) {
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        if self.playing {
            audio.send(AudioCommand::Preview(None));
            self.playing = false;
        }
        if let Some(picker) = &mut self.local_picker {
            picker.stop_sample();
            sample_picker::preview(picker, audio);
        }
    }

    pub(super) fn leave(&mut self, files: &mut ProjectFiles, audio: &mut AudioLink) {
        self.stop_sample(audio);
        self.close_local(files, audio);
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        {
            self.search = None;
            self.download = None;
        }
    }

    fn close_local(&mut self, _files: &mut ProjectFiles, audio: &mut AudioLink) {
        if let Some(picker) = &mut self.local_picker {
            picker.closing();
            sample_picker::preview(picker, audio);
        }
        self.local_picker = None;
        self.local_loading = None;
        self.local_browser = false;
    }

    fn poll_local(&mut self, _files: &mut ProjectFiles, audio: &mut AudioLink) {
        let local_result = self
            .local_loading
            .as_ref()
            .map(|(_, decoding)| decoding.done());
        if let Some(result) = local_result {
            match result {
                Ok(decoded) => {
                    let path = self
                        .local_loading
                        .as_ref()
                        .map(|(path, _)| path.clone())
                        .unwrap_or_default();
                    self.local_loading = None;
                    let wave = decoded.wave;
                    if let (Some(picker), Some(wave)) = (&mut self.local_picker, wave) {
                        sample_picker::show_strip(picker, &path, Some(wave));
                    } else if let Some(error) = decoded.error {
                        self.status = error;
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.local_loading = None;
                    self.status = "Could not decode the selected local sound.".into();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(picker) = &mut self.local_picker {
            sample_picker::preview(picker, audio);
        }
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn begin_search(&mut self) {
        if self.search.is_some() || self.download.is_some() {
            self.status = "Wait for the current sound operation to finish.".into();
            return;
        }
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            self.status = "Enter a sound search first.".into();
            return;
        }
        if query.len() > 256 {
            self.status = "Search text is too long (maximum 256 characters).".into();
            return;
        }
        if self.page <= 1 {
            self.results.clear();
            self.selected = None;
            self.total = 0;
            self.has_more = false;
            self.cached_download = None;
            self.provider_status.clear();
        }
        let page = self.page.max(1);
        let (tx, rx) = std::sync::mpsc::channel();
        self.status = "Searching all sound sources…".into();
        self.search = Some(rx);
        thread::spawn(move || {
            let result = fetch_search_all(&query, page);
            let _ = tx.send(result);
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn begin_download(&mut self, asset: &SoundAsset, original: bool) {
        if self.search.is_some() || self.download.is_some() {
            self.status = "Wait for the current sound operation to finish.".into();
            return;
        }
        let asset = asset.clone();
        let id = asset.id.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.cached_download = None;
        self.download = Some((id, rx));
        self.status = if original {
            format!(
                "Downloading original audio from {}…",
                provider_label(&asset)
            )
        } else {
            format!("Loading preview from {}…", provider_label(&asset))
        };
        thread::spawn(move || {
            let result = fetch_download(&asset, original);
            let _ = tx.send(result);
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn poll_workers(&mut self, audio: &mut AudioLink) {
        let search_result = self.search.as_ref().map(|search| search.try_recv());
        if let Some(result) = search_result {
            match result {
                Ok(Ok(search)) => {
                    self.search = None;
                    self.total = search.total;
                    self.has_more = search.has_more;
                    let mut seen = self.results.iter().map(|asset| asset.id.clone())
                        .collect::<std::collections::HashSet<_>>();
                    for asset in search.assets {
                        if seen.insert(asset.id.clone()) {
                            self.results.push(asset);
                        }
                    }
                    if self.selected.is_none() {
                        self.selected = (!self.results.is_empty()).then_some(0);
                    }
                    self.provider_status = search.reports.iter().map(|report| {
                        match &report.error {
                            Some(error) => format!("{}: unavailable ({})", report.provider.label(), compact_error(error)),
                            None => format!("{}: {} usable / {} checked", report.provider.label(), report.accepted, report.scanned),
                        }
                    }).collect::<Vec<_>>().join("  •  ");
                    let successful = search.reports.iter().filter(|r| r.error.is_none()).count();
                    let accepted = self.results.len();
                    self.status = if successful == 0 {
                        "All sound sources failed. Check the connection and try again.".into()
                    } else if accepted == 0 {
                        "Sources responded, but no results passed Honeydew's licence, audio-format and secure-URL checks.".into()
                    } else {
                        format!("Found {accepted} reusable sounds across {successful} available sources.")
                    };
                }
                Ok(Err(err)) => {
                    self.search = None;
                    self.status = format!("Sound search failed: {err}");
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.search = None;
                    self.status = "Sound search stopped unexpectedly.".into();
                }
            }
        }

        let ready = self
            .download
            .as_ref()
            .and_then(|(id, rx)| match rx.try_recv() {
                Ok(result) => Some((id.clone(), result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some((
                    id.clone(),
                    Err("Audio download worker stopped unexpectedly.".into()),
                )),
            });
        if let Some((id, result)) = ready {
            self.download = None;
            match result {
                Ok(ready) => {
                    if !ready.original {
                        audio.send(AudioCommand::Preview(Some((Arc::new(ready.sample), 0))));
                        self.playing = true;
                    }
                    self.cached_download = Some(CachedDownload {
                        id,
                        bytes: ready.bytes,
                        extension: ready.extension,
                        original: ready.original,
                        tempo_bpm: ready.tempo_bpm,
                        key: ready.key,
                    });
                    self.status = if ready.original {
                        "Original audio downloaded and analysed. Import it to My Samples when ready.".into()
                    } else {
                        "Preview playing and analysed. Import saves the preview with its source/licence note.".into()
                    };
                }
                Err(err) => {
                    self.cached_download = None;
                    self.status = err;
                }
            }
        }
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn download_catalogue_response(url: &str, kind: &str, limit: u64) -> Result<Vec<u8>, String> {
    use crate::update;
    let path = temporary_file(kind);
    let result = update::get_with_limit(url, &path, limit, &|_| ())
        .map_err(|err| err.to_string())
        .and_then(|_| {
            let size = std::fs::metadata(&path).map_err(|err| err.to_string())?.len();
            if size == 0 || size > limit {
                return Err("Source returned an empty or oversized catalogue response.".into());
            }
            std::fs::read(&path).map_err(|err| err.to_string())
        });
    let _ = std::fs::remove_file(&path);
    result
}

fn fetch_openverse(query: &str, page: u32) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::openverse::search_url(query, page, SEARCH_PAGE_SIZE),
        "openverse-search", 4 * 1024 * 1024
    )?;
    let response: crate::content::openverse::SearchResponse = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid Openverse response: {e}"))?;
    let scanned = response.results.len();
    let assets = response.results.into_iter().filter_map(|item| item.into_asset()).collect();
    Ok((response.result_count, scanned, assets))
}

fn fetch_wikimedia(query: &str, page: u32) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::wikimedia::search_url(query, page, SEARCH_PAGE_SIZE),
        "wikimedia-search", 6 * 1024 * 1024
    )?;
    crate::content::wikimedia::parse_search(&bytes)
}

fn fetch_internet_archive(query: &str, page: u32) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::internet_archive::search_url(query, page, SEARCH_PAGE_SIZE),
        "archive-search", 6 * 1024 * 1024
    )?;
    let (total, identifiers) = crate::content::internet_archive::parse_search(&bytes)?;
    let scanned = identifiers.len();
    let assets = thread::scope(|scope| {
        let workers = identifiers.into_iter().map(|identifier| {
            scope.spawn(move || {
                let url = crate::content::internet_archive::metadata_url(&identifier)
                    .ok_or_else(|| format!("Invalid Internet Archive identifier: {identifier}"))?;
                let bytes = download_catalogue_response(&url, "archive-item", 6 * 1024 * 1024)?;
                crate::content::internet_archive::parse_metadata(&bytes, &identifier)
            })
        }).collect::<Vec<_>>();
        workers.into_iter().filter_map(|worker| match worker.join() {
            Ok(Ok(Some(asset))) => Some(asset),
            _ => None,
        }).collect::<Vec<_>>()
    });
    Ok((total, scanned, assets))
}

fn fetch_ccmixter(query: &str, page: u32) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::ccmixter::search_url(query, page, SEARCH_PAGE_SIZE),
        "ccmixter-search", 6 * 1024 * 1024
    )?;
    let xml = std::str::from_utf8(&bytes)
        .map_err(|e| format!("ccMixter returned invalid UTF-8 XML: {e}"))?;
    crate::content::ccmixter::parse_feed(xml)
}

fn fetch_search_all(query: &str, page: u32) -> Result<AggregateSearch, String> {
    let outcomes = thread::scope(|scope| {
        let openverse = scope.spawn(|| fetch_openverse(query, page));
        let wikimedia = scope.spawn(|| fetch_wikimedia(query, page));
        let archive = scope.spawn(|| fetch_internet_archive(query, page));
        let ccmixter = scope.spawn(|| fetch_ccmixter(query, page));
        vec![
            (CatalogProvider::Openverse, openverse.join()),
            (CatalogProvider::WikimediaCommons, wikimedia.join()),
            (CatalogProvider::InternetArchive, archive.join()),
            (CatalogProvider::CcMixter, ccmixter.join()),
        ]
    });

    let mut reports = Vec::with_capacity(outcomes.len());
    let mut assets = Vec::new();
    let mut total = 0u64;
    let mut has_more = false;
    for (provider, outcome) in outcomes {
        let result = outcome.unwrap_or_else(|_| Err("provider worker panicked".into()));
        match result {
            Ok((count, scanned, found)) => {
                total = total.saturating_add(count);
                has_more |= count > u64::from(page) * u64::from(SEARCH_PAGE_SIZE);
                let accepted = found.len();
                assets.extend(found);
                reports.push(ProviderReport {
                    provider, total: count, scanned, accepted, error: None
                });
            }
            Err(error) => reports.push(ProviderReport {
                provider, total: 0, scanned: 0, accepted: 0, error: Some(error)
            }),
        }
    }
    let mut seen = std::collections::HashSet::new();
    assets.retain(|asset| seen.insert(asset.id.clone()));
    Ok(AggregateSearch { reports, assets, total, has_more })
}

fn compact_error(error: &str) -> String {
    let clean = error.lines().next().unwrap_or(error).trim();
    if clean.chars().count() > 72 {
        format!("{}…", clean.chars().take(71).collect::<String>())
    } else {
        clean.to_owned()
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_download(asset: &SoundAsset, original: bool, oauth_token: &str) -> DownloadResult {
    use crate::update;
    let path = temporary_file("audio");
    let freesound_id = asset.id.strip_prefix("freesound:");
    let limit = if original {
        MAX_ORIGINAL_BYTES
    } else {
        MAX_PREVIEW_BYTES
    };
    let downloaded = if original && let Some(id) = freesound_id {
        let url = format!("https://freesound.org/apiv2/sounds/{id}/download/");
        update::get_freesound_original(&url, &path, oauth_token, &|_| ())
            .map_err(|err| err.to_string())
    } else {
        update::get_with_limit(&asset.download_url, &path, limit, &|_| ())
            .map_err(|err| err.to_string())
    };
    let result = downloaded.and_then(|_| {
        let size = std::fs::metadata(&path)
            .map_err(|err| err.to_string())?
            .len();
        if size == 0 || size > limit {
            return Err(format!(
                "Audio file is empty or larger than {} MiB.",
                limit / (1024 * 1024)
            ));
        }
        let bytes = std::fs::read(&path).map_err(|err| err.to_string())?;
        let extension = audio_extension(&bytes, &asset.download_url).ok_or_else(|| {
            "The source audio format is not supported. Use WAV, AIFF, FLAC, OGG or MP3.".to_owned()
        })?;
        let sample = honeydew_audio::sample::decode(&bytes)
            .map_err(|err| format!("Honeydew could not decode this audio file: {err:?}"))?;
        let tempo_bpm = honeydew_audio::analysis::tempo::detect(&sample)
            .map(|estimate| estimate.bpm)
            .or(sample.meta.tempo);
        let key =
            honeydew_audio::analysis::key::detect(&sample, 0..sample.frames()).map(|estimate| {
                if estimate.sure {
                    estimate.key.name()
                } else {
                    format!("Possible {}", estimate.key.name())
                }
            });
        Ok(DownloadReady {
            sample,
            bytes,
            extension: extension.to_owned(),
            original,
            tempo_bpm,
            key,
        })
    });
    let _ = std::fs::remove_file(&path);
    result
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn audio_extension(bytes: &[u8], url: &str) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some("wav");
    }
    if bytes.starts_with(b"fLaC") {
        return Some("flac");
    }
    if bytes.starts_with(b"OggS") {
        return Some("ogg");
    }
    if bytes.len() >= 12
        && &bytes[..4] == b"FORM"
        && (&bytes[8..12] == b"AIFF" || &bytes[8..12] == b"AIFC")
    {
        return Some("aiff");
    }
    if bytes.starts_with(b"ID3") || bytes.first().is_some_and(|b| *b == 0xff) {
        return Some("mp3");
    }
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    if path.ends_with(".wav") {
        Some("wav")
    } else if path.ends_with(".flac") {
        Some("flac")
    } else if path.ends_with(".ogg") {
        Some("ogg")
    } else if path.ends_with(".mp3") {
        Some("mp3")
    } else if path.ends_with(".aif") || path.ends_with(".aiff") {
        Some("aiff")
    } else {
        None
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn temporary_file(kind: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    std::env::temp_dir().join(format!(
        "honeydew-sounds-{}-{}-{kind}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn provider_label(asset: &SoundAsset) -> String {
    if asset.id.starts_with("freesound:") {
        return "Freesound".into();
    }
    let source = asset
        .tags
        .iter()
        .find_map(|tag| tag.strip_prefix("source:"));
    let provider = asset
        .tags
        .iter()
        .find_map(|tag| tag.strip_prefix("provider:"));
    match (source, provider) {
        (Some(source), Some(provider)) if source != provider => {
            format!("Openverse · {source} · {provider}")
        }
        (Some(source), _) => format!("Openverse · {source}"),
        (None, Some(provider)) => format!("Openverse · {provider}"),
        (None, None) => "Openverse".into(),
    }
}

/// The song's tempo and key used to compare candidate sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProjectTarget {
    pub(crate) tempo_bpm: f64,
    pub(crate) key_root: i32,
    pub(crate) key_scale: i32,
}

/// Shows Honeydew Sounds over the editor. Search/download/decode work is asynchronous on native and Android builds.
pub(crate) fn show_in_panel(
    state: &mut State,
    ui: &mut egui::Ui,
    cx: &UiCtx<'_>,
    files: &mut ProjectFiles,
    audio: &mut AudioLink,
    project: ProjectTarget,
) {
    let ctx = ui.ctx().clone();

    if state.local_browser {
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.button("← Honeydew Sounds").clicked();
            ui.label("Your installed sounds · My Samples · My Recordings");
        });
        ui.separator();
        if back {
            state.close_local(files, audio);
        } else {
            let action = if let Some(picker) = &mut state.local_picker {
                let library = files.sample_library();
                picker.show(&ctx, cx, &*library)
            } else {
                state.local_picker = Some(sample_picker::picker(files));
                None
            };
            match action {
                Some(PickerAction::Pick(path)) => {
                    state.local_loading =
                        Some((path.clone(), sample_picker::decode_file(files, &path)));
                }
                Some(PickerAction::Import) => {
                    if let Some(user) = files.user_dir().map(Path::to_owned) {
                        files.import_audio(user.join(crate::project_files::SAMPLES_FOLDER));
                    }
                }
                Some(PickerAction::Close) => state.close_local(files, audio),
                _ => {}
            }
            state.poll_local(files, audio);
            #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
            state.poll_workers(audio);
            return;
        }
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        if !state.key_loaded {
            state.api_key = crate::settings::load_sounds_api_key().unwrap_or_default();
            state.key_loaded = true;
        }
        if !state.oauth_loaded {
            state.oauth_token = crate::settings::load_sounds_oauth_token().unwrap_or_default();
            state.oauth_loaded = true;
        }
        state.poll_workers(audio);
    }
    state.poll_local(files, audio);
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    if state.search.is_some() || state.download.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }

    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new("Find sounds. Preview them. Bring them into your project.")
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Browse installed sounds").clicked() {
                state.stop_sample(audio);
                state.local_picker = Some(sample_picker::picker(files));
                state.local_browser = true;
            }
        });
    });
    ui.separator();

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        ui.horizontal(|ui| {
            ui.label("Provider:");
            ui.add_enabled(false, egui::Button::new("Freesound · 18+"));
            if ui
                .selectable_label(state.provider == Provider::Openverse, "Openverse")
                .clicked()
                && state.search.is_none()
                && state.download.is_none()
            {
                state.provider = Provider::Openverse;
                state.results.clear();
                state.selected = None;
                state.page = 1;
                state.total = 0;
                state.cached_download = None;
            }
            ui.weak("Openverse search works without an account or API key.");
        });
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Freesound is disabled in this personal build: its Terms require registered users to be 18 or older.",
        );
        ui.hyperlink_to(
            "Read Freesound's terms ↗",
            "https://freesound.org/help/tos_web/",
        );

        ui.horizontal(|ui| {
            let mut query_edit = ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Search kicks, one-shots, piano, textures…"),
            );
            crate::android_text::edit(&mut query_edit, &mut state.query, 256);
            let searching = state.search.is_some();
            let downloading = state.download.is_some();
            let busy = searching || downloading;
            let needs_key =
                state.provider == Provider::Freesound && state.api_key.trim().is_empty();
            if ui
                .add_enabled(
                    !busy && !state.query.trim().is_empty() && !needs_key,
                    egui::Button::new(if searching {
                        "Searching…"
                    } else if downloading {
                        "Loading…"
                    } else {
                        "Search"
                    }),
                )
                .clicked()
            {
                state.page = 1;
                state.begin_search();
            }
        });
    }
    #[cfg(any(target_arch = "wasm32", target_os = "ios"))]
    {
        ui.label("Online catalogue search is not enabled in this build. Your installed and imported sounds remain available.");
    }

    // Keep provider errors and empty-result explanations visible on compact phone layouts.
    // Previously this status was placed after the entire result list and could be below the fold.
    if !state.status.trim().is_empty() {
        let status_lower = state.status.to_ascii_lowercase();
        let color = if status_lower.contains("failed")
            || status_lower.contains("stopped unexpectedly")
            || status_lower.contains("could not")
        {
            ui.visuals().error_fg_color
        } else if status_lower.contains("no sounds")
            || status_lower.contains("none passed")
            || status_lower.contains("no results")
        {
            ui.visuals().warn_fg_color
        } else {
            ui.visuals().text_color()
        };
        ui.colored_label(color, &state.status);
    }

    ui.horizontal_wrapped(|ui| {
        for (label, category) in [
            ("All", None),
            ("Drums", Some(Category::Drums)),
            ("Loops", Some(Category::Loops)),
            ("Vocals", Some(Category::Vocals)),
            ("Instruments", Some(Category::Instruments)),
            ("FX", Some(Category::Fx)),
            ("Textures", Some(Category::Textures)),
        ] {
            if ui
                .selectable_label(state.category == category, label)
                .clicked()
            {
                state.category = category;
            }
        }
    });
    ui.separator();

    let mut selected = None;
    egui::ScrollArea::vertical().max_height(ui.available_height().max(120.0)).show(ui, |ui| {
        let visible: Vec<(usize, SoundAsset)> = state.results.iter().cloned().enumerate()
            .filter(|(_, asset)| state.category.is_none_or(|category| asset.category == category))
            .collect();
        if visible.is_empty() {
            if state.results.is_empty() {
                ui.label("Search this provider to see reusable sounds. Results are licence-checked before display.");
            } else {
                ui.label("No results match this category. Choose All to see every returned sound.");
            }
        }
        for (index, asset) in visible {
            let is_selected = state.selected == Some(index);
            let response = ui.group(|ui| {
                ui.horizontal(|ui| {
                    if ui.selectable_label(is_selected, &asset.title).clicked() {
                        selected = Some(index);
                    }
                    ui.weak(provider_label(&asset));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{} · {}", asset.creator, category_name(asset.category)));
                    ui.weak(asset.accepted_license().map_or("Licence unavailable", |l| l.label()));
                    if let Some(seconds) = asset.duration_seconds {
                        ui.weak(format!("{seconds:.1}s"));
                    }
                });
            });
            response.response.on_hover_text(asset.tags.join(", "));
        }
    });
    if let Some(index) = selected {
        state.selected = Some(index);
    }

    if let Some(asset) = state
        .selected
        .and_then(|index| state.results.get(index))
        .cloned()
    {
        ui.separator();
        ui.label(egui::RichText::new(&asset.title).heading());
        ui.label(format!(
            "{} · {} · {}",
            provider_label(&asset),
            asset.creator,
            asset
                .accepted_license()
                .map_or("Licence unavailable", |l| l.label())
        ));
        if asset
            .accepted_license()
            .is_some_and(|license| license.is_non_commercial())
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Non-commercial licence: use this sound only in non-commercial projects.",
            );
        }
        if asset
            .accepted_license()
            .is_some_and(|license| license.is_share_alike())
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "ShareAlike licence: adaptations must be shared under the same or a compatible licence.",
            );
        }
        if let Some(license_url) = asset.license_url.as_deref() {
            ui.hyperlink_to("View licence terms ↗", license_url);
        }
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        {
            let has_oauth = !state.oauth_token.trim().is_empty();
            let is_freesound = asset.id.starts_with("freesound:");
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        state.search.is_none() && state.download.is_none(),
                        egui::Button::new("Preview"),
                    )
                    .clicked()
                {
                    state.stop_sample(audio);
                    state.begin_download(&asset, false);
                }
                let original_ready = state.cached_download.as_ref().is_some_and(|item| item.id == asset.id);
                let original_label = if is_freesound { "Download original" } else { "Download source audio" };
                if ui.add_enabled(
                    state.search.is_none()
                        && state.download.is_none()
                        && (!is_freesound || has_oauth),
                    egui::Button::new(original_label),
                ).clicked() {
                    state.stop_sample(audio);
                    state.begin_download(&asset, true);
                }
                if is_freesound && !has_oauth {
                    ui.weak("OAuth token required for original");
                }
                if ui.add_enabled(
                    original_ready,
                    egui::Button::new(if state.cached_download.as_ref().is_some_and(|item| item.original) {
                        "Import original to My Samples"
                    } else {
                        "Import audio to My Samples"
                    }),
                ).clicked()
                    && let Some(cached) = state.cached_download.take()
                    && cached.id == asset.id
                {
                    let license = asset.accepted_license().map_or("Unknown", |l| l.label());
                    let analysis = format!(
                        "Detected tempo: {}\nDetected key: {}\n",
                        cached.tempo_bpm.map_or_else(|| "Not detected".into(), |bpm| format!("{bpm:.1} BPM")),
                        cached.key.as_deref().unwrap_or("Not detected"),
                    );
                    let attribution = format!(
                        "Title: {}\nCreator: {}\nProvider: {}\nSource: {}\nAttribution: {}\nLicence: {}\nLicence URL: {}\nDownload: {}\n{}Honeydew Sounds.\n",
                        asset.title,
                        asset.creator,
                        provider_label(&asset),
                        asset.page_url,
                        asset
                            .attribution_text()
                            .as_deref()
                            .unwrap_or("Not required for this licence"),
                        license,
                        asset.license_url.as_deref().unwrap_or("Not supplied"),
                        if cached.original { "Original source audio" } else { "Preview copy" },
                        analysis,
                    );
                    match files.keep_downloaded_sound(&asset.title, &cached.extension, cached.bytes, &attribution) {
                        Ok(path) => state.status = format!("Imported to My Samples: {}", path.file_name().unwrap_or_default().to_string_lossy()),
                        Err(err) => state.status = format!("Import failed: {err}"),
                    }
                }
                if state.playing && ui.button("Stop preview").clicked() {
                    state.stop_sample(audio);
                }
            });
            if let Some(cached) = state
                .cached_download
                .as_ref()
                .filter(|cached| cached.id == asset.id)
            {
                ui.label(format!(
                    "Analysis · {} · {}",
                    cached.tempo_bpm.map_or_else(
                        || "Tempo not detected".into(),
                        |bpm| format!("{bpm:.1} BPM")
                    ),
                    cached.key.as_deref().unwrap_or("Key not detected"),
                ));
                let project_scale = crate::song::scales::SCALES
                    .get(crate::song::scales::scale_from_stored(project.key_scale))
                    .copied()
                    .unwrap_or("Chromatic");
                ui.weak(format!(
                    "Project target · {:.1} BPM · {} {}",
                    project.tempo_bpm,
                    note_name(project.key_root),
                    project_scale,
                ));
                if let Some(bpm) = cached.tempo_bpm {
                    ui.label(if tempo_matches_project(bpm, project.tempo_bpm as f32) {
                        egui::RichText::new("✓ Tempo match (including half/double-time)").strong()
                    } else {
                        egui::RichText::new(format!(
                            "Tempo differs from project by {:.1}%",
                            tempo_difference_percent(bpm, project.tempo_bpm as f32)
                        ))
                        .color(ui.visuals().warn_fg_color)
                    });
                }
                if let Some(key) = cached.key.as_deref() {
                    let root_matches = key_root_matches_project(key, project.key_root);
                    let mode_matches = match project_scale {
                        "Major" => key.ends_with("major"),
                        "Minor Natural" => key.ends_with("minor"),
                        _ => true,
                    };
                    ui.label(if root_matches && mode_matches {
                        egui::RichText::new("✓ Key root and mode match").strong()
                    } else if root_matches {
                        egui::RichText::new(
                            "Key root matches; scale mode differs or is not directly comparable",
                        )
                        .color(ui.visuals().warn_fg_color)
                    } else {
                        egui::RichText::new("Key differs from project")
                            .color(ui.visuals().warn_fg_color)
                    });
                }
            }
        }
        let _ = ui.hyperlink_to("Open source page ↗", &asset.page_url);
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(format!(
            "Page {} · {} provider results",
            state.page, state.total
        ));
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        {
            let searching = state.search.is_some();
            if ui
                .add_enabled(
                    !searching
                        && state.download.is_none()
                        && (state.page as u64) * u64::from(SEARCH_PAGE_SIZE) < state.total,
                    egui::Button::new("Load more"),
                )
                .clicked()
            {
                state.page += 1;
                state.begin_search();
            }
        }
    });
}

fn note_name(root: i32) -> &'static str {
    const NOTES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    NOTES[root.rem_euclid(12) as usize]
}

fn key_root_matches_project(detected_key: &str, project_root: i32) -> bool {
    let mut words = detected_key.split_whitespace();
    let first = words.next().unwrap_or_default();
    let detected_root = if first == "Possible" {
        words.next().unwrap_or_default()
    } else {
        first
    };
    (0..12).any(|note| note_name(note) == detected_root && note == project_root.rem_euclid(12))
}

fn tempo_matches_project(detected_bpm: f32, project_bpm: f32) -> bool {
    if !detected_bpm.is_finite()
        || !project_bpm.is_finite()
        || detected_bpm <= 0.0
        || project_bpm <= 0.0
    {
        return false;
    }
    [detected_bpm, detected_bpm * 2.0, detected_bpm * 0.5]
        .iter()
        .any(|candidate| tempo_difference_percent(*candidate, project_bpm) <= 3.0)
}

fn tempo_difference_percent(a: f32, b: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() || b <= 0.0 {
        f32::INFINITY
    } else {
        ((a - b).abs() / b) * 100.0
    }
}

fn category_name(category: Category) -> &'static str {
    match category {
        Category::Drums => "Drums",
        Category::Loops => "Loops",
        Category::Vocals => "Vocals",
        Category::Instruments => "Instruments",
        Category::Fx => "FX",
        Category::Textures => "Textures",
    }
}

#[cfg(test)]
mod matching_tests {
    use super::*;

    #[test]
    fn tempo_match_accepts_small_differences_and_half_or_double_time() {
        assert!(tempo_matches_project(121.0, 120.0));
        assert!(tempo_matches_project(60.0, 120.0));
        assert!(tempo_matches_project(240.0, 120.0));
        assert!(!tempo_matches_project(128.0, 120.0));
    }

    #[test]
    fn key_root_match_uses_pitch_class_and_handles_negative_stored_roots() {
        assert!(key_root_matches_project("C# minor", 1));
        assert!(key_root_matches_project("B major", -1));
        assert!(key_root_matches_project("Possible C# minor", 1));
        assert!(!key_root_matches_project("D major", 1));
    }
}

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "ios"))))]
mod live_openverse_tests {
    use super::*;

    fn assert_live_search_and_preview_decodes(query: &str) {
        let (total, scanned, assets) = fetch_search(Provider::Openverse, query, "", 1)
            .unwrap_or_else(|error| {
                panic!("Openverse live search for {query:?} failed: {error}");
            });

        eprintln!(
            "Openverse smoke query={query:?}: provider_total={total}, scanned={scanned}, reusable={}",
            assets.len()
        );

        assert!(
            scanned > 0,
            "Openverse returned no raw audio results for {query:?}; provider_total={total}"
        );
        assert!(
            !assets.is_empty(),
            "Openverse returned {scanned} raw results for {query:?}, but none passed Honeydew's licence/URL checks"
        );

        let mut usable_preview = None;
        let mut preview_errors = Vec::new();
        for asset in assets.iter().take(5) {
            match fetch_download(asset, false, "") {
                Ok(preview) if !preview.bytes.is_empty() && preview.sample.frames() > 0 => {
                    usable_preview = Some((asset, preview));
                    break;
                }
                Ok(_) => preview_errors.push(format!(
                    "{:?}: downloaded but decoded to no audio frames",
                    asset.title
                )),
                Err(error) => preview_errors.push(format!("{:?}: {error}", asset.title)),
            }
        }
        let Some((asset, preview)) = usable_preview else {
            panic!(
                "Openverse returned results for {query:?}, but none of the first five previews downloaded and decoded: {preview_errors:?}"
            );
        };
        eprintln!(
            "Openverse smoke preview decoded: title={:?}, bytes={}, frames={}, format={}",
            asset.title,
            preview.bytes.len(),
            preview.sample.frames(),
            preview.extension
        );
    }

    // These live tests are run explicitly by CI's live-smoke job, not by offline developer test runs.
    #[test]
    #[ignore = "requires the live Openverse audio API"]
    fn live_openverse_kick_search_returns_decodable_audio() {
        assert_live_search_and_preview_decodes("kick drum");
    }

    #[test]
    #[ignore = "requires the live Openverse audio API"]
    fn live_openverse_snare_search_returns_decodable_audio() {
        assert_live_search_and_preview_decodes("snare drum");
    }
}
