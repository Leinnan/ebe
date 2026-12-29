//! An Android app: `Name.apk`, made with the tools of the Android SDK and a Java kit, the
//! way Gradle's plugin makes one and without Gradle:
//!
//! - `AndroidManifest.xml`, written from `[metadata]` (or the project's own, `manifest` in
//!   `[metadata.android]`), and the icon at the sizes launchers ask for, compiled by `aapt2`;
//! - `classes.dex`: the Java sources of the packages (`java` in their `[native.android]`:
//!   SDL's activity), compiled by `javac` and `d8`, and kept until they change;
//! - `lib/arm64-v8a/libmain.so`: the program, which was linked as a library;
//! - `assets/`: the resources of `[metadata]`;
//!
//! zipped, aligned by `zipalign` and signed by `apksigner` with the debug key every Android
//! tool shares (`~/.android/debug.keystore`), which is what a phone in developer mode and
//! an emulator ask for.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::app::icon::Icon;
use crate::bundle::{Phone, file_name, fresh, tree_files, write, xml, zip_files};
use crate::metadata::{Metadata, Orientation};

/// The launcher icon's side in each density's directory.
pub(crate) const MIPMAPS: [(&str, u32); 5] =
    [("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)];

/// The API level apps are made for when `target_sdk` does not say.
pub const TARGET_SDK: u32 = 36;

/// The name the program has in the app, whatever it is called: the one the activity loads.
const LIBRARY: &str = "lib/arm64-v8a/libmain.so";

/// What Android does not start the activity anew for: the program sees these changes as
/// events, where a new activity would be a second `main` in one process.
const CONFIG_CHANGES: &str = "layoutDirection|locale|fontScale|orientation|uiMode|screenLayout|screenSize|\
                              smallestScreenSize|keyboard|keyboardHidden|navigation|density";

/// The oldest Android the app runs on, as an API level.
fn min_sdk(meta: &Metadata, phone: &Phone) -> u32 {
    meta.android.min_sdk.or_else(|| phone.minimum.parse().ok()).unwrap_or(28)
}

/// The manifest of the app of the program, from what `[metadata]` says. `for_gradle` leaves
/// out what a Gradle project says in its build script, and Gradle will not have said twice:
/// the app's identifier, its version and the systems it is for.
pub fn manifest(meta: &Metadata, phone: &Phone, icon: bool, for_gradle: bool) -> String {
    let activity = phone.activity.as_deref().unwrap_or_default();
    let label = xml(&meta.name);
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"\n",
    );
    if !for_gradle {
        out.push_str(&format!(
            "    package=\"{id}\"\n\
             \x20   android:versionCode=\"{code}\"\n\
             \x20   android:versionName=\"{version}\"\n",
            id = xml(&meta.id),
            code = meta.version_code(),
            version = xml(&meta.version),
        ));
    }
    out.push_str("    android:installLocation=\"auto\">\n");
    if !for_gradle {
        out.push_str(&format!(
            "    <uses-sdk android:minSdkVersion=\"{min}\" android:targetSdkVersion=\"{target}\" />\n",
            min = min_sdk(meta, phone),
            target = meta.android.target_sdk.unwrap_or(TARGET_SDK),
        ));
    }
    out.push_str("    <uses-feature android:glEsVersion=\"0x00020000\" />\n");
    // what a game takes when it is there and does without when it is not
    for feature in ["touchscreen", "bluetooth", "gamepad", "usb.host", "type.pc"] {
        out.push_str(&format!(
            "    <uses-feature android:name=\"android.hardware.{feature}\" android:required=\"false\" />\n"
        ));
    }
    for permission in &meta.android.permissions {
        out.push_str(&format!("    <uses-permission android:name=\"{}\" />\n", xml(permission)));
    }
    out.push_str(&format!("    <application android:label=\"{label}\"\n"));
    if icon {
        out.push_str("        android:icon=\"@mipmap/ic_launcher\"\n");
    }
    out.push_str(
        "        android:allowBackup=\"true\"\n\
         \x20       android:theme=\"@android:style/Theme.NoTitleBar.Fullscreen\"\n\
         \x20       android:hardwareAccelerated=\"true\"\n",
    );
    if !for_gradle {
        // Gradle says it as `useLegacyPackaging`
        out.push_str("        android:extractNativeLibs=\"true\"\n");
    }
    out.push_str("        android:hasCode=\"true\">\n");
    if meta.android.profileable {
        out.push_str("        <profileable android:shell=\"true\" />\n");
    }
    for (name, value) in &meta.android.meta_data {
        out.push_str(&format!(
            "        <meta-data android:name=\"{}\" android:value=\"{}\" />\n",
            xml(name),
            xml(value)
        ));
    }
    out.push_str(&format!(
        "        <activity android:name=\"{activity}\"\n\
         \x20           android:label=\"{label}\"\n\
         \x20           android:alwaysRetainTaskState=\"true\"\n\
         \x20           android:launchMode=\"singleInstance\"\n\
         \x20           android:configChanges=\"{CONFIG_CHANGES}\"\n\
         \x20           android:screenOrientation=\"{orientation}\"\n\
         \x20           android:preferMinimalPostProcessing=\"true\"\n\
         \x20           android:exported=\"true\">\n\
         \x20           <intent-filter>\n\
         \x20               <action android:name=\"android.intent.action.MAIN\" />\n\
         \x20               <category android:name=\"android.intent.category.LAUNCHER\" />\n\
         \x20           </intent-filter>\n\
         \x20       </activity>\n\
         \x20   </application>\n\
         </manifest>\n",
        activity = xml(activity),
        orientation = Orientation::android_name(&meta.orientations),
    ));
    out
}

/// What a tool wrote, when it ran and succeeded.
fn run(command: &mut Command, what: &str) -> Result<String, String> {
    let out = command.output().map_err(|e| format!("cannot run {what}: {e}"))?;
    if !out.status.success() {
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return Err(format!("{what} failed: {}", said.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The tools an app's package is made with.
struct Tools {
    build_tools: PathBuf,
    platform_jar: PathBuf,
    java_home: PathBuf,
}

impl Tools {
    fn of(phone: &Phone) -> Result<Tools, String> {
        let missing = |what: &str, how: &str| {
            format!("an Android app is made with {what}, which was not found: {how}")
        };
        Ok(Tools {
            build_tools: phone.build_tools.clone().ok_or_else(|| {
                missing("the build tools of the Android SDK (`aapt2`, `d8`, `zipalign`, `apksigner`)", "install \"Android SDK Build-Tools\" with Android Studio's SDK manager, or set ANDROID_HOME")
            })?,
            platform_jar: phone.platform_jar.clone().ok_or_else(|| {
                missing("a platform of the Android SDK (`platforms/android-36/android.jar`)", "install \"Android SDK Platform\" with Android Studio's SDK manager")
            })?,
            java_home: phone.java_home.clone().ok_or_else(|| {
                missing("a Java development kit (`javac`)", "install one and set JAVA_HOME, or install Android Studio, which has one")
            })?,
        })
    }

    fn tool(&self, name: &str) -> Command {
        Command::new(self.build_tools.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_string()
        }))
    }

    fn java(&self, name: &str) -> Command {
        Command::new(self.java_home.join("bin").join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_string()
        }))
    }

    /// A tool of the SDK that is a Java program, such as `d8`.
    fn jar(&self, jar: &str) -> Command {
        let mut command = self.java("java");
        command.arg("-cp").arg(self.build_tools.join("lib").join(jar));
        command
    }
}

/// The Java sources named: files, and every `.java` file of a directory.
fn java_sources(named: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for path in named {
        if path.is_dir() {
            let mut files = Vec::new();
            tree_files(path, "", &mut files)?;
            out.extend(
                files
                    .into_iter()
                    .map(|(_, file)| file)
                    .filter(|file| file.extension().is_some_and(|e| e == "java")),
            );
        } else if path.is_file() {
            out.push(path.clone());
        } else {
            return Err(format!("the Java source `{}` does not exist", path.display()));
        }
    }
    Ok(out)
}

/// `classes.dex` of the Java sources: compiled when they, or what compiles them, changed
/// since the last time.
fn dex(tools: &Tools, phone: &Phone, min_sdk: u32, cache: &Path) -> Result<PathBuf, String> {
    let sources = java_sources(&phone.java)?;
    if sources.is_empty() {
        return Err(format!(
            "the activity `{}` has no Java sources: `java` in `[native.android]` names them",
            phone.activity.as_deref().unwrap_or_default()
        ));
    }
    let mut hasher = blake3::Hasher::new();
    for part in
        [tools.build_tools.as_os_str(), tools.platform_jar.as_os_str(), tools.java_home.as_os_str()]
    {
        hasher.update(part.as_encoded_bytes());
        hasher.update(&[0]);
    }
    hasher.update(&min_sdk.to_le_bytes());
    hasher.update(&[phone.debuggable as u8]);
    for source in &sources {
        hasher.update(source.as_os_str().as_encoded_bytes());
        hasher.update(&[0]);
        hasher.update(&std::fs::read(source).map_err(|e| format!("{}: {e}", source.display()))?);
    }
    let dir = cache.join(format!("android-dex-{}", &hasher.finalize().to_hex()[..24]));
    let made = dir.join("classes.dex");
    if made.is_file() {
        return Ok(made);
    }
    let work = dir.with_extension(format!("{}.tmp", std::process::id()));
    fresh(&work)?;
    let classes = work.join("classes");
    std::fs::create_dir_all(&classes).map_err(|e| format!("{}: {e}", classes.display()))?;
    // the file of arguments keeps a long list of sources off the command line
    let listed: String = sources
        .iter()
        .map(|s| format!("\"{}\"\n", s.to_string_lossy().replace('\\', "/")))
        .collect();
    write(&work.join("sources.txt"), listed.as_bytes())?;
    run(
        tools
            .java("javac")
            .args([
                "-source",
                "11",
                "-target",
                "11",
                "-Xlint:-options",
                "-nowarn",
                "-encoding",
                "UTF-8",
                "-proc:none",
            ])
            .arg("-classpath")
            .arg(&tools.platform_jar)
            .arg("-d")
            .arg(&classes)
            .arg(format!("@{}", work.join("sources.txt").display())),
        "javac",
    )?;
    let mut compiled = Vec::new();
    tree_files(&classes, "", &mut compiled)?;
    let listed: String = compiled.iter().map(|(_, file)| format!("{}\n", file.display())).collect();
    write(&work.join("classes.txt"), listed.as_bytes())?;
    run(
        tools
            .jar("d8.jar")
            .arg("com.android.tools.r8.D8")
            .arg(if phone.debuggable { "--debug" } else { "--release" })
            .arg("--lib")
            .arg(&tools.platform_jar)
            .args(["--min-api", &min_sdk.to_string()])
            .arg("--output")
            .arg(&work)
            .arg(format!("@{}", work.join("classes.txt").display())),
        "d8 (of the Android SDK's build tools)",
    )?;
    let _ = std::fs::remove_dir_all(&classes);
    if std::fs::rename(&work, &dir).is_err() {
        // another build made it meanwhile
        let _ = std::fs::remove_dir_all(&work);
    }
    if made.is_file() {
        Ok(made)
    } else {
        Err(format!("d8 wrote no `classes.dex` in {}", dir.display()))
    }
}

/// The key apps are signed with while they are developed: the one the Android tools share,
/// made as they make it when it is not there.
fn debug_keystore(tools: &Tools) -> Result<PathBuf, String> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .ok_or("no home directory for the debug key")?;
    let store = PathBuf::from(home).join(".android").join("debug.keystore");
    if store.is_file() {
        return Ok(store);
    }
    if let Some(parent) = store.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    run(
        tools
            .java("keytool")
            .args(["-genkeypair", "-keystore"])
            .arg(&store)
            .args(["-storepass", "android", "-keypass", "android", "-alias", "androiddebugkey"])
            .args(["-keyalg", "RSA", "-keysize", "2048", "-validity", "10950"])
            .args(["-dname", "CN=Android Debug,O=Android,C=US"]),
        "keytool",
    )?;
    Ok(store)
}

