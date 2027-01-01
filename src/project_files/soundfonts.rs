//! The SoundFont Player's files: the user's `My SoundFonts` folder, which the patch picker lists, and the SoundFont a
//! module's `SF2D` names, read for its patches. The app ships no SoundFonts: the user folder holds them, and the
//! Original Content folder's `SoundFonts` folder, once the user dropped it in ([`super::content`]).

use std::io;
use std::path::{Component, Path, PathBuf};

use super::ProjectFiles;
use crate::flm::chunk::{ContentPath, ContentRoot};
use crate::sf2::{Preset, Sf2Error};

/// The user folder SoundFonts are in.
pub const SOUNDFONTS_FOLDER: &str = "My SoundFonts";
/// The SoundFont file type.
pub const SF2_EXT: &str = "sf2";
/// The SFZ file type, which the SoundFont Player plays as a SoundFont of one patch.
pub const SFZ_EXT: &str = "sfz";
/// The files the SoundFont Player plays.
pub const SOUNDFONT_EXTS: [&str; 2] = [SF2_EXT, SFZ_EXT];

/// Whether `path` names an SFZ (by its extension, without case).
pub(crate) fn is_sfz(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(SFZ_EXT))
}

/// Whether `path` names a file the SoundFont Player plays: a SoundFont or an SFZ.
pub(crate) fn is_soundfont(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default();
    SOUNDFONT_EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x))
}

impl ProjectFiles {
    /// `My SoundFonts`. `None` without a user folder.
    pub fn soundfonts_dir(&self) -> Option<PathBuf> {
        Some(self.user.as_ref()?.join(SOUNDFONTS_FOLDER))
    }

    /// Where the file `path` (an `SF2D` path) names is, as the SoundFont picker's library lists it: in the user folder
    /// (`@L@`) or the content folder (`@R@`, [`Self::resolve`]). `None` for any other path (see [`Self::soundfont`]),
    /// and for one that could leave its folder (a root, a `..`): a song file must not read any other file.
    pub fn library_path(&self, path: &ContentPath) -> Option<PathBuf> {
        in_library(path)?;
        self.resolve(path)
    }

    /// Whether the relative path a song file holds names something inside the root it is joined to: not empty, and
    /// plain names only, so no root, drive, `..`, or leading `./` (or `.`). `.` further in is dropped
    /// (`Path::components`): `My Samples/./a.wav` is `My Samples/a.wav`. The guard on every path a song file names.
    pub(crate) fn stays_inside(relative: &Path) -> bool {
        let mut parts = relative.components().peekable();
        parts.peek().is_some() && parts.all(|c| matches!(c, Component::Normal(_)))
    }

    /// The patches of the SoundFont (or SFZ, [`crate::sf2::patches`]) `path` (an `SF2D` path) names. Only a user-folder
    /// or content-folder shorthand can name one: `SF2D` holds no other path.
    pub fn soundfont(&self, sf2d_path: &ContentPath) -> Result<Vec<Preset>, Sf2Error> {
        let path = self.library_path(sf2d_path).ok_or(Sf2Error::NotFound)?;
        // ponytail: reads the whole file for its headers, once per SoundFont (the rack keeps what it read); seek
        // past the `sdta` samples if large banks stall the frame.
        let read = self.read_user_file(&path);
        let bytes = read.map_err(|e| read_error(&e, !self.copies && path.exists()))?;
        if !is_sfz(&path) {
            return crate::sf2::patches(&path, &bytes);
        }
        // Its `#include`s as the engine reads them, from its folder and inside the library.
        let include = |name: &str| {
            let file = crate::sample_cache::sfz_file(sf2d_path, name)?;
            let bytes = self.read_user_file(&self.library_path(&file)?).ok()?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        };
        Ok(vec![crate::sf2::sfz_patch(&path, &bytes, &include)])
    }
}

