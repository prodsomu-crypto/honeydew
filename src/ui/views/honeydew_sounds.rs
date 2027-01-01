//! Honeydew Sounds: a searchable catalogue of open, redistributable SoundFont banks.
//!
//! SF2 files are downloaded from their listed source, checked against the catalogue's size and
//! SHA-256, parsed by Honeydew's SoundFont parser, then stored in My SoundFonts. The existing
//! SoundFont Player and its Patch picker remain the playback and selection path.

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::path::PathBuf;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::Arc;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::sync::mpsc::{self, Receiver, TryRecvError};
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::thread;
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::audio_link::AudioLink;
use crate::project_files::ProjectFiles;
use crate::song::Song;
use crate::ui::UiCtx;
use eframe::egui;

use crate::content::soundfonts::{self, Kind, Provider, SoundFont};

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
type DownloadState = (
    SoundFont,
    Receiver<Result<VerifiedBank, String>>,
    Arc<AtomicU64>,
);

#[derive(Default)]
pub struct State {
    query: String,
    kind: Kind,
    provider: Provider,
    entries: Vec<SoundFont>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    loaded: bool,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    attempted: bool,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    temp_dir: Option<PathBuf>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    loading: Option<Receiver<Result<Vec<SoundFont>, String>>>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    download: Option<DownloadState>,
    status: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProjectTarget {
    pub(crate) tempo_bpm: f64,
    pub(crate) key_root: i32,
    pub(crate) key_scale: i32,
}

pub(crate) struct PanelParams<'a> {
    pub(crate) song: &'a mut Song,
    pub(crate) playhead_tick: u32,
    pub(crate) project: ProjectTarget,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
struct VerifiedBank {
    bytes: Vec<u8>,
    presets: usize,
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
static TEMPORARY_ID: AtomicU64 = AtomicU64::new(1);

impl State {
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    /// Fetches the current metadata catalogue once per app session.
    pub(crate) fn begin_default_feed(&mut self, files: &ProjectFiles) {
        if self.loaded || self.attempted || self.loading.is_some() {
            return;
        }
        let Some(temp_dir) = files.soundfonts_dir() else {
            self.attempted = true;
            self.status = "The user SoundFonts folder is unavailable.".into();
            return;
        };
        self.attempted = true;
        self.temp_dir = Some(temp_dir.clone());
        self.status = "Loading open SoundFont catalogue…".into();
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(fetch_registry(&temp_dir));
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn refresh(&mut self, files: &ProjectFiles) {
        if self.loading.is_some() || self.download.is_some() {
            return;
        }
        self.entries.clear();
        self.loaded = false;
        self.attempted = false;
        self.begin_default_feed(files);
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn start_download(&mut self, asset: &SoundFont) {
        if self.download.is_some() {
            return;
        }
        let Some(file) = asset.download.clone() else {
            self.status =
                "This bank needs archive extraction or a manual download from its source page."
                    .into();
            return;
        };
        let Some(temp_dir) = self.temp_dir.clone() else {
            self.status = "The private SoundFonts download folder is unavailable.".into();
            return;
        };
        let asset = asset.clone();
        let progress = Arc::new(AtomicU64::new(0));
        let worker_progress = progress.clone();
        let (tx, rx) = mpsc::channel();
        self.download = Some((asset.clone(), rx, progress));
        self.status = format!("Downloading {} from {}…", asset.name, asset.vendor);
        thread::spawn(move || {
            let result = download_and_verify(&file, &worker_progress, &temp_dir);
            let _ = tx.send(result);
        });
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    fn poll_workers(&mut self, files: &mut ProjectFiles) {
        if let Some(receiver) = self.loading.as_ref() {
            match receiver.try_recv() {
                Ok(Ok(entries)) => {
                    self.loading = None;
                    self.loaded = true;
                    self.entries = entries;
                    self.status = format!(
                        "Loaded {} open SoundFont entries. Banks with unsupported archives are listed as source links only.",
                        self.entries.len()
                    );
                }
                Ok(Err(error)) => {
                    self.loading = None;
                    self.loaded = false;
                    self.status = format!("SoundFont catalogue failed: {error}");
                }
                Err(TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.loaded = false;
                    self.status = "SoundFont catalogue worker stopped unexpectedly.".into();
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let ready =
            self.download
                .as_ref()
                .and_then(|(asset, receiver, _)| match receiver.try_recv() {
                    Ok(result) => Some((asset.clone(), result)),
                    Err(TryRecvError::Disconnected) => Some((
                        asset.clone(),
                        Err("SoundFont download worker stopped unexpectedly.".into()),
                    )),
                    Err(TryRecvError::Empty) => None,
                });
        if let Some((asset, result)) = ready {
            self.download = None;
            match result {
                Ok(verified) => {
                    let attribution = format!(
                        "Title: {}\nAuthor / provider: {}\nRegistry ID: {}\nLicence: {}\nLicence URL: {}\nSource: {}\nHomepage: {}\nFormat: SF2\nSHA-256: {}\nPreset count: {}\nDownloaded through Honeydew Sounds.\n",
                        asset.name,
                        asset.vendor,
                        asset.slug,
                        asset.license,
                        asset.license_url.as_deref().unwrap_or("Not supplied"),
                        asset.source_url,
                        asset.homepage.as_deref().unwrap_or("Not supplied"),
                        asset
                            .download
                            .as_ref()
                            .map_or("Not supplied", |file| file.sha256.as_str()),
                        verified.presets
                    );
                    match files.keep_downloaded_soundfont(&asset.name, verified.bytes, &attribution)
                    {
                        Ok(path) => {
                            self.status = format!(
                                "Installed {} ({} presets) in My SoundFonts: {}. Open the SoundFont Player's Patch picker to load it.",
                                asset.name,
                                verified.presets,
                                path.file_name().unwrap_or_default().to_string_lossy()
                            );
                        }
                        Err(error) => {
                            self.status = format!("Could not install {}: {error}", asset.name);
                        }
                    }
                }
                Err(error) => {
                    self.status = format!("Download failed for {}: {error}", asset.name);
                }
            }
        }
    }

    pub(crate) fn leave(&mut self, _files: &mut ProjectFiles, _audio: &mut AudioLink) {
        // Catalogue and bank downloads are self-contained worker tasks; do not abandon a partial
        // download just because the user temporarily switched to another menu tab.
    }
}

/// Metadata response: bounded, HTTPS-only transfer on a worker thread.
#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn fetch_registry(temp_dir: &std::path::Path) -> Result<Vec<SoundFont>, String> {
    std::fs::create_dir_all(temp_dir).map_err(|error| error.to_string())?;
    let path = temporary_file(temp_dir, "registry.json");
    let result = (|| {
        crate::update::get_catalogue_with_limit(
            soundfonts::REGISTRY_URL,
            &path,
            soundfonts::MAX_REGISTRY_BYTES,
            &|_| {},
        )
        .map_err(|error| error.to_string())?;
        let size = std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .len();
        if size == 0 || size > soundfonts::MAX_REGISTRY_BYTES {
            return Err("Catalogue response is empty or too large.".into());
        }
        let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        soundfonts::parse_registry(&bytes)
    })();
    let _ = std::fs::remove_file(path);
    result
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn download_and_verify(
    file: &soundfonts::DownloadFile,
    progress: &AtomicU64,
    temp_dir: &std::path::Path,
) -> Result<VerifiedBank, String> {
    std::fs::create_dir_all(temp_dir).map_err(|error| error.to_string())?;
    let path = temporary_file(temp_dir, "sf2");
    let result = (|| {
        crate::update::get_soundfont_with_limit(
            &file.url,
            &path,
            file.expected_bytes,
            &|received| progress.store(received, Ordering::Relaxed),
        )
        .map_err(|error| error.to_string())?;

        let size = std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .len();
        if size != file.expected_bytes {
            return Err(format!(
                "Downloaded size did not match the catalogue (expected {}, received {}).",
                file.expected_bytes, size
            ));
        }
        let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        let presets = verify_bank_bytes(file, &bytes)?;
        Ok(VerifiedBank { bytes, presets })
    })();
    let _ = std::fs::remove_file(path);
    result
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn verify_bank_bytes(file: &soundfonts::DownloadFile, bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() as u64 != file.expected_bytes {
        return Err(format!(
            "Downloaded size did not match the catalogue (expected {}, received {}).",
            file.expected_bytes,
            bytes.len()
        ));
    }
    let digest = {
        use sha2::Digest;
        format!("{:x}", sha2::Sha256::digest(bytes))
    };
    if digest != file.sha256 {
        return Err("SHA-256 verification failed; the file was not installed.".into());
    }
    let presets = crate::sf2::presets(bytes)
        .map_err(|error| format!("The downloaded file is not a playable SF2 SoundFont: {error}"))?;
    if presets.is_empty() {
        return Err("The downloaded SoundFont has no playable presets.".into());
    }
    Ok(presets.len())
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
fn temporary_file(dir: &std::path::Path, extension: &str) -> PathBuf {
    let id = TEMPORARY_ID.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    dir.join(format!(
        ".honeydew-soundfont-{}-{stamp}-{id}.{extension}.tmp",
        std::process::id()
    ))
}

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "ios"))))]
mod tests {
    use super::*;

    fn download_file(bytes: &[u8]) -> soundfonts::DownloadFile {
        use sha2::Digest;
        soundfonts::DownloadFile {
            url: "https://example.org/test.sf2".into(),
            expected_bytes: bytes.len() as u64,
            sha256: format!("{:x}", sha2::Sha256::digest(bytes)),
        }
    }

    #[test]
    fn install_validation_accepts_a_playable_sf2_only_when_size_and_hash_match() {
        let bytes = crate::sf2::tests::soundfont(&[("Warm Keys", 0, 0)]);
        let file = download_file(&bytes);
        assert_eq!(verify_bank_bytes(&file, &bytes), Ok(1));

        let mut corrupted = bytes.clone();
        corrupted[20] ^= 0x01;
        assert!(verify_bank_bytes(&file, &corrupted).is_err());

        let mut wrong_size = file;
        wrong_size.expected_bytes += 1;
        assert!(verify_bank_bytes(&wrong_size, &bytes).is_err());
    }

    #[test]
    fn install_validation_rejects_non_soundfont_bytes_even_with_a_matching_hash() {
        let bytes = b"not an SF2 file";
        let file = download_file(bytes);
        let error = verify_bank_bytes(&file, bytes).unwrap_err();
        assert!(error.contains("playable SF2"));
    }
}

/// Shows the SoundFont catalogue inside Honeydew's main panel.
pub(crate) fn show_in_panel(
    state: &mut State,
    ui: &mut egui::Ui,
    cx: &UiCtx<'_>,
    files: &mut ProjectFiles,
    _audio: &mut AudioLink,
    params: PanelParams<'_>,
) -> bool {
    let PanelParams {
        song,
        playhead_tick,
        project,
    } = params;
    let _ = (song, playhead_tick, project);

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    {
        if !state.loaded && state.loading.is_none() {
            state.begin_default_feed(files);
        }
        state.poll_workers(files);
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    let context = ui.ctx().clone();
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    if state.loading.is_some() || state.download.is_some() {
        context.request_repaint_after(std::time::Duration::from_millis(50));
    }

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("SoundFont library").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
            if ui
                .add_enabled(
                    state.loading.is_none() && state.download.is_none(),
                    egui::Button::new("↻ Refresh"),
                )
                .clicked()
            {
                state.refresh(files);
            }
        });
    });
    ui.label(
        "Find open, redistributable SF2 banks. Downloads are saved in My SoundFonts and load through the existing SoundFont Player.",
    );
    #[cfg(any(target_arch = "wasm32", target_os = "ios"))]
    ui.weak("Online catalogue downloads are not enabled on this platform. Open each source page to get the bank manually.");

