//! Honeydew Sounds: in-panel sound discovery, preview, source download and local sample browsing.

use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::mpsc::Receiver;

use eframe::egui;

use super::sample_picker;
use crate::audio_link::AudioLink;
use crate::content::sounds::{Category, SoundAsset};
use crate::project_files::ProjectFiles;
use crate::song::Song;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use crate::song::{ChannelKind, SamplerSlot};
use crate::ui::UiCtx;
use crate::ui::preset_picker::{PickerAction, PresetPicker};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use honeydew_audio::device::AudioCommand;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
const SEARCH_PAGE_SIZE: u8 = 20;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
const MAX_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
const MAX_ORIGINAL_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
const DEFAULT_FEED_PAGE_SIZE: u8 = 2;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
const MAX_ANALYSIS_BYTES: u64 = 4 * 1024 * 1024;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
const DEFAULT_SOUNDS_PER_CATEGORY: usize = 2;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::Arc;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::thread;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogProvider {
    Openverse,
    WikimediaCommons,
    InternetArchive,
    CcMixter,
}
#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "ios"))))]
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
    sample: Option<honeydew_audio::sample::SampleData>,
    bytes: Vec<u8>,
    extension: String,
    original: bool,
    tempo_bpm: Option<f32>,
    key: Option<String>,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
type PreviewResult = Result<Arc<honeydew_audio::sample::SampleData>, String>;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
type PreviewWorker = (SoundAsset, Receiver<PreviewResult>);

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
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DownloadAction {
    Preview,
    CacheOriginal,
    ImportToProject { tick: u32 },
    ImportToMySounds,
}
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
struct PendingProjectImport {
    path: PathBuf,
    tick: u32,
    receiver: Receiver<Result<sample_picker::Decoded, String>>,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
#[derive(Clone, Debug, Default)]
struct AssetAnalysis {
    tempo_bpm: Option<f32>,
    key: Option<String>,
    error: Option<String>,
}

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
    status: String,
    local_browser: bool,
    local_picker: Option<PresetPicker>,
    local_loading: Option<(PathBuf, sample_picker::Decoding)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    search: Option<Receiver<SearchResult>>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    download: Option<(SoundAsset, DownloadAction, Receiver<DownloadResult>)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    project_import: Option<PendingProjectImport>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    cached_download: Option<CachedDownload>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    playing: bool,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    playing_asset_id: Option<String>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_cache: Option<(String, Arc<honeydew_audio::sample::SampleData>)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_worker: Option<PreviewWorker>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_analysis_queue: VecDeque<(SoundAsset, Arc<honeydew_audio::sample::SampleData>)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_analysis_worker: Option<(String, Receiver<Result<AssetAnalysis, String>>)>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_next: Option<SoundAsset>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_requested_id: Option<String>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    preview_failed_id: Option<String>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    background_feed: bool,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    analysis_results: HashMap<String, AssetAnalysis>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    analysis_queue: VecDeque<SoundAsset>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    analysis_queued: HashSet<String>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    analysis_worker: Option<(String, Receiver<Result<AssetAnalysis, String>>)>,
}