impl ProjectFiles {
    /// Installs a verified SF2 bank into My SoundFonts and keeps its author/licence details beside it.
    /// The file is re-parsed here as a final guard; a caller cannot store arbitrary bytes as an SF2.
    pub fn keep_downloaded_soundfont(
        &mut self,
        title: &str,
        bytes: Vec<u8>,
        attribution: &str,
    ) -> io::Result<PathBuf> {
        if bytes.is_empty() || bytes.len() as u64 > crate::content::soundfonts::MAX_BANK_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "SoundFont size is outside the allowed limit",
            ));
        }
        if attribution.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Source and licence details are required",
            ));
        }
        let presets = crate::sf2::presets(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        if presets.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The SoundFont contains no playable presets",
            ));
        }

        let mut stem = String::new();
        for ch in title.chars() {
            if stem.chars().count() >= 64 {
                break;
            }
            stem.push(
                if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.') {
                    ch
                } else {
                    '_'
                },
            );
        }
        let stem = stem.trim().trim_matches('.');
        let stem = if stem.is_empty() {
            "Downloaded SoundFont"
        } else {
            stem
        };
        let dir = self
            .soundfonts_dir()
            .ok_or_else(|| io::Error::other("The user SoundFonts folder is unavailable"))?;
        let mut name = stem.to_owned();
        let mut suffix = 2usize;
        while self.taken(&dir.join(format!("{name}.{SF2_EXT}")))
            || self.taken(&dir.join(format!("{name}.txt")))
        {
            name = format!("{stem} ({suffix})");
            suffix = suffix.saturating_add(1);
        }
        let target = dir.join(format!("{name}.{SF2_EXT}"));
        let sidecar = target.with_extension("txt");

        // Save the credit record first. If the bank write fails, remove the sidecar rather than leave
        // an orphan that looks like an installed bank.
        self.write_user_file(&sidecar, attribution.as_bytes().to_vec())?;
        if let Err(error) = self.write_user_file(&target, bytes) {
            if self.copies {
                use crate::ui::main_menu::SongLibrary;
                let _ = self.user_copies.remove(&sidecar);
            } else {
                let _ = std::fs::remove_file(&sidecar);
            }
            return Err(error);
        }
        self.library_changes += 1;
        Ok(target)
    }
}

/// The path under the user folder that the `@L@` path `path` names, when it is a file inside it
/// ([`ProjectFiles::stays_inside`]); `None` for any other path (the audio editor's own-folder rule).
pub(crate) fn in_user_folder(path: &ContentPath) -> Option<&Path> {
    match path {
        ContentPath::Shorthand {
            root: ContentRoot::User,
            ..
        } => in_library(path),
        _ => None,
    }
}

/// The path under its folder that the `SF2D` path `path` names: only a user-folder or content-folder shorthand that
/// cannot leave it (no root, no `..`), as a song file must not read any other file. The engine's SoundFont load checks
/// the same (`sample_cache`).
pub(crate) fn in_library(path: &ContentPath) -> Option<&Path> {
    let ContentPath::Shorthand {
        root: ContentRoot::User | ContentRoot::App,
        relative,
    } = path
    else {
        return None;
    };
    let relative = Path::new(relative);
    ProjectFiles::stays_inside(relative).then_some(relative)
}