/// Make the app of the program `name` at `exe` under `into`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn android_apk(
    root: &Path,
    name: &str,
    exe: &Path,
    meta: &Metadata,
    icon: Option<&mut Icon>,
    phone: &Phone,
    into: &Path,
    notes: &mut Vec<String>,
) -> Result<PathBuf, String> {
    let tools = Tools::of(phone)?;
    let min_sdk = min_sdk(meta, phone);
    let target_sdk = meta.android.target_sdk.unwrap_or(TARGET_SDK);
    if !phone.gradle.is_empty() {
        let mut parts = phone.gradle.dependencies.clone();
        if parts.is_empty() {
            parts.push("Java sources".to_string());
        }
        notes.push(format!(
            "`{name}` is made without what only Gradle builds ({}): `ebe bundle --target android --export-project` writes the \
             project whose app has it",
            parts.join(", ")
        ));
    }
    let cache = root.join(".ebe").join("build").join("app");
    let work = cache.join(format!("android-{name}"));
    fresh(&work)?;

    // the manifest and the icon, compiled into the form the system reads
    let has_icon = icon.is_some();
    let manifest_file = match &meta.android.manifest {
        Some(own) => own.clone(),
        None => {
            let file = work.join("AndroidManifest.xml");
            write(&file, manifest(meta, phone, has_icon, false).as_bytes())?;
            file
        }
    };
    let linked = work.join("linked");
    std::fs::create_dir_all(&linked).map_err(|e| format!("{}: {e}", linked.display()))?;
    let mut link = tools.tool("aapt2");
    link.arg("link").arg("--output-to-dir").arg("-o").arg(&linked);
    link.arg("-I").arg(&tools.platform_jar).arg("--manifest").arg(&manifest_file);
    link.args([
        "--min-sdk-version",
        &min_sdk.to_string(),
        "--target-sdk-version",
        &target_sdk.to_string(),
    ]);
    link.args([
        "--version-code",
        &meta.version_code().to_string(),
        "--version-name",
        &meta.version,
    ]);
    if phone.debuggable {
        link.arg("--debug-mode");
    }
    if let Some(icon) = icon {
        let res = work.join("res");
        for (density, side) in MIPMAPS {
            write(
                &res.join(format!("mipmap-{density}")).join("ic_launcher.png"),
                &icon.exactly(side)?,
            )?;
        }
        // aapt2 writing into a directory makes only the directory itself on Windows (it looks
        // for `\\` in names that have `/`), so the folders the icon goes in are made for it
        for (density, _) in MIPMAPS {
            let folder = linked.join("res").join(format!("mipmap-{density}-v4"));
            std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let compiled = work.join("res.zip");
        run(
            tools.tool("aapt2").arg("compile").arg("--dir").arg(&res).arg("-o").arg(&compiled),
            "aapt2 compile",
        )?;
        link.arg(&compiled);
    }
    run(&mut link, "aapt2 link")?;

    // everything the package holds, by the name it has there
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    tree_files(&linked, "", &mut files)?;
    files.push(("classes.dex".to_string(), dex(&tools, phone, min_sdk, &cache)?));
    files.push((LIBRARY.to_string(), exe.to_path_buf()));
    for resource in &meta.resources {
        let from = root.join(resource);
        let own = from
            .file_name()
            .ok_or_else(|| format!("the resource `{}` has no name", resource.display()))?;
        let inner = format!("assets/{}", own.to_string_lossy());
        if from.is_dir() {
            tree_files(&from, &inner, &mut files)?;
        } else {
            files.push((inner, from));
        }
    }
    let unsigned = work.join("unsigned.apk");
    write(&unsigned, &zip_files(&files, stored).map_err(|e| format!("the app of `{name}`: {e}"))?)?;
    let aligned = work.join("aligned.apk");
    run(
        tools.tool("zipalign").args(["-P", "16", "-f", "4"]).arg(&unsigned).arg(&aligned),
        "zipalign",
    )?;
    let apk = into.join(format!("{}.apk", file_name(&meta.name)));
    let _ = std::fs::remove_file(&apk);
    let store = debug_keystore(&tools)?;
    run(
        tools
            .jar("apksigner.jar")
            .arg("com.android.apksigner.ApkSignerTool")
            .arg("sign")
            .arg("--ks")
            .arg(&store)
            .args([
                "--ks-pass",
                "pass:android",
                "--key-pass",
                "pass:android",
                "--ks-key-alias",
                "androiddebugkey",
            ])
            .arg("--out")
            .arg(&apk)
            .arg(&aligned),
        "apksigner",
    )?;
    // what `apksigner` leaves beside the package is of no use to an install
    let _ = std::fs::remove_file(apk.with_extension("apk.idsig"));
    let _ = std::fs::remove_file(&unsigned);
    let _ = std::fs::remove_file(&aligned);
    notes.push(format!(
        "{} is signed with the debug key ({}): it installs on a phone in developer mode and on an emulator",
        apk.file_name().unwrap_or_default().to_string_lossy(),
        store.display()
    ));
    Ok(apk)
}

/// Whether a file goes into the package without compression. The system maps the resource
/// table from the package, which it can only as it is. A game reads a pak or another zip
/// archive in ranges, and a range of a compressed asset is inflated from the file's start.
fn stored(name: &str) -> bool {
    name == "resources.arsc" || name.ends_with(".pak") || name.ends_with(".zip")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_that_a_game_reads_in_ranges_are_stored() {
        assert!(stored("assets/level.pak"));
        assert!(stored("assets/levels/one.zip"));
        assert!(stored("resources.arsc"));
        assert!(!stored("assets/level.ron"));
        assert!(!stored("classes.dex"));
    }
    use crate::metadata::Subsystem;

    fn meta() -> Metadata {
        Metadata {
            name: "Rock & Roll".into(),
            id: "dev.example.rock".into(),
            version: "1.2.3".into(),
            description: None,
            copyright: None,
            organization: None,
            icon: None,
            categories: Vec::new(),
            resources: Vec::new(),
            windows_subsystem: Subsystem::Gui,
            orientations: Vec::new(),
            ios: Default::default(),
            android: Default::default(),
        }
    }

    #[test]
    fn the_manifest_says_what_metadata_does() {
        let phone = Phone {
            minimum: "28".into(),
            activity: Some("org.ebe.app.EbeActivity".into()),
            ..Phone::default()
        };
        let text = manifest(&meta(), &phone, false, false);
        for expected in [
            "package=\"dev.example.rock\"",
            "android:versionCode=\"10203\"",
            "android:versionName=\"1.2.3\"",
            "<uses-sdk android:minSdkVersion=\"28\" android:targetSdkVersion=\"36\" />",
            "<application android:label=\"Rock &amp; Roll\"",
            "<activity android:name=\"org.ebe.app.EbeActivity\"",
            "android:screenOrientation=\"fullUser\"",
        ] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
        assert!(
            !text.contains("android:icon")
                && !text.contains("uses-permission")
                && !text.contains("profileable"),
            "{text}"
        );
    }

    #[test]
    fn a_manifest_for_gradle_leaves_to_the_build_script_what_it_says() {
        let phone = Phone {
            minimum: "28".into(),
            activity: Some("org.ebe.app.EbeActivity".into()),
            ..Phone::default()
        };
        let text = manifest(&meta(), &phone, true, true);
        for left_out in [
            "package=",
            "android:versionCode",
            "android:versionName",
            "<uses-sdk",
            "extractNativeLibs",
        ] {
            assert!(!text.contains(left_out), "{left_out} in {text}");
        }
        assert!(
            text.contains("<activity android:name=\"org.ebe.app.EbeActivity\"")
                && text.contains("android:icon"),
            "{text}"
        );
    }

    #[test]
    fn what_metadata_says_for_android_reaches_the_manifest() {
        let mut meta = meta();
        meta.orientations = vec![Orientation::Landscape];
        meta.android.min_sdk = Some(30);
        meta.android.target_sdk = Some(35);
        meta.android.version_code = Some(7);
        meta.android.permissions = vec!["android.permission.INTERNET".into()];
        meta.android
            .meta_data
            .insert("com.example.ads.APPLICATION_ID".into(), "ca-app~\"1\"".into());
        meta.android.profileable = true;
        let phone =
            Phone { minimum: "28".into(), activity: Some("a.B".into()), ..Phone::default() };
        let text = manifest(&meta, &phone, true, false);
        for expected in [
            "android:hasCode=\"true\">\n        <profileable android:shell=\"true\" />\n        <meta-data",
            "        <meta-data android:name=\"com.example.ads.APPLICATION_ID\" android:value=\"ca-app~&quot;1&quot;\" />\n        <activity",
            "android:versionCode=\"7\"",
            "<uses-sdk android:minSdkVersion=\"30\" android:targetSdkVersion=\"35\" />",
            "<uses-permission android:name=\"android.permission.INTERNET\" />",
            "android:icon=\"@mipmap/ic_launcher\"",
            "android:screenOrientation=\"userLandscape\"",
        ] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
    }

    #[test]
    fn missing_tools_are_named() {
        let error = Tools::of(&Phone::default()).err().unwrap();
        assert!(error.contains("build tools of the Android SDK"), "{error}");
    }
}