impl State {
    /// Starts a fresh set of category-specific catalogue searches once for each app launch.
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    pub(crate) fn begin_default_feed(&mut self) {
        if self.search.is_some() || !self.results.is_empty() {
            return;
        }
        self.query.clear();
        self.category = None;
        self.page = 1;
        self.total = 0;
        self.has_more = false;
        self.selected = None;
        self.background_feed = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.search = Some(rx);
        self.status = "Loading a fresh selection for every sound category…".into();
        thread::spawn(move || {
            let _ = tx.send(fetch_default_feed());
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn queue_analysis(&mut self, asset: &SoundAsset) {
        let preview_is_loading = self
            .preview_worker
            .as_ref()
            .is_some_and(|(active, _)| active.id == asset.id)
            || self
                .preview_next
                .as_ref()
                .is_some_and(|next| next.id == asset.id)
            || self
                .preview_analysis_worker
                .as_ref()
                .is_some_and(|(id, _)| id == &asset.id)
            || self
                .preview_analysis_queue
                .iter()
                .any(|(queued, _)| queued.id == asset.id);
        if preview_is_loading
            || !should_analyse_asset(asset)
            || self.analysis_results.contains_key(&asset.id)
            || !self.analysis_queued.insert(asset.id.clone())
        {
            return;
        }
        self.analysis_queue.push_back(asset.clone());
        self.start_next_analysis();
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn start_next_preview(&mut self) {
        if self.preview_worker.is_some() {
            return;
        }
        let Some(asset) = self.preview_next.take() else {
            return;
        };
        if self
            .preview_cache
            .as_ref()
            .is_some_and(|(id, _)| id == &asset.id)
        {
            return;
        }

        let worker_asset = asset.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.preview_worker = Some((asset, rx));
        thread::spawn(move || {
            let result = load_preview_asset(&worker_asset);
            let _ = tx.send(result);
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn queue_preview_analysis(
        &mut self,
        asset: &SoundAsset,
        sample: Arc<honeydew_audio::sample::SampleData>,
    ) {
        if !should_analyse_asset(asset)
            || self.analysis_results.contains_key(&asset.id)
            || self
                .preview_analysis_worker
                .as_ref()
                .is_some_and(|(id, _)| id == &asset.id)
            || self
                .preview_analysis_queue
                .iter()
                .any(|(queued, _)| queued.id == asset.id)
        {
            return;
        }
        self.preview_analysis_queue
            .push_back((asset.clone(), sample));
        self.start_next_preview_analysis();
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn start_next_preview_analysis(&mut self) {
        if self.preview_analysis_worker.is_some() {
            return;
        }
        let Some((asset, sample)) = self.preview_analysis_queue.pop_front() else {
            return;
        };
        let id = asset.id.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.preview_analysis_worker = Some((id, rx));
        thread::spawn(move || {
            let _ = tx.send(Ok(analyse_sample_data(&asset, &sample)));
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn poll_preview_analysis(&mut self) {
        let completed = self
            .preview_analysis_worker
            .as_ref()
            .and_then(|(id, receiver)| match receiver.try_recv() {
                Ok(result) => Some((id.clone(), result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some((
                    id.clone(),
                    Err("Preview analysis worker stopped unexpectedly.".into()),
                )),
            });
        if let Some((id, result)) = completed {
            self.preview_analysis_worker = None;
            let analysis = match result {
                Ok(analysis) => analysis,
                Err(error) => AssetAnalysis {
                    error: Some(compact_error(&error)),
                    ..AssetAnalysis::default()
                },
            };
            self.analysis_results.insert(id, analysis);
        }
        self.start_next_preview_analysis();
    }

    /// Prepares the selected item before the user presses Play.
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn queue_preview(&mut self, asset: &SoundAsset) {
        if self
            .preview_cache
            .as_ref()
            .is_some_and(|(id, _)| id == &asset.id)
            || self
                .preview_worker
                .as_ref()
                .is_some_and(|(active, _)| active.id == asset.id)
            || self
                .preview_next
                .as_ref()
                .is_some_and(|next| next.id == asset.id)
            || self.preview_failed_id.as_deref() == Some(asset.id.as_str())
        {
            return;
        }
        self.preview_next = Some(asset.clone());
        self.start_next_preview();
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn request_preview(&mut self, asset: &SoundAsset, audio: &mut AudioLink) {
        self.stop_sample(audio);
        self.preview_failed_id = None;
        if let Some((id, sample)) = self.preview_cache.as_ref()
            && id == &asset.id
        {
            audio.send(AudioCommand::Preview(Some((sample.clone(), 0))));
            self.playing = true;
            self.playing_asset_id = Some(asset.id.clone());
            self.status = "Preview playing.".into();
            return;
        }

        self.preview_requested_id = Some(asset.id.clone());
        if self
            .preview_worker
            .as_ref()
            .is_some_and(|(active, _)| active.id == asset.id)
        {
            self.preview_next = None;
        } else {
            self.preview_next = Some(asset.clone());
            self.start_next_preview();
        }
        self.status = "Preparing preview…".into();
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn poll_preview(&mut self, audio: &mut AudioLink) {
        let completed =
            self.preview_worker
                .as_ref()
                .and_then(|(asset, receiver)| match receiver.try_recv() {
                    Ok(result) => Some((asset.clone(), result)),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some((
                        asset.clone(),
                        Err("Preview worker stopped unexpectedly.".into()),
                    )),
                });

        if let Some((asset, result)) = completed {
            self.preview_worker = None;
            let id = asset.id.clone();
            match result {
                Ok(sample) => {
                    self.preview_cache = Some((id.clone(), sample.clone()));
                    if self.preview_failed_id.as_deref() == Some(id.as_str()) {
                        self.preview_failed_id = None;
                    }
                    // Start playback as soon as decoding finishes. Tempo/key detection runs
                    // separately so analysis can never delay the first audible frame.
                    self.queue_preview_analysis(&asset, sample.clone());
                    if self.preview_requested_id.as_deref() == Some(id.as_str()) {
                        self.preview_requested_id = None;
                        audio.send(AudioCommand::Preview(Some((sample, 0))));
                        self.playing = true;
                        self.playing_asset_id = Some(id);
                        self.status = "Preview playing.".into();
                    }
                }
                Err(error) => {
                    self.preview_failed_id = Some(id.clone());
                    if self.preview_requested_id.as_deref() == Some(id.as_str()) {
                        self.preview_requested_id = None;
                        self.status = format!("Preview failed: {}", compact_error(&error));
                    }
                }
            }
            self.start_next_preview();
        }
        self.poll_preview_analysis();
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn analysis_is_pending(&self, id: &str) -> bool {
        self.analysis_queued.contains(id)
            || self
                .analysis_worker
                .as_ref()
                .is_some_and(|(active, _)| active == id)
            || self
                .preview_analysis_worker
                .as_ref()
                .is_some_and(|(active, _)| active == id)
            || self
                .preview_analysis_queue
                .iter()
                .any(|(asset, _)| asset.id == id)
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn start_next_analysis(&mut self) {
        if self.analysis_worker.is_some() {
            return;
        }
        let Some(asset) = self.analysis_queue.pop_front() else {
            return;
        };
        let id = asset.id.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.analysis_worker = Some((id, rx));
        thread::spawn(move || {
            let _ = tx.send(analyse_sound(&asset));
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn poll_analysis(&mut self) {
        let completed =
            self.analysis_worker
                .as_ref()
                .and_then(|(id, receiver)| match receiver.try_recv() {
                    Ok(result) => Some((id.clone(), result)),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some((
                        id.clone(),
                        Err("Analysis worker stopped unexpectedly.".into()),
                    )),
                });
        if let Some((id, result)) = completed {
            self.analysis_worker = None;
            self.analysis_queued.remove(&id);
            let analysis = match result {
                Ok(analysis) => analysis,
                Err(error) => AssetAnalysis {
                    error: Some(compact_error(&error)),
                    ..AssetAnalysis::default()
                },
            };
            self.analysis_results.insert(id, analysis);
        }
        self.start_next_analysis();
    }

    pub(super) fn stop_sample(&mut self, audio: &mut AudioLink) {
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        if self.playing {
            audio.send(AudioCommand::Preview(None));
            self.playing = false;
            self.playing_asset_id = None;
        }
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        {
            self.preview_requested_id = None;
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
            if !self.background_feed {
                self.search = None;
            }
            self.download = None;
            self.project_import = None;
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
        if self.search.is_some() || self.download.is_some() || self.project_import.is_some() {
            self.status = "Wait for the current sound operation to finish.".into();
            return;
        }
        self.background_feed = false;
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
    fn begin_download(&mut self, asset: &SoundAsset, action: DownloadAction) {
        if self.search.is_some() || self.download.is_some() || self.project_import.is_some() {
            self.status = "Wait for the current sound operation to finish.".into();
            return;
        }
        let asset = asset.clone();
        let original = !matches!(action, DownloadAction::Preview);
        let decode = matches!(
            action,
            DownloadAction::Preview | DownloadAction::CacheOriginal
        );
        let analyse =
            matches!(action, DownloadAction::CacheOriginal) && should_analyse_asset(&asset);
        let (tx, rx) = std::sync::mpsc::channel();
        self.cached_download = None;
        self.download = Some((asset.clone(), action, rx));
        self.status = match action {
            DownloadAction::Preview => format!("Loading preview from {}…", provider_label(&asset)),
            DownloadAction::CacheOriginal => format!(
                "Downloading original audio from {}…",
                provider_label(&asset)
            ),
            DownloadAction::ImportToProject { .. } => format!(
                "Downloading original for a new audio track from {}…",
                provider_label(&asset)
            ),
            DownloadAction::ImportToMySounds => format!(
                "Importing original audio from {} to My Sounds…",
                provider_label(&asset)
            ),
        };
        thread::spawn(move || {
            let result = fetch_download_with_options(&asset, original, decode, analyse);
            let _ = tx.send(result);
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn poll_workers(
        &mut self,
        audio: &mut AudioLink,
        files: &mut ProjectFiles,
        song: &mut Song,
    ) -> bool {
        self.poll_preview(audio);
        let mut song_edited = false;
        let search_result = self.search.as_ref().map(|search| search.try_recv());
        if let Some(result) = search_result {
            match result {
                Ok(Ok(search)) => {
                    self.search = None;
                    self.background_feed = false;
                    self.total = search.total;
                    self.has_more = search.has_more;
                    let mut seen = self
                        .results
                        .iter()
                        .map(|asset| asset.id.clone())
                        .collect::<std::collections::HashSet<_>>();
                    for asset in search.assets {
                        if seen.insert(asset.id.clone()) {
                            self.results.push(asset);
                        }
                    }
                    if self.selected.is_none() {
                        self.selected = (!self.results.is_empty()).then_some(0);
                    }
                    let successful = search.reports.iter().filter(|r| r.error.is_none()).count();
                    let accepted = self.results.len();
                    self.status = if successful == 0 {
                        "All sound sources failed. Check the connection and try again.".into()
                    } else if accepted == 0 {
                        "Sources responded, but no results passed Honeydew's licence, audio-format and secure-URL checks.".into()
                    } else {
                        format!(
                            "Found {accepted} reusable sounds across {successful} available sources."
                        )
                    };
                }
                Ok(Err(err)) => {
                    self.search = None;
                    self.background_feed = false;
                    self.status = format!("Sound search failed: {err}");
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.search = None;
                    self.background_feed = false;
                    self.status = "Sound search stopped unexpectedly.".into();
                }
            }
        }

        let ready = self
            .download
            .as_ref()
            .and_then(|(asset, action, rx)| match rx.try_recv() {
                Ok(result) => Some((asset.clone(), *action, result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some((
                    asset.clone(),
                    *action,
                    Err("Audio download worker stopped unexpectedly.".into()),
                )),
            });
        if let Some((asset, action, result)) = ready {
            self.download = None;
            match result {
                Ok(ready) => {
                    let DownloadReady {
                        sample,
                        bytes,
                        extension,
                        original,
                        tempo_bpm,
                        key,
                    } = ready;
                    match action {
                        DownloadAction::Preview => {
                            if let Some(sample) = sample {
                                audio.send(AudioCommand::Preview(Some((Arc::new(sample), 0))));
                                self.playing = true;
                                self.status = "Preview playing.".into();
                            } else {
                                self.status =
                                    "The source did not provide decodable preview audio.".into();
                            }
                        }
                        DownloadAction::CacheOriginal => {
                            self.cached_download = Some(CachedDownload {
                                id: asset.id.clone(),
                                bytes,
                                extension,
                                original,
                                tempo_bpm,
                                key,
                            });
                            self.status = "Original audio downloaded. Import it when ready.".into();
                        }
                        DownloadAction::ImportToMySounds
                        | DownloadAction::ImportToProject { .. } => {
                            let attribution = sound_attribution(&asset, "Original source audio");
                            match files.keep_downloaded_sound_in_folder(
                                crate::project_files::MY_SOUNDS_FOLDER,
                                &asset.title,
                                &extension,
                                bytes,
                                &attribution,
                            ) {
                                Err(error) => self.status = format!("Import failed: {error}"),
                                Ok(path) => match action {
                                    DownloadAction::ImportToMySounds => {
                                        self.status = format!(
                                            "Imported original audio to My Sounds: {}",
                                            path.file_name().unwrap_or_default().to_string_lossy()
                                        );
                                    }
                                    DownloadAction::ImportToProject { tick } => {
                                        let bpm = song.tempo_bpm;
                                        let mut slot = SamplerSlot::default();
                                        if !sample_picker::load_clip_sample(
                                            &mut slot, &path, files, None, bpm,
                                        ) {
                                            self.status = "Saved to My Sounds, but Honeydew could not link the audio to a project track.".into();
                                        } else {
                                            let key = sample_picker::sample_key(files, &path);
                                            let worker_path = path.clone();
                                            let (tx, rx) = std::sync::mpsc::channel();
                                            thread::spawn(move || {
                                                let decoded = std::fs::read(&worker_path)
                                                    .map_err(|error| error.to_string())
                                                    .map(|audio_bytes| {
                                                        sample_picker::decode_pick(
                                                            key,
                                                            Ok(audio_bytes),
                                                            false,
                                                            Some(sample_picker::PickFor::Clip(
                                                                slot, bpm,
                                                            )),
                                                            None,
                                                        )
                                                    });
                                                let _ = tx.send(decoded);
                                            });
                                            self.project_import = Some(PendingProjectImport {
                                                path: path.clone(),
                                                tick,
                                                receiver: rx,
                                            });
                                            self.status =
                                                "Original saved. Preparing the new audio track…"
                                                    .into();
                                        }
                                    }
                                    _ => unreachable!(),
                                },
                            }
                        }
                    }
                }
                Err(error) => {
                    self.cached_download = None;
                    self.status = error;
                }
            }
        }

        let project_ready =
            self.project_import
                .as_ref()
                .and_then(|pending| match pending.receiver.try_recv() {
                    Ok(result) => Some((pending.path.clone(), pending.tick, result)),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some((
                        pending.path.clone(),
                        pending.tick,
                        Err("Audio decode worker stopped unexpectedly.".into()),
                    )),
                });
        if let Some((path, tick, result)) = project_ready {
            self.project_import = None;
            match result {
                Ok(decoded) if decoded.error.is_none() => {
                    let at = song.channels.len();
                    if let Some(channel) = song.insert_channel(at, ChannelKind::AudioClip) {
                        let bpm = song.tempo_bpm;
                        let bar = song.time_sig.bar_beats();
                        if sample_picker::drop_clip(
                            &mut song.channels[channel].lanes[0],
                            tick,
                            &path,
                            decoded,
                            files,
                            &mut audio.samples,
                            (bpm, bar),
                        )
                        .is_some()
                        {
                            song_edited = true;
                            self.status = format!(
                                "Imported to project at the playhead and saved the original in My Sounds: {}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            );
                        } else {
                            song.channels.remove(channel);
                            self.status =
                                "Saved to My Sounds, but the audio could not be placed on a track."
                                    .into();
                        }
                    } else {
                        self.status =
                            "Saved to My Sounds, but no more audio tracks can be created.".into();
                    }
                }
                Ok(decoded) => {
                    self.status = format!(
                        "Saved to My Sounds, but the audio could not be decoded: {}",
                        decoded
                            .error
                            .unwrap_or_else(|| "unknown decode error".into())
                    );
                }
                Err(error) => {
                    self.status =
                        format!("Saved to My Sounds, but track preparation failed: {error}");
                }
            }
        }
        song_edited
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn download_catalogue_response(url: &str, kind: &str, limit: u64) -> Result<Vec<u8>, String> {
    use crate::update;
    let path = temporary_file(kind);
    let result = update::get_with_limit(url, &path, limit, &|_| ())
        .map_err(|err| err.to_string())
        .and_then(|_| {
            let size = std::fs::metadata(&path)
                .map_err(|err| err.to_string())?
                .len();
            if size == 0 || size > limit {
                return Err("Source returned an empty or oversized catalogue response.".into());
            }
            std::fs::read(&path).map_err(|err| err.to_string())
        });
    let _ = std::fs::remove_file(&path);
    result
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_openverse(
    query: &str,
    page: u32,
    page_size: u8,
) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::openverse::search_url(query, page, page_size),
        "openverse-search",
        4 * 1024 * 1024,
    )?;
    let response: crate::content::openverse::SearchResponse =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid Openverse response: {e}"))?;
    let scanned = response.results.len();
    let assets = response
        .results
        .into_iter()
        .filter_map(|item| item.into_asset())
        .collect();
    Ok((response.result_count, scanned, assets))
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_wikimedia(
    query: &str,
    page: u32,
    page_size: u8,
) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::wikimedia::search_url(query, page, page_size),
        "wikimedia-search",
        6 * 1024 * 1024,
    )?;
    crate::content::wikimedia::parse_search(&bytes)
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_internet_archive(
    query: &str,
    page: u32,
    page_size: u8,
) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::internet_archive::search_url(query, page, page_size),
        "archive-search",
        6 * 1024 * 1024,
    )?;
    let (total, identifiers) = crate::content::internet_archive::parse_search(&bytes)?;
    let scanned = identifiers.len();
    let mut assets = Vec::new();
    // Bound item-metadata concurrency so a 20-result page stays lightweight on mobile networks/devices.
    for batch in identifiers.chunks(4) {
        let batch_results = thread::scope(|scope| {
            let workers = batch
                .iter()
                .cloned()
                .map(|identifier| {
                    scope.spawn(move || {
                        let url = crate::content::internet_archive::metadata_url(&identifier)
                            .ok_or_else(|| {
                                format!("Invalid Internet Archive identifier: {identifier}")
                            })?;
                        let bytes =
                            download_catalogue_response(&url, "archive-item", 6 * 1024 * 1024)?;
                        crate::content::internet_archive::parse_metadata(&bytes, &identifier)
                    })
                })
                .collect::<Vec<_>>();
            workers
                .into_iter()
                .map(|worker| worker.join())
                .collect::<Vec<_>>()
        });
        for result in batch_results {
            if let Ok(Ok(Some(asset))) = result {
                assets.push(asset);
            }
        }
    }
    Ok((total, scanned, assets))
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_ccmixter(
    query: &str,
    page: u32,
    page_size: u8,
) -> Result<(u64, usize, Vec<SoundAsset>), String> {
    let bytes = download_catalogue_response(
        &crate::content::ccmixter::search_url(query, page, page_size),
        "ccmixter-search",
        6 * 1024 * 1024,
    )?;
    let xml = std::str::from_utf8(&bytes)
        .map_err(|e| format!("ccMixter returned invalid UTF-8 XML: {e}"))?;
    let (reported_total, scanned, assets) = crate::content::ccmixter::parse_feed(xml)?;
    // The Sample Pool RSS/Atom feed often omits a global count. Treat a full page as
    // evidence that another page may exist, while a short page ends pagination.
    let offset = u64::from(page.saturating_sub(1)) * u64::from(page_size);
    let inferred_total = if scanned >= usize::from(page_size) {
        offset + u64::from(SEARCH_PAGE_SIZE) + 1
    } else {
        offset + scanned as u64
    };
    Ok((reported_total.max(inferred_total), scanned, assets))
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_search_all(query: &str, page: u32) -> Result<AggregateSearch, String> {
    fetch_search_all_with_page_size(query, page, SEARCH_PAGE_SIZE)
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_search_all_with_page_size(
    query: &str,
    page: u32,
    page_size: u8,
) -> Result<AggregateSearch, String> {
    let outcomes = thread::scope(|scope| {
        let openverse = scope.spawn(|| fetch_openverse(query, page, page_size));
        let wikimedia = scope.spawn(|| fetch_wikimedia(query, page, page_size));
        let archive = scope.spawn(|| fetch_internet_archive(query, page, page_size));
        let ccmixter = scope.spawn(|| fetch_ccmixter(query, page, page_size));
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
                has_more |= count > u64::from(page) * u64::from(page_size);
                let accepted = found.len();
                assets.extend(found);
                reports.push(ProviderReport {
                    provider,
                    total: count,
                    scanned,
                    accepted,
                    error: None,
                });
            }
            Err(error) => reports.push(ProviderReport {
                provider,
                total: 0,
                scanned: 0,
                accepted: 0,
                error: Some(error),
            }),
        }
    }
    let mut seen = std::collections::HashSet::new();
    assets.retain(|asset| seen.insert(asset.id.clone()));
    Ok(AggregateSearch {
        reports,
        assets,
        total,
        has_more,
    })
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_default_feed() -> Result<AggregateSearch, String> {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let plans = [
        (
            Category::Drums,
            [
                "drum one shot",
                "kick snare percussion",
                "percussion hit sample",
            ],
        ),
        (
            Category::Loops,
            ["drum loop", "hip hop loop", "music loop sample"],
        ),
        (
            Category::Vocals,
            ["vocal sample", "spoken voice sample", "sung vocal phrase"],
        ),
        (
            Category::Instruments,
            [
                "piano guitar bass synth",
                "instrument one shot",
                "melody instrument sample",
            ],
        ),
        (
            Category::Fx,
            [
                "sound effect transition",
                "riser impact sweep",
                "cinematic sound effect",
            ],
        ),
        (
            Category::Textures,
            [
                "ambient texture field recording",
                "noise drone ambience",
                "texture soundscape",
            ],
        ),
    ];

    let outcomes = thread::scope(|scope| {
        let workers = plans
            .into_iter()
            .enumerate()
            .map(|(index, (category, queries))| {
                let query = queries[((seed >> (index * 5)) as usize) % queries.len()].to_owned();
                let page = 1 + ((seed >> (12 + index * 3)) % 4) as u32;
                scope.spawn(move || {
                    (
                        category,
                        fetch_search_all_with_page_size(&query, page, DEFAULT_FEED_PAGE_SIZE),
                    )
                })
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|worker| worker.join())
            .collect::<Vec<_>>()
    });

    let providers = [
        CatalogProvider::Openverse,
        CatalogProvider::WikimediaCommons,
        CatalogProvider::InternetArchive,
        CatalogProvider::CcMixter,
    ];
    let mut reports = providers
        .into_iter()
        .map(|provider| ProviderReport {
            provider,
            total: 0,
            scanned: 0,
            accepted: 0,
            error: Some("No category search completed.".into()),
        })
        .collect::<Vec<_>>();
    let mut assets = Vec::new();
    let mut category_failures = Vec::new();

    for (index, outcome) in outcomes.into_iter().enumerate() {
        match outcome {
            Ok((category, Ok(search))) => {
                for report in search.reports {
                    if let Some(combined) =
                        reports.iter_mut().find(|r| r.provider == report.provider)
                    {
                        if report.error.is_none() {
                            combined.total = combined.total.saturating_add(report.total);
                            combined.scanned = combined.scanned.saturating_add(report.scanned);
                            combined.accepted = combined.accepted.saturating_add(report.accepted);
                            combined.error = None;
                        } else if combined.total == 0 && combined.scanned == 0 {
                            combined.error = report.error;
                        }
                    }
                }
                let mut candidates = search.assets;
                candidates
                    .retain(|asset| asset.accepted_license().is_some() && asset.validate().is_ok());
                let selected = choose_default_category_sounds(
                    candidates,
                    category,
                    seed.wrapping_add(index as u64),
                );
                assets.extend(selected);
            }
            Ok((category, Err(error))) => {
                category_failures.push(format!(
                    "{}: {}",
                    category_name(category),
                    compact_error(&error)
                ));
            }
            Err(_) => {
                category_failures.push("A category search worker stopped unexpectedly.".into())
            }
        }
    }

    if assets.is_empty() {
        let failures = if category_failures.is_empty() {
            "No reusable results were returned by the providers.".to_owned()
        } else {
            category_failures.join(" · ")
        };
        return Err(failures);
    }

    let mut seen = std::collections::HashSet::new();
    assets.retain(|asset| seen.insert(asset.id.clone()));
    Ok(AggregateSearch {
        total: assets.len() as u64,
        reports,
        assets,
        has_more: false,
    })
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn choose_default_category_sounds(
    mut candidates: Vec<SoundAsset>,
    category: Category,
    seed: u64,
) -> Vec<SoundAsset> {
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|asset| seen.insert(asset.id.clone()));
    for asset in &mut candidates {
        asset.category = category;
    }

    let providers = ["openverse:", "wikimedia:", "archive:", "ccmixter:"];
    let start = (seed as usize) % providers.len();
    let mut selected = Vec::new();
    for offset in 0..providers.len() {
        let prefix = providers[(start + offset) % providers.len()];
        if let Some(position) = candidates
            .iter()
            .position(|asset| asset.id.starts_with(prefix))
        {
            selected.push(candidates.remove(position));
        }
        if selected.len() >= DEFAULT_SOUNDS_PER_CATEGORY {
            break;
        }
    }
    while selected.len() < DEFAULT_SOUNDS_PER_CATEGORY && !candidates.is_empty() {
        selected.push(candidates.remove(0));
    }
    selected
}
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn compact_error(error: &str) -> String {
    let clean = error.lines().next().unwrap_or(error).trim();
    if clean.chars().count() > 72 {
        format!("{}…", clean.chars().take(71).collect::<String>())
    } else {
        clean.to_owned()
    }
}

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "ios"))))]
fn fetch_download(asset: &SoundAsset, original: bool) -> DownloadResult {
    fetch_download_with_options(asset, original, true, true)
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn asset_is_drum_loop(asset: &SoundAsset) -> bool {
    std::iter::once(asset.title.as_str())
        .chain(asset.tags.iter().map(String::as_str))
        .any(|value| {
            let lower = value.to_ascii_lowercase();
            ["loop", "looped", "beat", "rhythm"]
                .iter()
                .any(|marker| lower.contains(marker))
        })
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn should_analyse_asset(asset: &SoundAsset) -> bool {
    let drum_one_shot = asset.category == Category::Drums && !asset_is_drum_loop(asset);
    !drum_one_shot && (asset.tempo_bpm.is_none() || asset.musical_key.is_none())
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn show_music_metadata(
    ui: &mut egui::Ui,
    asset: &SoundAsset,
    detected_tempo: Option<f32>,
    detected_key: Option<&str>,
    pending: bool,
    error: Option<&str>,
) {
    let source_color = egui::Color32::from_rgb(135, 188, 146);
    let detected_color = egui::Color32::from_rgb(211, 163, 111);
    let mut shown = false;

    ui.horizontal_wrapped(|ui| {
        if let Some(bpm) = asset.tempo_bpm {
            ui.colored_label(source_color, format!("Tempo: {bpm:.1} BPM"));
            shown = true;
        } else if let Some(bpm) = detected_tempo {
            ui.colored_label(detected_color, format!("Tempo: {bpm:.1} BPM"));
            shown = true;
        }

        if let Some(key) = asset.musical_key.as_deref() {
            ui.colored_label(source_color, format!("Key: {key}"));
            shown = true;
        } else if let Some(key) = detected_key {
            ui.colored_label(detected_color, format!("Key: {key}"));
            shown = true;
        }

        if pending {
            ui.weak(if shown {
                "Analysing missing metadata…"
            } else {
                "Analysing tempo and key…"
            });
            shown = true;
        }
        if let Some(error) = error {
            ui.weak(format!("Analysis unavailable: {error}"));
            shown = true;
        }
    });

    let _ = shown;
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn load_preview_asset(
    asset: &SoundAsset,
) -> Result<Arc<honeydew_audio::sample::SampleData>, String> {
    let ready = fetch_download_with_options(asset, false, true, false)?;
    ready
        .sample
        .map(Arc::new)
        .ok_or_else(|| "The source did not provide decodable preview audio.".to_owned())
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn analyse_sample_data(
    asset: &SoundAsset,
    sample: &honeydew_audio::sample::SampleData,
) -> AssetAnalysis {
    AssetAnalysis {
        tempo_bpm: if asset.tempo_bpm.is_none() {
            honeydew_audio::analysis::tempo::detect(sample)
                .map(|estimate| estimate.bpm)
                .or(sample.meta.tempo)
        } else {
            None
        },
        key: if asset.musical_key.is_none() {
            honeydew_audio::analysis::key::detect(sample, 0..sample.frames()).map(|estimate| {
                if estimate.sure {
                    estimate.key.name()
                } else {
                    format!("Possible {}", estimate.key.name())
                }
            })
        } else {
            None
        },
        error: None,
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn analyse_sound(asset: &SoundAsset) -> Result<AssetAnalysis, String> {
    if !should_analyse_asset(asset) {
        return Ok(AssetAnalysis::default());
    }
    let ready = fetch_download_with_limit(asset, false, true, true, MAX_ANALYSIS_BYTES)?;
    Ok(AssetAnalysis {
        tempo_bpm: ready.tempo_bpm,
        key: ready.key,
        error: None,
    })
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_download_with_options(
    asset: &SoundAsset,
    original: bool,
    decode_sample: bool,
    analyse: bool,
) -> DownloadResult {
    let limit = if original {
        MAX_ORIGINAL_BYTES
    } else {
        MAX_PREVIEW_BYTES
    };
    fetch_download_with_limit(asset, original, decode_sample, analyse, limit)
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_download_with_limit(
    asset: &SoundAsset,
    original: bool,
    decode_sample: bool,
    analyse: bool,
    limit: u64,
) -> DownloadResult {
    use crate::update;
    let path = temporary_file("audio-analysis");
    let downloaded = update::get_with_limit(&asset.download_url, &path, limit, &|_| ())
        .map_err(|err| err.to_string());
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
        // Only decoding/analysis uses converted audio; the import paths retain the untouched bytes below.
        let sample = if decode_sample {
            Some(
                honeydew_audio::sample::decode(&bytes)
                    .map_err(|err| format!("Honeydew could not decode this audio file: {err:?}"))?,
            )
        } else {
            None
        };
        let (tempo_bpm, key) = match sample.as_ref().filter(|_| analyse) {
            Some(sample) => (
                if asset.tempo_bpm.is_none() {
                    honeydew_audio::analysis::tempo::detect(sample)
                        .map(|estimate| estimate.bpm)
                        .or(sample.meta.tempo)
                } else {
                    None
                },
                if asset.musical_key.is_none() {
                    honeydew_audio::analysis::key::detect(sample, 0..sample.frames()).map(
                        |estimate| {
                            if estimate.sure {
                                estimate.key.name()
                            } else {
                                format!("Possible {}", estimate.key.name())
                            }
                        },
                    )
                } else {
                    None
                },
            ),
            None => (None, None),
        };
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

fn sound_attribution(asset: &SoundAsset, downloaded_as: &str) -> String {
    format!(
        "Title: {}\nCreator: {}\nProvider: {}\nSource: {}\nAttribution: {}\nLicence: {}\nLicence URL: {}\nDownload: {}\nHoneydew Sounds.\n",
        asset.title,
        asset.creator,
        provider_label(asset),
        asset.page_url,
        asset
            .attribution_text()
            .as_deref()
            .unwrap_or("Not required for this licence"),
        asset
            .accepted_license()
            .map_or("Unknown", |license| license.label()),
        asset.license_url.as_deref().unwrap_or("Not supplied"),
        downloaded_as,
    )
}

fn provider_label(asset: &SoundAsset) -> String {
    if asset.id.starts_with("wikimedia:") {
        return "Wikimedia Commons".into();
    }
    if asset.id.starts_with("archive:") {
        return "Internet Archive".into();
    }
    if asset.id.starts_with("ccmixter:") {
        return "ccMixter".into();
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
pub(crate) struct PanelParams<'a> {
    pub(crate) song: &'a mut Song,
    pub(crate) playhead_tick: u32,
    pub(crate) project: ProjectTarget,
}

/// Shows the catalogue inside Honeydew's main panel.
pub(crate) fn show_in_panel(
    state: &mut State,
    ui: &mut egui::Ui,
    cx: &UiCtx<'_>,
    files: &mut ProjectFiles,
    audio: &mut AudioLink,
    params: PanelParams<'_>,
) -> bool {
    let PanelParams {
        song,
        playhead_tick,
        project,
    } = params;
    let ctx = ui.ctx().clone();
    let mut song_edited = false;
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        state.poll_analysis();
    }
    #[cfg(any(target_arch = "wasm32", target_os = "ios"))]
    let _ = (song, playhead_tick);

    if state.local_browser {
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.button("← Honeydew Sounds").clicked();
            ui.label("Your installed sounds · My Samples · My Sounds · My Recordings");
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
            {
                song_edited |= state.poll_workers(audio, files, song);
            }
            return song_edited;
        }
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        song_edited |= state.poll_workers(audio, files, song);
    }
    state.poll_local(files, audio);
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        if state.search.is_some()
            || state.download.is_some()
            || state.project_import.is_some()
            || state.analysis_worker.is_some()
            || !state.analysis_queue.is_empty()
            || state.preview_worker.is_some()
            || state.preview_analysis_worker.is_some()
            || !state.preview_analysis_queue.is_empty()
            || state.preview_next.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{} Sounds", state.total)).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Browse installed sounds").clicked() {
                state.stop_sample(audio);
                state.local_picker = Some(sample_picker::picker(files));
                state.local_browser = true;
            }
        });
    });

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        ui.horizontal(|ui| {
            let searching = state.search.is_some();
            let downloading = state.download.is_some() || state.project_import.is_some();
            let busy = searching || downloading;
            // Reserve room for the action button. An infinite-width TextEdit consumed
            // the whole row on Android, leaving the Search button outside the panel.
            let button_width = 112.0;
            let query_width =
                (ui.available_width() - button_width - ui.spacing().item_spacing.x).max(120.0);
            let mut query_edit = ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .desired_width(query_width)
                    .hint_text("Search kicks, one-shots, piano, textures…"),
            );
            crate::android_text::edit(&mut query_edit, &mut state.query, 256);
            let submit_from_keyboard =
                query_edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let clicked = ui
                .add_enabled(
                    !busy && !state.query.trim().is_empty(),
                    egui::Button::new(if searching {
                        "Searching…"
                    } else if downloading {
                        "Loading…"
                    } else {
                        "Search"
                    }),
                )
                .clicked();
            if (clicked || submit_from_keyboard) && !busy && !state.query.trim().is_empty() {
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
    // Keep exceptional failures visible without spending a permanent row on routine status text.
    let status_lower = state.status.to_ascii_lowercase();
    if status_lower.contains("failed")
        || status_lower.contains("stopped unexpectedly")
        || status_lower.contains("could not")
        || status_lower.contains("forbidden")
    {
        ui.colored_label(ui.visuals().error_fg_color, &state.status);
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
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    let mut requested_action: Option<(SoundAsset, DownloadAction)> = None;
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    let mut stop_preview_requested = false;
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    let actions_busy =
        state.search.is_some() || state.download.is_some() || state.project_import.is_some();
    egui::ScrollArea::vertical().max_height(ui.available_height().max(120.0)).show(ui, |ui| {
        let visible: Vec<(usize, SoundAsset)> = state.results.iter().cloned().enumerate()
            .filter(|(_, asset)| state.category.is_none_or(|category| asset.category == category))
            .collect();
        if visible.is_empty() {
            if state.results.is_empty() {
                if state.status.to_ascii_lowercase().contains("loading") {
                    ui.label("Loading a fresh selection for all six categories…");
                } else if state.query.trim().is_empty() {
                    ui.label("No default sounds are available right now. Enter a search to find more.");
                } else {
                    ui.label("Search all catalogues to see reusable sounds. Results are licence-checked before display.");
                }
            } else {
                ui.label("No results match this category. Choose All to see every returned sound.");
            }
        }
        for (index, asset) in visible {
            let is_selected = state.selected == Some(index);
            let response = ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(is_selected, egui::RichText::new(&asset.title).strong())
                        .clicked()
                    {
                        selected = Some(index);
                    }
                    ui.weak(format!("From {}", provider_label(&asset)));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{} · {}", asset.creator, category_name(asset.category)));
                    ui.weak(asset.accepted_license().map_or("Licence unavailable", |l| l.label()));
                    if let Some(seconds) = asset.duration_seconds {
                        ui.weak(format!("{seconds:.1}s"));
                    }
                });
                #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
                {
                    let analysis = state.analysis_results.get(&asset.id);
                    show_music_metadata(
                        ui,
                        &asset,
                        analysis.and_then(|value| value.tempo_bpm),
                        analysis.and_then(|value| value.key.as_deref()),
                        should_analyse_asset(&asset) && state.analysis_is_pending(&asset.id),
                        analysis.and_then(|value| value.error.as_deref()),
                    );
                }
                #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
                {
                    ui.horizontal_wrapped(|ui| {
                        let preview_requested =
                            state.preview_requested_id.as_deref() == Some(asset.id.as_str());
                        let preview_preparing = preview_requested
                            || state
                                .preview_worker
                                .as_ref()
                                .is_some_and(|(active, _)| active.id == asset.id)
                            || state.preview_next.as_ref().is_some_and(|next| next.id == asset.id);
                        if ui
                            .add_enabled(
                                !actions_busy && !preview_requested,
                                egui::Button::new(if preview_preparing { "…" } else { "▶" }),
                            )
                            .on_hover_text("Play preview")
                            .clicked()
                        {
                            requested_action = Some((asset.clone(), DownloadAction::Preview));
                        }
                        if ui
                            .add_enabled(
                                state.playing || state.preview_requested_id.is_some(),
                                egui::Button::new("■"),
                            )
                            .on_hover_text(if state.playing_asset_id.as_deref() == Some(asset.id.as_str()) {
                                "Stop this sound preview"
                            } else {
                                "Stop the active preview"
                            })
                            .clicked()
                        {
                            stop_preview_requested = true;
                        }
                        if ui.add_enabled(!actions_busy, egui::Button::new("＋ Track")).on_hover_text("Download original and add a new audio track at the playhead").clicked() {
                            requested_action = Some((asset.clone(), DownloadAction::ImportToProject { tick: playhead_tick }));
                        }
                        if ui.add_enabled(!actions_busy, egui::Button::new("＋ My Sounds")).on_hover_text("Save the original file in My Sounds").clicked() {
                            requested_action = Some((asset.clone(), DownloadAction::ImportToMySounds));
                        }
                    });
                }
            });
            #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
            {
                let preview_requested_this_frame = requested_action
                    .as_ref()
                    .is_some_and(|(requested, action)| {
                        requested.id == asset.id && *action == DownloadAction::Preview
                    });
                if ui.is_rect_visible(response.response.rect)
                    && should_analyse_asset(&asset)
                    && state.selected != Some(index)
                    && !preview_requested_this_frame
                {
                    state.queue_analysis(&asset);
                }
            }
            response.response.on_hover_text(asset.tags.join(", "));
        }
    });
    if let Some(index) = selected {
        state.selected = Some(index);
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        if stop_preview_requested {
            state.stop_sample(audio);
        }
        if let Some((asset, action)) = requested_action {
            if action == DownloadAction::Preview {
                state.request_preview(&asset, audio);
            } else {
                state.stop_sample(audio);
                state.begin_download(&asset, action);
            }
        }
    }

    if let Some(asset) = state
        .selected
        .and_then(|index| state.results.get(index))
        .cloned()
    {
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        state.queue_preview(&asset);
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
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        state.search.is_none() && state.download.is_none() && state.project_import.is_none(),
                        egui::Button::new("Preview"),
                    )
                    .clicked()
                {
                    state.request_preview(&asset, audio);
                }
                let original_ready = state.cached_download.as_ref().is_some_and(|item| item.id == asset.id);
                let original_label = "Download source audio";
                if ui.add_enabled(
                    state.search.is_none() && state.download.is_none() && state.project_import.is_none(),
                    egui::Button::new(original_label),
                ).clicked() {
                    state.stop_sample(audio);
                    state.begin_download(&asset, DownloadAction::CacheOriginal);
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
                    let tempo_metadata = asset
                        .tempo_bpm
                        .map(|bpm| format!("Tempo: {bpm:.1} BPM (provided by source)\n"))
                        .or_else(|| cached.tempo_bpm.map(|bpm| format!("Tempo: {bpm:.1} BPM (detected locally)\n")))
                        .unwrap_or_else(|| "Tempo: unavailable\n".into());
                    let key_metadata = asset
                        .musical_key
                        .as_deref()
                        .map(|key| format!("Key: {key} (provided by source)\n"))
                        .or_else(|| cached.key.as_deref().map(|key| format!("Key: {key} (detected locally)\n")))
                        .unwrap_or_else(|| "Key: unavailable\n".into());
                    let analysis = format!("{tempo_metadata}{key_metadata}");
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
                if ui
                    .add_enabled(
                        state.playing || state.preview_requested_id.is_some(),
                        egui::Button::new("■ Stop preview"),
                    )
                    .clicked()
                {
                    state.stop_sample(audio);
                }
            });
            if let Some(cached) = state
                .cached_download
                .as_ref()
                .filter(|cached| cached.id == asset.id)
            {
                let detected = state.analysis_results.get(&asset.id);
                let detected_tempo = cached
                    .tempo_bpm
                    .or_else(|| detected.and_then(|analysis| analysis.tempo_bpm));
                let detected_key = cached
                    .key
                    .as_deref()
                    .or_else(|| detected.and_then(|analysis| analysis.key.as_deref()));
                show_music_metadata(ui, &asset, detected_tempo, detected_key, false, None);
                let project_tempo = asset.tempo_bpm.or(detected_tempo);
                let project_key = asset.musical_key.as_deref().or(detected_key);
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
                if let Some(bpm) = project_tempo {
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
                if let Some(key) = project_key {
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
        ui.label(format!("Page {}", state.page));
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        {
            let searching = state.search.is_some();
            if ui
                .add_enabled(
                    !searching && state.download.is_none() && state.has_more,
                    egui::Button::new("Load more"),
                )
                .clicked()
            {
                state.page += 1;
                state.begin_search();
            }
        }
    });
    song_edited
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
    fn default_sound_cards_are_limited_and_rotate_across_catalogue_sources() {
        let asset = |id: &str| SoundAsset {
            id: id.into(),
            title: "Example sound".into(),
            creator: "Example creator".into(),
            category: Category::Drums,
            duration_seconds: Some(1.0),
            sample_rate: Some(44_100),
            tempo_bpm: None,
            musical_key: None,
            page_url: "https://example.org/item".into(),
            download_url: "https://example.org/item.wav".into(),
            license_id: "CC0-1.0".into(),
            license_url: None,
            attribution: None,
            tags: vec![],
        };
        let candidates = vec![
            asset("openverse:1"),
            asset("openverse:2"),
            asset("wikimedia:3"),
            asset("archive:4"),
            asset("ccmixter:5"),
        ];
        let selected = choose_default_category_sounds(candidates, Category::Textures, 1);
        assert_eq!(selected.len(), DEFAULT_SOUNDS_PER_CATEGORY);
        assert!(
            selected
                .iter()
                .all(|item| item.category == Category::Textures)
        );
        assert_ne!(
            selected[0].id.split(':').next(),
            selected[1].id.split(':').next()
        );
        assert_ne!(selected[0].id, selected[1].id);
    }

    #[test]
    fn local_analysis_skips_drum_one_shots_but_keeps_drum_loops_eligible() {
        let make_asset = |title: &str, tags: Vec<String>| SoundAsset {
            id: "test:sound".into(),
            title: title.into(),
            creator: "Creator".into(),
            category: Category::Drums,
            duration_seconds: Some(1.0),
            sample_rate: Some(44_100),
            tempo_bpm: None,
            musical_key: None,
            page_url: "https://example.org/sound".into(),
            download_url: "https://example.org/sound.wav".into(),
            license_id: "CC0-1.0".into(),
            license_url: None,
            attribution: None,
            tags,
        };
        let one_shot = make_asset("Dry kick one-shot", vec!["kick".into()]);
        let drum_loop = make_asset("Drum loop", vec!["loop".into()]);
        assert!(!should_analyse_asset(&one_shot));
        assert!(should_analyse_asset(&drum_loop));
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
mod live_sound_source_tests {
    use super::*;

    #[test]
    #[ignore = "requires internet access to the live sound catalogues"]
    fn all_sources_are_queried_and_a_combined_preview_decodes() {
        let search = fetch_search_all("kick drum", 1).expect("multi-source search should complete");
        assert_eq!(search.reports.len(), 4, "every catalogue must be queried");
        let failed_sources = search
            .reports
            .iter()
            .filter_map(|report| {
                report
                    .error
                    .as_ref()
                    .map(|error| format!("{}: {error}", report.provider.label()))
            })
            .collect::<Vec<_>>();
        assert!(
            failed_sources.is_empty(),
            "Some catalogues failed live search: {failed_sources:?}"
        );
        for report in &search.reports {
            eprintln!(
                "source={} total={} checked={} reusable={} error={:?}",
                report.provider.label(),
                report.total,
                report.scanned,
                report.accepted,
                report.error
            );
        }
        assert!(
            !search.assets.is_empty(),
            "combined search returned no reusable licensed audio"
        );
        let mut failures = Vec::new();
        let mut decoded = false;
        for asset in search.assets.iter().take(48) {
            match fetch_download(asset, false) {
                Ok(preview)
                    if preview
                        .sample
                        .as_ref()
                        .is_some_and(|sample| sample.frames() > 0)
                        && !preview.bytes.is_empty() =>
                {
                    eprintln!(
                        "decoded source={} title={:?} frames={} bytes={} format={}",
                        provider_label(asset),
                        asset.title,
                        preview.sample.as_ref().map_or(0, |sample| sample.frames()),
                        preview.bytes.len(),
                        preview.extension
                    );
                    decoded = true;
                    break;
                }
                Ok(_) => failures.push(format!("{} decoded no frames", asset.id)),
                Err(error) => failures.push(format!("{}: {error}", asset.id)),
            }
        }
        assert!(decoded, "No sound preview decoded: {failures:?}");
    }
}