/// The [`Sf2Error`] of a failed read whose message is `error`, of a file that is `there` or not.
fn read_error(error: &str, there: bool) -> Sf2Error {
    match error {
        _ if error == super::too_large() => Sf2Error::TooLarge,
        _ if there => Sf2Error::Unreadable,
        _ => Sf2Error::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_files::mem::MemFiles;
    use crate::sf2::tests::soundfont;

    fn user(relative: &str) -> ContentPath {
        ContentPath::Shorthand {
            root: ContentRoot::User,
            relative: relative.into(),
        }
    }

    fn names(read: Result<Vec<Preset>, Sf2Error>) -> Result<Vec<String>, Sf2Error> {
        read.map(|p| p.into_iter().map(|p| p.name).collect())
    }

    #[test]
    fn a_file_over_the_size_limit_is_too_large_not_missing() {
        let error = |e: String, there| read_error(&e, there);
        assert_eq!(
            error(crate::project_files::too_large(), true),
            Sf2Error::TooLarge
        );
        assert_eq!(error("denied".into(), true), Sf2Error::Unreadable);
        assert_eq!(error("not found".into(), false), Sf2Error::NotFound);
    }

    #[test]
    fn on_the_web_my_soundfonts_holds_this_sessions_copies() {
        let mut files = ProjectFiles::with_provider(Box::new(MemFiles::default()));
        let dir = files.soundfonts_dir().unwrap();
        assert_eq!(dir, Path::new("My SoundFonts"));
        let path = dir.join("Keys").join("Piano.sf2");
        files.keep_user_file(&path, soundfont(&[("Grand", 0, 0), ("Upright", 1, 0)]));
        let shorthand = files.shorthand(&path).unwrap();
        assert_eq!(shorthand, user("My SoundFonts/Keys/Piano.sf2"));
        assert_eq!(files.library_path(&shorthand), Some(path));
        // An empty path names the user folder itself, not a file in it: nothing, as for a sample's path.
        assert_eq!(files.library_path(&user("")), None);
        assert_eq!(
            names(files.soundfont(&shorthand)),
            Ok(vec!["Grand".into(), "Upright".into()])
        );
        assert_eq!(
            names(files.soundfont(&user("My SoundFonts/Gone.sf2"))),
            Err(Sf2Error::NotFound)
        );
        files.keep_user_file(Path::new("My SoundFonts/Bad.sf2"), b"RIFF".to_vec());
        assert_eq!(
            names(files.soundfont(&user("My SoundFonts/Bad.sf2"))),
            Err(Sf2Error::NotSoundFont)
        );
        // Whole patch headers over cut-off samples: the engine cannot play it, so the rack reads an error, not patches.
        let cut = crate::sf2::tests::cut_off_samples(&[("Grand", 0, 0)]);
        files.keep_user_file(Path::new("My SoundFonts/Cut.sf2"), cut);
        assert_eq!(
            names(files.soundfont(&user("My SoundFonts/Cut.sf2"))),
            Err(Sf2Error::Corrupted)
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn on_the_desktop_my_soundfonts_is_in_the_user_folder() {
        let root =
            std::env::temp_dir().join(format!("honeydew-k3-soundfonts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = ProjectFiles {
            user: Some(root.clone()),
            copies: false,
            ..ProjectFiles::with_provider(
                Box::<crate::project_files::native::NativeFiles>::default(),
            )
        };
        let dir = files.soundfonts_dir().unwrap();
        assert_eq!(dir, root.join("My SoundFonts"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Pad.sf2");
        std::fs::write(&path, soundfont(&[("Warm", 0, 0)])).unwrap();
        let shorthand = files.shorthand(&path).unwrap();
        assert_eq!(shorthand, user("My SoundFonts/Pad.sf2"));
        assert_eq!(files.library_path(&shorthand).as_ref(), Some(&path));
        assert_eq!(names(files.soundfont(&shorthand)), Ok(vec!["Warm".into()]));
        // Outside the user folder: no shorthand. Other roots and plain paths name nothing that is there (the content
        // folder holds no `My SoundFonts`).
        assert_eq!(files.shorthand(&std::env::temp_dir().join("Pad.sf2")), None);
        let app = ContentPath::Shorthand {
            root: ContentRoot::App,
            relative: "My SoundFonts/Pad.sf2".into(),
        };
        let plain = ContentPath::Plain(path.to_string_lossy().into_owned());
        // A path that leaves the user folder names nothing, though the file is there.
        let up = format!(
            "../{}/My SoundFonts/Pad.sf2",
            root.file_name().unwrap().to_string_lossy()
        );
        let escapes = [
            path.to_string_lossy().into_owned(),
            up,
            "My SoundFonts/../My SoundFonts/Pad.sf2".to_owned(),
        ];
        let escapes = escapes.map(|p| user(&p));
        for path in [app, plain].into_iter().chain(escapes) {
            assert_eq!(files.library_path(&path), None, "{path:?}");
            assert_eq!(
                names(files.soundfont(&path)),
                Err(Sf2Error::NotFound),
                "{path:?}"
            );
        }
        // A file that is there but cannot be read is not missing.
        std::fs::create_dir(dir.join("Folder.sf2")).unwrap();
        let folder = files.soundfont(&user("My SoundFonts/Folder.sf2"));
        assert_eq!(folder, Err(Sf2Error::Unreadable));
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn downloaded_soundfonts_are_validated_saved_with_credits_and_never_overwritten() {
        let mut files = ProjectFiles::with_provider(Box::new(MemFiles::default()));
        let bytes = soundfont(&[("Warm Keys", 0, 0), ("Soft Piano", 1, 0)]);
        let attribution = "Author: Example\nLicence: CC0-1.0\nSource: https://example.org\n";
        let first = files
            .keep_downloaded_soundfont("../../Warm Keys: Room/", bytes.clone(), attribution)
            .unwrap();
        let second = files
            .keep_downloaded_soundfont("../../Warm Keys: Room/", bytes.clone(), attribution)
            .unwrap();

        assert!(first.starts_with(files.soundfonts_dir().unwrap()));
        assert_eq!(first.extension().and_then(|ext| ext.to_str()), Some("sf2"));
        assert_ne!(first, second, "an existing bank must never be overwritten");
        assert_eq!(files.read_user_file(&first).unwrap(), bytes);
        assert_eq!(
            files.read_user_file(&first.with_extension("txt")).unwrap(),
            attribution.as_bytes()
        );
        let shorthand = files.shorthand(&first).unwrap();
        assert_eq!(
            names(files.soundfont(&shorthand)),
            Ok(vec!["Warm Keys".into(), "Soft Piano".into()])
        );
        assert_eq!(files.library_changes(), 2);
    }

    #[test]
    fn downloaded_soundfont_storage_rejects_invalid_banks_and_missing_credits() {
        let mut files = ProjectFiles::with_provider(Box::new(MemFiles::default()));
        let valid = soundfont(&[("Warm Keys", 0, 0)]);
        assert!(
            files
                .keep_downloaded_soundfont("Warm Keys", b"RIFF but not an SF2".to_vec(), "Licence")
                .is_err()
        );
        assert!(
            files
                .keep_downloaded_soundfont("Warm Keys", valid.clone(), "  ")
                .is_err()
        );
        assert_eq!(files.library_changes(), 0);
        assert!(
            files
                .soundfont(&user("My SoundFonts/Warm Keys.sf2"))
                .is_err(),
            "rejected files must not appear in the SoundFont Player library"
        );
    }
}
