# Honeydew Sounds

## Android Phase 1

Honeydew Sounds provides two in-app sound catalogue sources, auditioning, source-aware imports and compatibility analysis. It is intended to help find production audio such as drum hits, one-shots, loops, vocals, instruments and textures. It is not a marketplace or social network.

- **Freesound**: searches the Freesound API. The user supplies their own API key, stored in Android app-private data and sent only in an Authorization header. Preview copies can be auditioned without OAuth. Original file downloads use Freesound's OAuth2 download endpoint; the user must separately supply an already-issued OAuth access token. Honeydew never embeds a shared API key or OAuth client secret.
- **Openverse**: anonymous audio search is available without an account or API key. The API is rate-limited. Results display Openverse and the underlying source/provider name so the source of each sound is visible.
- **Catalogue filters**: Drums, Loops, Vocals, Instruments, FX and Textures. Only supported CC0, CC BY and CC BY-NC licences are accepted; ND, unknown and malformed licences are excluded. Attribution and non-commercial conditions are preserved.
- **Preview and import**: downloads and decoding run away from the audio callback. Audio imports into the existing My Samples folder; a sidecar records title, creator, provider, original source, licence and any detected tempo/key.
- **Tempo/key analysis and matching**: worker analysis estimates steady BPM from the onset envelope and key from the existing chroma/key detector. Each result is automatically compared with the open song's tempo and key root. Tempo compatibility considers half/double-time relationships; key compatibility checks the tonic and, for standard major/natural-minor scales, the mode. Uncertain key detections are shown as possible. This is a compatibility hint, not automatic time-stretching or transposition.
- **Local library**: Browse installed sounds opens the existing sample picker for user samples, recordings and bundled content.

## Original file and credentials

Freesound search uses the API key as a Token authorization value. That key does not authorize original file downloads. The Freesound original download endpoint requires an OAuth2 bearer access token. The user pastes an already-issued token into the Freesound connection panel; both credentials are saved independently in app-private storage. The bearer token is sent only to the Freesound API redirect endpoint. Honeydew validates the returned HTTPS Freesound download host, then downloads the audio without forwarding the bearer token to the CDN. Preview downloads are capped at 32 MiB; original/source downloads are capped at 256 MiB during transfer.

## Deliberate scope

- No persistent offline catalogue/search cache.
- No built-in Freesound OAuth browser/consent flow yet; access tokens are supplied by the user.
- Online search is enabled for Android/native builds, not web/iOS.
- Openverse indexes content from multiple sources, so its underlying source label is shown on each result. Availability, rate limits and sound quality vary by source and licence.
- The importer accepts WAV, AIFF/AIFF-C PCM, FLAC, OGG and MP3. Unsupported source encodings are rejected rather than silently converted.

## Architecture

- `src/content/sounds.rs`: provider-neutral categories, licences, attribution and metadata validation.
- `src/content/freesound.rs`: Freesound search adapter and preview metadata.
- `src/content/openverse.rs`: anonymous Openverse search adapter and source metadata.
- `src/settings.rs`: separate private local API-key and OAuth-token storage.
- `src/update.rs` and `src/android.rs`: HTTPS network transport; original-download bearer token is not forwarded to the CDN.
- `src/ui/views/honeydew_sounds.rs`: provider switcher, catalogue UI, asynchronous fetch/decode, audition and compatibility display.
- `src/project_files/samples.rs`: source/attribution sidecar and import into My Samples.
- `crates/audio/src/analysis/tempo.rs`: offline onset-envelope tempo estimate.
- `crates/audio/src/analysis/key.rs`: existing chroma/key estimate.

## Validation

Unit tests cover provider URL building, accepted/rejected licences, untrusted metadata, tempo detection on known click tempos, half/double-time matching, project-key matching, AIFF decoding, invalid download URLs and size-limit validation. The Android native CI job must pass before treating this integration as device-build verified.
