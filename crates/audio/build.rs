use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn run(command: &mut Command, description: &str) {
    let status = command.status().unwrap_or_else(|error| {
        panic!("could not start {description}: {error}");
    });
    if !status.success() {
        panic!("{description} failed with {status}");
    }
}

fn find_library(root: &Path, name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_library(&path, name) {
                return Some(found);
            }
        } else if path
            .file_name()
            .and_then(|file| file.to_str())
            .is_some_and(|file| file == format!("lib{name}.a") || file == format!("{name}.lib"))
        {
            return Some(path);
        }
    }
    None
}

fn native_target(target: &str) -> bool {
    target.contains("linux-gnu") || target.contains("android")
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_radiant_native)");
    println!("cargo:rustc-check-cfg=cfg(has_radiant_ui)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../vendor/radiant-adapter/CMakeLists.txt");
    println!("cargo:rerun-if-changed=../../vendor/radiant-adapter/bridge.cpp");
    println!("cargo:rerun-if-changed=../../vendor/radiant-adapter/juce_editor_bridge.cpp");
    println!("cargo:rerun-if-changed=../../vendor/radiant-engine/CMakeLists.txt");

    let target = env::var("TARGET").expect("Cargo did not provide TARGET");
    if !native_target(&target) {
        return;
    }

    let manifest =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("missing CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let adapter = root.join("vendor/radiant-adapter");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing OUT_DIR"));
    let build = out.join("radiant-cmake-build");
    fs::create_dir_all(&build).expect("could not create Radiant CMake build directory");

    let mut configure = Command::new("cmake");
    configure
        .arg("-S")
        .arg(&adapter)
        .arg("-B")
        .arg(&build)
        .arg("-DLYNX_BUILD_APP=OFF")
        .arg("-DCMAKE_BUILD_TYPE=Release")
        .arg("-DCMAKE_POSITION_INDEPENDENT_CODE=ON")
        .arg("-DCMAKE_CXX_STANDARD=20")
        .arg("-DRADIANT_BUILD_ANDROID_JNI=OFF");

    if target.contains("android") {
        let ndk = env::var_os("ANDROID_NDK_HOME")
            .or_else(|| env::var_os("ANDROID_NDK_ROOT"))
            .or_else(|| env::var_os("NDK_HOME"))
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("ANDROID_HOME")
                    .map(|home| PathBuf::from(home).join("ndk/28.0.13004108"))
            })
            .expect(
                "Android Radiant DSP build requires ANDROID_NDK_HOME \
                 (or ANDROID_HOME/ndk/28.0.13004108)",
            );
        let toolchain = ndk.join("build/cmake/android.toolchain.cmake");
        if !toolchain.is_file() {
            panic!(
                "Android NDK CMake toolchain not found at {}",
                toolchain.display()
            );
        }
        let abi = if target.starts_with("aarch64-") {
            "arm64-v8a"
        } else if target.starts_with("armv7-") {
            "armeabi-v7a"
        } else if target.starts_with("x86_64-") {
            "x86_64"
        } else if target.starts_with("i686-") {
            "x86"
        } else {
            panic!("unsupported Android ABI for Radiant DSP: {target}");
        };
        configure
            .arg("-DCMAKE_POLICY_VERSION_MINIMUM=3.5")
            .arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", toolchain.display()))
            .arg(format!("-DANDROID_ABI={abi}"))
            .arg("-DANDROID_PLATFORM=android-26")
            .arg("-DANDROID_STL=c++_shared");
    }

    run(&mut configure, "Radiant DSP CMake configure");

    if target.contains("android") {
        // JUCE's JNI_OnLoad lives in a static JUCE module. Rust's cdylib export map
        // hides/discards that unreferenced entry point, so give it an internal name
        // and forward the one ART expects from the Rust cdylib (src/android.rs).
        let juce_threads =
            build.join("_deps/juce-src/modules/juce_core/native/juce_Threads_android.cpp");
        let source = fs::read_to_string(&juce_threads).unwrap_or_else(|error| {
            panic!(
                "could not read JUCE Android JNI bootstrap at {}: {error}",
                juce_threads.display()
            );
        });
        let original = "extern \"C\" jint JNIEXPORT JNI_OnLoad (JavaVM* vm, void*)";
        let renamed = "extern \"C\" jint JNIEXPORT honeydew_juce_JNI_OnLoad (JavaVM* vm, void*)";
        let patched = if source.matches(original).count() == 1 {
            source.replacen(original, renamed, 1)
        } else if source.contains(renamed) {
            source.clone()
        } else {
            panic!(
                "JUCE Android JNI_OnLoad definition was not found exactly once in {}",
                juce_threads.display()
            );
        };
        if patched != source {
            fs::write(&juce_threads, patched).unwrap_or_else(|error| {
                panic!(
                    "could not patch JUCE Android JNI bootstrap at {}: {error}",
                    juce_threads.display()
                );
            });
        }
        println!(
            "cargo:warning=JUCE JNI bootstrap is forwarded through Honeydew's exported JNI_OnLoad"
        );
    }

    let jobs = env::var("CARGO_BUILD_JOBS").unwrap_or_else(|_| "4".to_owned());
    let mut compile = Command::new("cmake");
    compile
        .arg("--build")
        .arg(&build)
        .arg("--config")
        .arg("Release")
        .arg("--target")
        .arg("honeydew_radiant_bridge")
        .arg("--parallel")
        .arg(jobs);
    run(&mut compile, "Radiant DSP native build");

    // The CMake bridge links the upstream core. These are its PUBLIC static dependencies.
    // Static archive order matters: the editor app and JUCE modules reference the
    // DSP core, so those archives must precede the core in the final link.
    let mut libraries = vec!["honeydew_radiant_bridge"];
    if target.contains("android") {
        libraries.extend([
            "radiant_app",
            "juce_audio_utils",
            "juce_audio_devices",
            // JUCE's Android audio-device module references Oboe, which its
            // CMake target links transitively. This build script performs the
            // final Rust cdylib link manually, so include Oboe explicitly.
            "oboe",
            "juce_audio_processors",
            "juce_audio_formats",
            "juce_audio_basics",
            "juce_dsp",
            "juce_opengl",
            "juce_gui_extra",
            "juce_gui_basics",
            "juce_graphics",
            "juce_events",
            "juce_data_structures",
            "juce_core",
            "juce_cryptography",
            "juce_osc",
            "juce_video",
        ]);
    }
    libraries.extend([
        "lynx_core",
        "pocketpy",
        "monocypher",
        "lame_encoder",
        "wavpack_decoder",
        "vorbis_decoder",
    ]);
    let mut linked = std::collections::HashSet::new();
    for library in libraries {
        if !linked.insert(library) {
            continue;
        }
        let path = find_library(&build, library);
        if let Some(path) = path {
            let directory = path
                .parent()
                .expect("static library has no parent directory");
            println!("cargo:rustc-link-search=native={}", directory.display());
            println!("cargo:rustc-link-lib=static={library}");
        } else if !library.starts_with("juce_") {
            panic!("CMake built Radiant but did not produce the static library {library}");
        }
    }

    if target.contains("android") {
        println!("cargo:rustc-cfg=has_radiant_ui");
        println!("cargo:rustc-link-lib=dylib=c++_shared");
        println!("cargo:rustc-link-lib=dylib=log");
        // Oboe's Android CMake target declares OpenSLES as a private dependency.
        println!("cargo:rustc-link-lib=dylib=OpenSLES");
        println!("cargo:rustc-link-lib=dylib=android");
        println!("cargo:rustc-link-lib=dylib=EGL");
        println!("cargo:rustc-link-lib=dylib=GLESv3");
        println!("cargo:rustc-link-lib=dylib=atomic");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
        println!("cargo:rustc-link-lib=dylib=pthread");
        println!("cargo:rustc-link-lib=dylib=dl");
        println!("cargo:rustc-link-lib=dylib=m");
    }

    println!("cargo:rustc-cfg=has_radiant_native");
}