    ui.horizontal(|ui| {
        let width = (ui.available_width() - 90.0).max(110.0);
        let mut edit = ui.add(
            egui::TextEdit::singleline(&mut state.query)
                .desired_width(width)
                .hint_text("Search piano, bass, drums, strings…"),
        );
        crate::android_text::edit(&mut edit, &mut state.query, 128);
        if ui
            .add_enabled(!state.query.trim().is_empty(), egui::Button::new("Clear"))
            .clicked()
        {
            state.query.clear();
        }
    });

    ui.horizontal_wrapped(|ui| {
        for kind in Kind::FILTERS {
            ui.selectable_value(&mut state.kind, kind, kind.label());
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.weak("Provider");
        for provider in Provider::FILTERS {
            ui.selectable_value(&mut state.provider, provider, provider.label());
        }
    });

    ui.separator();
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    if let Some((asset, _, progress)) = state.download.as_ref() {
        let received = progress.load(Ordering::Relaxed);
        let total = asset
            .download
            .as_ref()
            .map_or(0, |file| file.expected_bytes);
        let fraction = if total == 0 {
            0.0
        } else {
            (received as f32 / total as f32).clamp(0.0, 1.0)
        };
        ui.add(
            egui::ProgressBar::new(fraction)
                .show_percentage()
                .text(format!("Downloading {}", asset.name)),
        );
    }
    ui.label(&state.status);

    let visible: Vec<&SoundFont> = state
        .entries
        .iter()
        .filter(|entry| entry.matches(&state.query, state.kind, state.provider))
        .collect();
    ui.label(format!(
        "{} matching banks · {} in catalogue",
        visible.len(),
        state.entries.len()
    ));

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    let downloading = state.download.is_some() || state.loading.is_some();
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    let mut requested: Option<SoundFont> = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height(ui.available_height().max(120.0))
        .show(ui, |ui| {
            if visible.is_empty() {
                #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
                {
                    if state.loading.is_some() {
                        ui.label("Fetching the SoundFont catalogue…");
                    } else if state.entries.is_empty() {
                        ui.label("No catalogue entries are loaded. Use Refresh to try again.");
                    } else {
                        ui.label("No banks match these filters. Try another search or provider.");
                    }
                }
                #[cfg(any(target_arch = "wasm32", target_os = "ios"))]
                {
                    if state.entries.is_empty() {
                        ui.label("The online catalogue is not enabled on this platform.");
                    } else {
                        ui.label("No banks match these filters. Try another search or provider.");
                    }
                }
            }
            for entry in visible {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(&entry.name).strong());
                        ui.weak(&entry.vendor);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(count) = entry.preset_count {
                                ui.weak(format!("{count} presets"));
                            }
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(entry.kind.label());
                        ui.weak(&entry.license);
                        ui.weak(entry.size_label());
                    });
                    if !entry.description.is_empty() {
                        ui.label(&entry.description);
                    }
                    if let Some(reason) = entry.source_only_reason.as_deref() {
                        ui.weak(reason);
                    }
                    ui.horizontal_wrapped(|ui| {
                        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
                        {
                            let download_enabled = entry.download.is_some() && !downloading;
                            if ui
                                .add_enabled(
                                    download_enabled,
                                    egui::Button::new(if downloading {
                                        "Downloading…"
                                    } else {
                                        "↓ Install SF2"
                                    }),
                                )
                                .clicked()
                            {
                                requested = Some(entry.clone());
                            }
                        }
                        ui.hyperlink_to("Source ↗", &entry.source_url);
                        if let Some(homepage) = entry.homepage.as_deref()
                            && homepage != entry.source_url
                        {
                            ui.hyperlink_to("Project ↗", homepage);
                        }
                        if let Some(license_url) = entry.license_url.as_deref() {
                            ui.hyperlink_to("Licence ↗", license_url);
                        }
                    });
                });
            }
        });

    #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
    if let Some(asset) = requested {
        state.start_download(&asset);
    }
    let _ = cx;
    false
}
