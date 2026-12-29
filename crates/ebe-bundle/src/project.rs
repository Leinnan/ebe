//! `ebe bundle --export-project`: a project of Xcode or of Gradle around the programs, for
//! what those tools do and `ebe` does not: signing with an account at Apple, archives for
//! the App Store, app bundles for Google Play, their debuggers and profilers.
//!
//! Such a project compiles nothing of the program. It holds what its tool makes itself (the
//! app's `Info.plist` or manifest, its icon, its settings, Android's Java sources) and a
//! build step that runs `ebe bundle --project-parts <dir>`, which builds the program and
//! lays down the parts only `ebe` has: the program and its resources. So the program an
//! exported project packs is the one `ebe build` makes, linked by the same step.
//!
//! Everything in the project comes from `ebe.toml`, and the project is written anew by each
//! export: what should last is said in `[metadata]`.

use std::path::{Path, PathBuf};

use crate::app::icon::Icon;
use crate::bundle::{Phone, copy_file, copy_resources, copy_tree, write};
use crate::metadata::{DeviceFamily, Metadata, MetadataSource, MetadataTarget};
use crate::plist::Plist;

/// The version of the Android Gradle plugin an exported project asks for, and the Gradle
/// that goes with it: a pair that builds with the Java 25 of today's Android Studio (older
/// Gradles do not run on it, and newer ones than 9.5 turn this plugin away).
pub const ANDROID_PLUGIN: &str = "8.13.0";
pub const GRADLE: &str = "9.2.0";

/// What an export made.
#[derive(Debug, Default)]
pub struct Exported {
    /// What to open: the Xcode project, or the Gradle project's directory.
    pub project: PathBuf,
    /// Things worth telling the user.
    pub notes: Vec<String>,
}

/// The path from the directory `from` to `to`: relative when `to` is `from`, below it or
/// above it, or beside it under a directory the two plainly share (a project and the
/// packages of its repository); in full otherwise. Both are taken as they really are, past
/// any links, so that climbing with `..` arrives where it should for every tool.
fn relative(from: &Path, to: &Path) -> String {
    let real = |path: &Path| {
        // what does not exist yet is real from its first directory that does
        let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
        let mut at = path;
        loop {
            // without Windows' `\\?\` prefix, which the tools that read these paths trip on
            if let Ok(found) = dunce::canonicalize(at) {
                return missing.iter().rev().fold(found, |path, name| path.join(name));
            }
            match (at.parent(), at.file_name()) {
                (Some(parent), Some(name)) => {
                    missing.push(name);
                    at = parent;
                }
                _ => return path.to_path_buf(),
            }
        }
    };
    let (from, to) = (real(from), real(to));
    let text = |path: &Path| path.to_string_lossy().replace('\\', "/");
    if let Ok(below) = to.strip_prefix(&from) {
        return if below.as_os_str().is_empty() { ".".to_string() } else { text(below) };
    }
    let mut up = Vec::new();
    let mut at = from.as_path();
    while let Some(parent) = at.parent() {
        up.push("..");
        if let Ok(below) = to.strip_prefix(parent) {
            // above `from`, or beside it under more than the top of the file system:
            // two places with next to nothing in common are named in full
            let shared = parent
                .components()
                .filter(|part| matches!(part, std::path::Component::Normal(_)))
                .count();
            if !below.as_os_str().is_empty() && shared < 3 {
                break;
            }
            let mut path = up.join("/");
            if !below.as_os_str().is_empty() {
                path.push('/');
                path.push_str(&text(below));
            }
            return path;
        }
        at = parent;
    }
    text(&to)
}

/// The parts of an app only `ebe` makes, laid under `into` for an exported project's build
/// to pick up: for iOS the program and its resources as they lie in the app, which `into`
/// is; for Android `jniLibs/arm64-v8a/libmain.so` and `assets/`.
pub fn parts(
    root: &Path,
    manifest: &impl MetadataSource,
    outputs: &[(String, PathBuf)],
    target: MetadataTarget,
    phone: Option<&Phone>,
    into: &Path,
) -> Result<(), String> {
    let [(name, exe)] = outputs else {
        return Err("`--project-parts` lays out one program: name it with `--bin` or `--example`"
            .to_string());
    };
    let meta = crate::metadata::resolve(manifest, root, name, target);
    std::fs::create_dir_all(into).map_err(|e| format!("cannot make {}: {e}", into.display()))?;
    match target {
        MetadataTarget::Ios => {
            copy_file(exe, &into.join(crate::bundle::program_file(name)))?;
            // the frameworks the app carries are signed by the project's build, which
            // knows who signs the app
            if let Some(phone) = phone {
                crate::ios::carry_frameworks(phone, into, None)?;
            }
            copy_resources(root, &meta, into)
        }
        MetadataTarget::Android => {
            copy_file(exe, &into.join("jniLibs").join("arm64-v8a").join("libmain.so"))?;
            // what an earlier build put there may be gone from the project since
            let assets = into.join("assets");
            crate::bundle::fresh(&assets)?;
            for resource in &meta.resources {
                let from = root.join(resource);
                let own = from
                    .file_name()
                    .ok_or_else(|| format!("the resource `{}` has no name", resource.display()))?;
                copy_tree(&from, &assets.join(own))?;
            }
            Ok(())
        }
        _ => Err(
            "`--project-parts` is for the projects `--export-project` writes, for iOS and Android"
                .to_string(),
        ),
    }
}

/// A word of a shell script, quoted so that the shell leaves it as it is.
fn shell_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------------------------------
// Xcode

/// A value of a project file, quoted unless it is a plain word.
fn pbx(text: &str) -> String {
    let plain = !text.is_empty()
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/'));
    if plain {
        return text.to_string();
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The objects of a project file, each under an identifier of 24 hex digits made from a
/// count: the same project comes out of the same `ebe.toml`.
#[derive(Default)]
struct Objects {
    made: Vec<(String, String, String)>,
}

impl Objects {
    fn add(&mut self, note: &str, body: String) -> String {
        let id = format!("EBE0{:020X}", self.made.len() + 1);
        self.made.push((id.clone(), note.to_string(), body));
        id
    }
}

/// The settings of a build configuration, as the lines of its dictionary.
fn settings(entries: &[(&str, String)]) -> String {
    let mut sorted: Vec<&(&str, String)> = entries.iter().collect();
    sorted.sort_by_key(|(key, _)| *key);
    sorted.iter().map(|(key, value)| format!("\t\t\t\t{} = {};\n", pbx(key), pbx(value))).collect()
}

/// The `Info.plist` of a program in an Xcode project: the app's own, with what Xcode says
/// itself (what the app is built for, and as what) left to it.
fn xcode_plist(root: &Path, name: &str, meta: &Metadata, phone: &Phone) -> Result<Plist, String> {
    let mut list = crate::ios::info_plist(name, meta, phone);
    for file in &phone.plists {
        list.merge(crate::ios::read_plist(file)?);
    }
    if let Some(own) = &meta.ios.plist {
        list.merge(crate::ios::read_plist(&root.join(own))?);
    }
    if let Plist::Dict(entries) = &mut list {
        for key in ["CFBundleSupportedPlatforms", "MinimumOSVersion", "UIDeviceFamily"] {
            entries.remove(key);
        }
        entries.insert("CFBundleExecutable".to_string(), Plist::string("$(EXECUTABLE_NAME)"));
        entries.insert(
            "CFBundleIdentifier".to_string(),
            Plist::string("$(PRODUCT_BUNDLE_IDENTIFIER)"),
        );
    }
    Ok(list)
}

/// What tells `ebe` to build with the features an export was made with: nothing for the
/// defaults, else `--no-default-features` and `--features a,b`.
pub fn feature_arguments(features: &[String], no_default: bool) -> Vec<String> {
    let mut words = Vec::new();
    if no_default {
        words.push("--no-default-features".to_string());
    }
    if !features.is_empty() {
        words.push("--features".to_string());
        words.push(features.join(","));
    }
    words
}

/// The script of the build phase that has `ebe` make the program of `name` and put it,
/// with its resources, into the app Xcode is building.
fn xcode_script(name: &str, ebe: &Path, features: &[String]) -> String {
    let features: String = features.iter().map(|word| format!(" {}", shell_word(word))).collect();
    let (option, program) = crate::bundle::program_option(name);
    format!(
        "set -e\n\
         # the program and its resources come from ebe; Xcode adds the rest and signs\n\
         ebe=\"${{EBE:-{ebe}}}\"\n\
         [ -x \"$ebe\" ] || ebe=ebe\n\
         if [ \"$PLATFORM_NAME\" = iphonesimulator ]; then target=ios-sim; else target=ios; fi\n\
         if [ \"$CONFIGURATION\" = Release ]; then release=--release; else release=; fi\n\
         cd \"$EBE_PROJECT\"\n\
         \"$ebe\" bundle --target $target $release{features} {option} {name} --project-parts \"$TARGET_BUILD_DIR/$WRAPPER_NAME\"\n\
         # frameworks the app carries are signed as the app will be\n\
         for framework in \"$TARGET_BUILD_DIR/$WRAPPER_NAME\"/Frameworks/*.framework; do\n\
         \x20   [ -d \"$framework\" ] || continue\n\
         \x20   /usr/bin/codesign --force --sign \"${{EXPANDED_CODE_SIGN_IDENTITY:--}}\" --timestamp=none \"$framework\"\n\
         done\n",
        ebe = ebe.display(),
        name = shell_word(program),
    )
}

/// Write an Xcode project for the programs `names` under `into`: `<package>.xcodeproj`
/// with a target for each program, and each program's `Info.plist` and icon in a directory
/// of its name. `features` are the words that choose the features of the build
/// ([`feature_arguments`]): the project builds the program with them.
pub fn export_xcode(
    root: &Path,
    manifest: &impl MetadataSource,
    names: &[String],
    phone: &Phone,
    ebe: &Path,
    features: &[String],
    into: &Path,
) -> Result<Exported, String> {
    let mut out = Exported::default();
    let cache = root.join(".ebe").join("build").join("app");
    let mut objects = Objects::default();
    let mut group_children: Vec<String> = Vec::new();
    let mut products: Vec<String> = Vec::new();
    let mut targets: Vec<String> = Vec::new();
    let project_root = relative(into, root);
    let mut teamless = false;

    for program in names {
        let meta = crate::metadata::resolve(manifest, root, program, MetadataTarget::Ios);
        // a target, its directory and its program have the program's own name, an example's too
        let name = &crate::bundle::program_file(program).to_string();
        let list = xcode_plist(root, name, &meta, phone)?;
        write(&into.join(name).join("Info.plist"), list.to_xml().as_bytes())?;
        let mut shown: Vec<String> = Vec::new();
        shown.push(objects.add(
            "Info.plist",
            "{isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Info.plist; sourceTree = \"<group>\"; }".to_string(),
        ));

        // the icon as the asset catalog Xcode compiles
        let mut resources: Vec<String> = Vec::new();
        if let Some(path) = &meta.icon {
            let mut icon = Icon::open(path, &cache)?;
            let catalog = into.join(name).join("Assets.xcassets");
            write(
                &catalog.join("Contents.json"),
                b"{\"info\":{\"author\":\"xcode\",\"version\":1}}\n",
            )?;
            write(
                &catalog.join("AppIcon.appiconset").join("icon.png"),
                &icon.exactly(crate::ios::ICON_SIDE)?,
            )?;
            write(
                &catalog.join("AppIcon.appiconset").join("Contents.json"),
                b"{\"images\":[{\"filename\":\"icon.png\",\"idiom\":\"universal\",\"platform\":\"ios\",\"size\":\"1024x1024\"}],\
                  \"info\":{\"author\":\"xcode\",\"version\":1}}\n",
            )?;
            let reference = objects.add(
                "Assets.xcassets",
                "{isa = PBXFileReference; lastKnownFileType = folder.assetcatalog; path = Assets.xcassets; sourceTree = \"<group>\"; }".to_string(),
            );
            resources.push(objects.add(
                "Assets.xcassets in Resources",
                format!("{{isa = PBXBuildFile; fileRef = {reference}; }}"),
            ));
            shown.push(reference);
        }
        group_children.push(objects.add(
            name,
            format!(
                "{{isa = PBXGroup; children = ({}); path = {}; sourceTree = \"<group>\"; }}",
                shown.join(", "),
                pbx(name)
            ),
        ));

        let product = objects.add(
            &format!("{name}.app"),
            format!(
                "{{isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = {}; sourceTree = BUILT_PRODUCTS_DIR; }}",
                pbx(&format!("{name}.app"))
            ),
        );
        products.push(product.clone());
        let resources_phase = objects.add(
            "Resources",
            format!(
                "{{isa = PBXResourcesBuildPhase; buildActionMask = 2147483647; files = ({}); runOnlyForDeploymentPostprocessing = 0; }}",
                resources.join(", ")
            ),
        );
        let script_phase = objects.add(
            "Build with ebe",
            format!(
                "{{isa = PBXShellScriptBuildPhase; alwaysOutOfDate = 1; buildActionMask = 2147483647; files = (); inputPaths = (); \
                 name = \"Build with ebe\"; outputPaths = (); runOnlyForDeploymentPostprocessing = 0; shellPath = /bin/sh; \
                 shellScript = {}; }}",
                pbx(&xcode_script(program, ebe, features))
            ),
        );

        let families: &[DeviceFamily] = if meta.ios.device_family.is_empty() {
            &[DeviceFamily::Iphone, DeviceFamily::Ipad]
        } else {
            &meta.ios.device_family
        };
        let families: Vec<&str> = families
            .iter()
            .map(|family| match family {
                DeviceFamily::Iphone => "1",
                DeviceFamily::Ipad => "2",
            })
            .collect();
        let mut entries: Vec<(&str, String)> = vec![
            ("PRODUCT_NAME", name.clone()),
            ("PRODUCT_BUNDLE_IDENTIFIER", meta.id.clone()),
            ("MARKETING_VERSION", meta.version.clone()),
            ("CURRENT_PROJECT_VERSION", meta.version.clone()),
            ("INFOPLIST_FILE", format!("{name}/Info.plist")),
            ("GENERATE_INFOPLIST_FILE", "NO".to_string()),
            (
                "IPHONEOS_DEPLOYMENT_TARGET",
                meta.ios.min_os.clone().unwrap_or_else(|| phone.minimum.clone()),
            ),
            ("TARGETED_DEVICE_FAMILY", families.join(",")),
            ("CODE_SIGN_STYLE", "Automatic".to_string()),
            // the program is ebe's: the script reads and writes outside what a sandbox allows
            ("ENABLE_USER_SCRIPT_SANDBOXING", "NO".to_string()),
            // where the project is from Xcode's, or in full when the two are far apart
            (
                "EBE_PROJECT",
                if Path::new(&project_root).is_absolute() {
                    project_root.clone()
                } else {
                    format!("$(SRCROOT)/{project_root}")
                },
            ),
        ];
        if !resources.is_empty() {
            entries.push(("ASSETCATALOG_COMPILER_APPICON_NAME", "AppIcon".to_string()));
        }
        match &meta.ios.team {
            Some(team) => entries.push(("DEVELOPMENT_TEAM", team.clone())),
            None => teamless = true,
        }
        if let Some(file) = &meta.ios.entitlements {
            entries.push(("CODE_SIGN_ENTITLEMENTS", relative(into, &root.join(file))));
        }
        let configurations: Vec<String> = ["Debug", "Release"]
            .iter()
            .map(|kind| {
                objects.add(kind, format!("{{isa = XCBuildConfiguration; buildSettings = {{\n{}\t\t\t}}; name = {kind}; }}", settings(&entries)))
            })
            .collect();
        let list = objects.add(
            &format!("Build configuration list for PBXNativeTarget \"{name}\""),
            format!(
                "{{isa = XCConfigurationList; buildConfigurations = ({}); defaultConfigurationIsVisible = 0; defaultConfigurationName = Release; }}",
                configurations.join(", ")
            ),
        );
        targets.push(objects.add(
            name,
            format!(
                "{{isa = PBXNativeTarget; buildConfigurationList = {list}; buildPhases = ({resources_phase}, {script_phase}); \
                 buildRules = (); dependencies = (); name = {quoted}; productName = {quoted}; productReference = {product}; \
                 productType = \"com.apple.product-type.application\"; }}",
                quoted = pbx(name)
            ),
        ));
    }

    let products_group = objects.add(
        "Products",
        format!(
            "{{isa = PBXGroup; children = ({}); name = Products; sourceTree = \"<group>\"; }}",
            products.join(", ")
        ),
    );
    group_children.push(products_group.clone());
    let main_group = objects.add(
        "",
        format!(
            "{{isa = PBXGroup; children = ({}); sourceTree = \"<group>\"; }}",
            group_children.join(", ")
        ),
    );
    let shared: Vec<(&str, String)> = vec![
        ("SDKROOT", "iphoneos".to_string()),
        ("SUPPORTED_PLATFORMS", "iphoneos iphonesimulator".to_string()),
        ("SUPPORTS_MACCATALYST", "NO".to_string()),
        // the one architecture ebe builds for, on a phone and in the simulator
        ("ARCHS", "arm64".to_string()),
        ("ONLY_ACTIVE_ARCH", "YES".to_string()),
        ("ALWAYS_SEARCH_USER_PATHS", "NO".to_string()),
    ];
    let configurations: Vec<String> = ["Debug", "Release"]
        .iter()
        .map(|kind| objects.add(kind, format!("{{isa = XCBuildConfiguration; buildSettings = {{\n{}\t\t\t}}; name = {kind}; }}", settings(&shared))))
        .collect();
    let package = manifest.package_name();
    let list = objects.add(
        &format!("Build configuration list for PBXProject \"{package}\""),
        format!(
            "{{isa = XCConfigurationList; buildConfigurations = ({}); defaultConfigurationIsVisible = 0; defaultConfigurationName = Release; }}",
            configurations.join(", ")
        ),
    );
    let project = objects.add(
        "Project object",
        format!(
            "{{isa = PBXProject; attributes = {{BuildIndependentTargetsInParallel = 1; LastUpgradeCheck = 2600; }}; \
             buildConfigurationList = {list}; compatibilityVersion = \"Xcode 14.0\"; developmentRegion = en; \
             hasScannedForEncodings = 0; knownRegions = (en, Base); mainGroup = {main_group}; productRefGroup = {products_group}; \
             projectDirPath = \"\"; projectRoot = \"\"; targets = ({}); }}",
            targets.join(", ")
        ),
    );

    let mut text = String::from(
        "// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tclasses = {\n\t};\n\tobjectVersion = 56;\n\tobjects = {\n",
    );
    for (id, note, body) in &objects.made {
        let note = if note.is_empty() {
            String::new()
        } else {
            format!(" /* {} */", note.replace("*/", ""))
        };
        text.push_str(&format!("\t\t{id}{note} = {body};\n"));
    }
    text.push_str(&format!("\t}};\n\trootObject = {project};\n}}\n"));
    out.project = into.join(format!("{package}.xcodeproj"));
    write(&out.project.join("project.pbxproj"), text.as_bytes())?;
    if teamless {
        out.notes.push(
            "the project names no team: choose one in Xcode (Signing & Capabilities), or say it once and for all with \
             `team` in `[metadata.ios]`"
                .to_string(),
        );
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Gradle

/// A string of a Groovy build script.
fn groovy(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The package a Java source says it is of.
fn java_package(source: &str) -> Option<String> {
    source.lines().map(str::trim).find_map(|line| {
        Some(line.strip_prefix("package ")?.trim_end_matches(';').trim().to_string())
    })
}

/// The build script of the program `name`'s module.
#[allow(clippy::too_many_arguments)]
fn gradle_module(
    name: &str,
    meta: &Metadata,
    phone: &Phone,
    ebe: &Path,
    features: &[String],
    project_root: &str,
    java_dirs: &[String],
    manifest: &str,
    has_icon: bool,
    keystore: Option<&str>,
) -> String {
    let min_sdk = meta.android.min_sdk.or_else(|| phone.minimum.parse().ok()).unwrap_or(28);
    let (option, program) = crate::bundle::program_option(name);
    let target_sdk = meta.android.target_sdk.unwrap_or(crate::android::TARGET_SDK);
    let java_dirs: Vec<String> = java_dirs.iter().map(|dir| groovy(dir)).collect();
    // the libraries from Maven the packages ask for
    let mut dependencies = String::new();
    if !phone.gradle.dependencies.is_empty() {
        dependencies.push_str("\ndependencies {\n");
        for library in &phone.gradle.dependencies {
            dependencies.push_str(&format!("    implementation {}\n", groovy(library)));
        }
        dependencies.push_str("}\n");
    }
    // the key of a release, from a file that is not the project's to keep
    let (signing_head, signing) = match keystore {
        Some(file) => (
            format!(
                "\n// what a release is signed with (`keystore` of `[metadata.android]`)\n\
                 def keystoreFile = rootProject.file({file})\n\
                 def keystoreProps = new Properties()\n\
                 if (keystoreFile.exists()) keystoreFile.withInputStream {{ keystoreProps.load(it) }}\n",
                file = groovy(file)
            ),
            "\x20   signingConfigs {\n\
             \x20       release {\n\
             \x20           if (keystoreFile.exists()) {\n\
             \x20               storeFile new File(keystoreFile.parentFile, keystoreProps['storeFile'])\n\
             \x20               storePassword keystoreProps['storePassword']\n\
             \x20               keyAlias keystoreProps['keyAlias']\n\
             \x20               keyPassword keystoreProps['keyPassword']\n\
             \x20           } else {\n\
             \x20               logger.warn(\"${keystoreFile} is missing: the release is signed with the debug key\")\n\
             \x20               storeFile file(\"${System.properties['user.home']}/.android/debug.keystore\")\n\
             \x20               storePassword 'android'\n\
             \x20               keyAlias 'androiddebugkey'\n\
             \x20               keyPassword 'android'\n\
             \x20           }\n\
             \x20       }\n\
             \x20   }\n\
             \x20   buildTypes {\n\
             \x20       release { signingConfig signingConfigs.release }\n\
             \x20   }\n"
                .to_string(),
        ),
        None => (String::new(), String::new()),
    };
    format!(
        "// Written by `ebe bundle --target android --export-project` from ebe.toml, and written\n\
         // anew by the next: what should last is said in `[metadata]` there.\n\
         plugins {{\n\
         \x20   id 'com.android.application'\n\
         }}\n\
         \n\
         // the program and its resources come from ebe: `EBE` names another one\n\
         def ebeProject = rootProject.file({project_root})\n\
         def ebe = System.getenv('EBE') ?: {ebe}\n\
         if (!new File(ebe).canExecute()) {{ ebe = 'ebe' }}\n\
         {signing_head}\
         \n\
         android {{\n\
         \x20   namespace {id}\n\
         \x20   compileSdk {target_sdk}\n\
         \x20   defaultConfig {{\n\
         \x20       applicationId {id}\n\
         \x20       minSdk {min_sdk}\n\
         \x20       targetSdk {target_sdk}\n\
         \x20       versionCode {code}\n\
         \x20       versionName {version}\n\
         \x20       ndk {{ abiFilters 'arm64-v8a' }}\n\
         \x20   }}\n\
         \x20   compileOptions {{\n\
         \x20       sourceCompatibility JavaVersion.VERSION_11\n\
         \x20       targetCompatibility JavaVersion.VERSION_11\n\
         \x20   }}\n\
         \x20   sourceSets {{\n\
         \x20       main {{\n\
         \x20           manifest.srcFile {manifest}\n\
         \x20           java.srcDirs = [{java}]\n\
         \x20           res.srcDirs = [{res}]\n\
         \x20       }}\n\
         \x20   }}\n\
         \x20   // the manifest has the program taken out of the package when it is installed\n\
         \x20   packaging {{ jniLibs {{ useLegacyPackaging true }} }}\n\
         \x20   lint {{ checkReleaseBuilds false }}\n\
         {signing}\
         }}\n\
         {dependencies}\
         \n\
         ['debug', 'release'].each {{ kind ->\n\
         \x20   def parts = layout.buildDirectory.dir(\"ebe/$kind\").get().asFile\n\
         \x20   android.sourceSets[kind].jniLibs.srcDirs = [new File(parts, 'jniLibs')]\n\
         \x20   android.sourceSets[kind].assets.srcDirs = [new File(parts, 'assets')]\n\
         \x20   def build = tasks.register(\"ebe${{kind.capitalize()}}\", Exec) {{\n\
         \x20       workingDir ebeProject\n\
         \x20       commandLine([ebe, 'bundle', '--target', 'android'] + (kind == 'release' ? ['--release'] : []) +\n\
         \x20           [{features}{option}, {name}, '--project-parts', parts.path])\n\
         \x20   }}\n\
         \x20   tasks.matching {{ it.name == \"pre${{kind.capitalize()}}Build\" }}.configureEach {{ dependsOn build }}\n\
         }}\n",
        project_root = groovy(project_root),
        ebe = groovy(&ebe.to_string_lossy()),
        id = groovy(&meta.id),
        code = meta.version_code(),
        version = groovy(&meta.version),
        manifest = groovy(manifest),
        java = java_dirs.join(", "),
        res = if has_icon { "'res'" } else { "" },
        option = groovy(option),
        name = groovy(program),
        features = features.iter().map(|word| format!("{}, ", groovy(word))).collect::<String>(),
    )
}

/// Write a Gradle project for the programs `names` under `into`: a module of each
/// program's name with its manifest, its icon and its build script, which takes the Java
/// sources from where the packages have them. `sdk` is the Android SDK, when found.
#[allow(clippy::too_many_arguments)]
pub fn export_gradle(
    root: &Path,
    manifest: &impl MetadataSource,
    names: &[String],
    phone: &Phone,
    ebe: &Path,
    features: &[String],
    sdk: Option<&Path>,
    into: &Path,
) -> Result<Exported, String> {
    let mut out = Exported { project: into.to_path_buf(), notes: Vec::new() };
    let cache = root.join(".ebe").join("build").join("app");
    let package = manifest.package_name();

    // where the packages' libraries from Maven are, besides the two everyone uses: an
    // address, or a directory on this machine
    let mut repositories = String::new();
    for repository in &phone.gradle.repositories {
        let place = if repository.contains("://") {
            groovy(repository)
        } else {
            format!("uri({})", groovy(&relative(into, Path::new(repository))))
        };
        repositories.push_str(&format!("        maven {{ url = {place} }}\n"));
    }
    let mut settings = format!(
        "// Written by `ebe bundle --target android --export-project`.\n\
         pluginManagement {{\n\
         \x20   repositories {{\n\
         \x20       google()\n\
         \x20       mavenCentral()\n\
         \x20       gradlePluginPortal()\n\
         \x20   }}\n\
         }}\n\
         dependencyResolutionManagement {{\n\
         \x20   repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)\n\
         \x20   repositories {{\n\
         \x20       google()\n\
         \x20       mavenCentral()\n\
         {repositories}\
         \x20   }}\n\
         }}\n\
         rootProject.name = {}\n",
        groovy(package)
    );
    for name in names {
        settings.push_str(&format!(
            "include {}\n",
            groovy(&format!(":{}", crate::bundle::program_file(name)))
        ));
    }
    write(&into.join("settings.gradle"), settings.as_bytes())?;
    write(
        &into.join("build.gradle"),
        format!(
            "// Written by `ebe bundle --target android --export-project`.\n\
             plugins {{\n\
             \x20   id 'com.android.application' version '{ANDROID_PLUGIN}' apply false\n\
             }}\n"
        )
        .as_bytes(),
    )?;
    write(
        &into.join("gradle.properties"),
        b"org.gradle.jvmargs=-Xmx2g -Dfile.encoding=UTF-8\nandroid.useAndroidX=true\n",
    )?;
    write(
        &into.join("gradle").join("wrapper").join("gradle-wrapper.properties"),
        format!(
            "distributionBase=GRADLE_USER_HOME\n\
             distributionPath=wrapper/dists\n\
             distributionUrl=https\\://services.gradle.org/distributions/gradle-{GRADLE}-bin.zip\n\
             zipStoreBase=GRADLE_USER_HOME\n\
             zipStorePath=wrapper/dists\n"
        )
        .as_bytes(),
    )?;
    // where the SDK is on this machine: not a file to share
    match sdk {
        Some(sdk) => {
            let escaped = sdk.to_string_lossy().replace('\\', "\\\\").replace(':', "\\:");
            write(&into.join("local.properties"), format!("sdk.dir={escaped}\n").as_bytes())?;
        }
        None => out.notes.push("the Android SDK was not found: Gradle asks for it in `local.properties` (`sdk.dir=..`) or `ANDROID_HOME`".to_string()),
    }
    write(&into.join(".gitignore"), b"local.properties\n.gradle/\nbuild/\n*/build/\n")?;

    let project_root = relative(into, root);
    for name in names {
        let meta = crate::metadata::resolve(manifest, root, name, MetadataTarget::Android);
        // a module has the program's own name, an example's too
        let module = into.join(crate::bundle::program_file(name));
        // the Java sources where the packages keep them when they are in the project; a lone
        // file, and a directory from elsewhere (a vendor package installed with the compiler,
        // which an update replaces and another machine has somewhere else), is copied in
        let mut java_dirs: Vec<String> = Vec::new();
        let inside = |path: &Path| match (std::fs::canonicalize(path), std::fs::canonicalize(root))
        {
            (Ok(path), Ok(root)) => path.starts_with(root),
            _ => false,
        };
        let copied = module.join("java");
        if copied.exists() {
            std::fs::remove_dir_all(&copied).map_err(|e| format!("{}: {e}", copied.display()))?;
        }
        for source in phone.java.iter().chain(&phone.gradle.java) {
            if source.is_dir() && inside(source) {
                java_dirs.push(relative(&module, source));
            } else if source.is_dir() {
                crate::bundle::copy_tree(source, &copied)?;
                if !java_dirs.iter().any(|dir| dir == "java") {
                    java_dirs.push("java".to_string());
                }
            } else {
                let text = std::fs::read_to_string(source)
                    .map_err(|e| format!("{}: {e}", source.display()))?;
                let package_dir = java_package(&text).unwrap_or_default().replace('.', "/");
                let file = source
                    .file_name()
                    .ok_or_else(|| format!("the Java source `{}` has no name", source.display()))?;
                write(&copied.join(package_dir).join(file), text.as_bytes())?;
                if !java_dirs.iter().any(|dir| dir == "java") {
                    java_dirs.push("java".to_string());
                }
            }
        }
        let has_icon = match &meta.icon {
            Some(path) => {
                let mut icon = Icon::open(path, &cache)?;
                for (density, side) in crate::android::MIPMAPS {
                    write(
                        &module
                            .join("res")
                            .join(format!("mipmap-{density}"))
                            .join("ic_launcher.png"),
                        &icon.exactly(side)?,
                    )?;
                }
                true
            }
            None => false,
        };
        let manifest_file = match &meta.android.manifest {
            Some(own) => relative(&module, &root.join(own)),
            None => {
                write(
                    &module.join("AndroidManifest.xml"),
                    crate::android::manifest(&meta, phone, has_icon, true).as_bytes(),
                )?;
                "AndroidManifest.xml".to_string()
            }
        };
        // named from the top of the Gradle project, which is where Gradle resolves it
        let keystore = meta.android.keystore.as_ref().map(|file| relative(into, file));
        write(
            &module.join("build.gradle"),
            gradle_module(
                name,
                &meta,
                phone,
                ebe,
                features,
                &project_root,
                &java_dirs,
                &manifest_file,
                has_icon,
                keystore.as_deref(),
            )
            .as_bytes(),
        )?;
    }
    out.notes.push(format!(
        "the project asks for Gradle {GRADLE} and version {ANDROID_PLUGIN} of the Android plugin: Android Studio fetches both when it opens \
         the directory, and `gradle wrapper` there adds `gradlew`"
    ));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::MetadataLayer;

    /// A project of one package with `[metadata]` and nothing else.
    struct Manifest {
        metadata: MetadataLayer,
    }

    impl MetadataSource for Manifest {
        fn package_name(&self) -> &str {
            "rock"
        }
        fn package_version(&self) -> Option<&str> {
            Some("1.2.3")
        }
        fn root_metadata(&self) -> Option<&MetadataLayer> {
            Some(&self.metadata)
        }
        fn bin_metadata(&self, _: &str) -> Option<&MetadataLayer> {
            None
        }
        fn all_bin_metadata(&self) -> Vec<(&str, &MetadataLayer)> {
            Vec::new()
        }
    }

    /// A project directory with a resource and a Java source, and its manifest.
    fn project(name: &str) -> (PathBuf, Manifest) {
        // a level below the temporary directory, which is `/tmp` itself on Linux: a project's
        // paths are written relative only under a directory three levels deep
        let root =
            std::env::temp_dir().join(format!("ebe-project-{}", std::process::id())).join(name);
        let _ = std::fs::remove_dir_all(&root);
        write(&root.join("data").join("level.txt"), b"one").unwrap();
        write(
            &root.join("java").join("org").join("rock").join("Main.java"),
            b"package org.rock;\npublic class Main {}\n",
        )
        .unwrap();
        write(&root.join("Lone.java"), b"package org.rock.extra;\npublic class Lone {}\n").unwrap();
        let metadata: MetadataLayer = toml::from_str(
            "name = \"Rock & Roll\"\nid = \"dev.example.rock\"\nresources = [\"data\"]\n\
             [ios]\nteam = \"ABCDE12345\"\nentitlements = \"ios/app.entitlements\"\n",
        )
        .unwrap();
        (root, Manifest { metadata })
    }

    #[test]
    fn an_xcode_project_has_a_target_that_runs_ebe() {
        let (root, manifest) = project("xcode");
        let phone = Phone { simulator: true, minimum: "16.0".into(), ..Phone::default() };
        let into = root.join("ios");
        let made = export_xcode(
            &root,
            &manifest,
            &["rock".to_string()],
            &phone,
            Path::new("/opt/ebe"),
            &[],
            &into,
        )
        .unwrap();
        assert_eq!(made.project, into.join("rock.xcodeproj"));
        // a team is named, so there is nothing to say
        assert!(made.notes.is_empty(), "{:?}", made.notes);
        let text = std::fs::read_to_string(made.project.join("project.pbxproj")).unwrap();
        for expected in [
            "PRODUCT_BUNDLE_IDENTIFIER = dev.example.rock;",
            "DEVELOPMENT_TEAM = ABCDE12345;",
            "CODE_SIGN_ENTITLEMENTS = app.entitlements;",
            "IPHONEOS_DEPLOYMENT_TARGET = 16.0;",
            "TARGETED_DEVICE_FAMILY = \"1,2\";",
            "EBE_PROJECT = \"$(SRCROOT)/..\";",
            "INFOPLIST_FILE = rock/Info.plist;",
            "productType = \"com.apple.product-type.application\";",
            "--bin 'rock' --project-parts",
        ] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
        // no icon, no catalog
        assert!(!text.contains("Assets.xcassets"), "{text}");
        let list = std::fs::read_to_string(into.join("rock").join("Info.plist")).unwrap();
        assert!(
            list.contains("$(EXECUTABLE_NAME)") && list.contains("$(PRODUCT_BUNDLE_IDENTIFIER)"),
            "{list}"
        );
        assert!(list.contains("Rock &amp; Roll") && !list.contains("MinimumOSVersion"), "{list}");
        // the form Xcode reads, by the word of the system's own reader
        if cfg!(target_os = "macos") {
            let lint = std::process::Command::new("/usr/bin/plutil")
                .arg("-lint")
                .arg(made.project.join("project.pbxproj"))
                .output()
                .unwrap();
            assert!(lint.status.success(), "{}", String::from_utf8_lossy(&lint.stdout));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_example_is_exported_under_its_own_name() {
        let (root, manifest) = project("example");
        let phone = Phone { simulator: true, minimum: "16.0".into(), ..Phone::default() };
        let names = ["examples/cube".to_string()];
        // an Xcode target of the example's name, which builds the example
        let ios = root.join("ios");
        let made = export_xcode(&root, &manifest, &names, &phone, Path::new("/opt/ebe"), &[], &ios)
            .unwrap();
        let text = std::fs::read_to_string(made.project.join("project.pbxproj")).unwrap();
        for expected in [
            "PRODUCT_NAME = cube;",
            "PRODUCT_BUNDLE_IDENTIFIER = dev.example.rock.cube;",
            "INFOPLIST_FILE = cube/Info.plist;",
            "--example 'cube' --project-parts",
        ] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
        assert!(ios.join("cube").join("Info.plist").is_file());
        // a Gradle module of the example's name, which builds the example
        let android = root.join("android");
        export_gradle(&root, &manifest, &names, &phone, Path::new("/opt/ebe"), &[], None, &android)
            .unwrap();
        let read = |file: &str| std::fs::read_to_string(android.join(file)).unwrap();
        assert!(read("settings.gradle").contains("include ':cube'"));
        let module = read("cube/build.gradle");
        assert!(
            module.contains("'--example', 'cube', '--project-parts'")
                && module.contains("namespace 'dev.example.rock.cube'"),
            "{module}"
        );
        // and its program lies at the top of the app
        let exe = root.join("cube-program");
        write(&exe, b"program").unwrap();
        let app = root.join("cube.app");
        parts(&root, &manifest, &[(names[0].clone(), exe)], MetadataTarget::Ios, None, &app)
            .unwrap();
        assert!(app.join("cube").is_file() && app.join("data").join("level.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_gradle_project_has_a_module_that_runs_ebe() {
        let (root, manifest) = project("gradle");
        // a package's Java directory outside the project, as an installed vendor package has
        let elsewhere = root.with_extension("vendor");
        write(
            &elsewhere.join("java").join("org").join("lib").join("Sdl.java"),
            b"package org.lib;\npublic class Sdl {}\n",
        )
        .unwrap();
        let phone = Phone {
            minimum: "28".into(),
            activity: Some("org.rock.Main".into()),
            java: vec![root.join("java"), root.join("Lone.java"), elsewhere.join("java")],
            ..Phone::default()
        };
        let into = root.join("android");
        let made = export_gradle(
            &root,
            &manifest,
            &["rock".to_string()],
            &phone,
            Path::new("/opt/ebe"),
            &[],
            Some(Path::new("/sdk")),
            &into,
        )
        .unwrap();
        assert_eq!(made.project, into);
        let read = |file: &str| std::fs::read_to_string(into.join(file)).unwrap();
        assert!(read("settings.gradle").contains("include ':rock'"));
        assert!(read("build.gradle").contains(&format!("version '{ANDROID_PLUGIN}' apply false")));
        assert_eq!(read("local.properties"), "sdk.dir=/sdk\n");
        assert!(
            read("gradle/wrapper/gradle-wrapper.properties")
                .contains(&format!("gradle-{GRADLE}-bin.zip"))
        );
        let module = read("rock/build.gradle");
        for expected in [
            "def ebeProject = rootProject.file('..')",
            "System.getenv('EBE') ?: '/opt/ebe'",
            "namespace 'dev.example.rock'",
            "applicationId 'dev.example.rock'",
            "minSdk 28",
            "versionCode 10203",
            "versionName '1.2.3'",
            // the packages' directory where it is, the lone file copied to its package's place
            "java.srcDirs = ['../../java', 'java']",
            "res.srcDirs = []",
            "['--bin', 'rock', '--project-parts', parts.path]",
        ] {
            assert!(module.contains(expected), "{expected} in {module}");
        }
        // nothing of what only some apps have
        assert!(
            !module.contains("dependencies {")
                && !module.contains("signingConfigs")
                && !read("settings.gradle").contains("maven {")
        );
        assert!(
            into.join("rock")
                .join("java")
                .join("org")
                .join("rock")
                .join("extra")
                .join("Lone.java")
                .is_file()
        );
        assert!(into.join("rock").join("java").join("org").join("lib").join("Sdl.java").is_file());
        assert!(!module.contains("vendor"), "{module}");
        let manifest = read("rock/AndroidManifest.xml");
        assert!(manifest.contains("org.rock.Main") && !manifest.contains("package="), "{manifest}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn a_gradle_project_has_what_only_gradle_builds() {
        let (root, mut manifest) = project("gradle-only");
        manifest.metadata.android = Some(Box::new(
            toml::from_str("keystore = \"keys/keystore.properties\"\n[meta_data]\n\"com.example.ads.APPLICATION_ID\" = \"app~1\"\n").unwrap(),
        ));
        write(
            &root.join("ads").join("gradle-java").join("org").join("ads").join("Bridge.java"),
            b"package org.ads;\npublic class Bridge {}\n",
        )
        .unwrap();
        let phone = Phone {
            minimum: "28".into(),
            activity: Some("org.rock.Main".into()),
            java: vec![root.join("java")],
            gradle: crate::bundle::PhoneGradle {
                java: vec![root.join("ads").join("gradle-java")],
                dependencies: vec!["org.example:ads:1.0".into()],
                repositories: vec![
                    "https://maven.example.org/releases".into(),
                    root.join("ads").join("maven").to_string_lossy().into_owned(),
                ],
            },
            ..Phone::default()
        };
        let into = root.join("android");
        export_gradle(
            &root,
            &manifest,
            &["rock".to_string()],
            &phone,
            Path::new("/opt/ebe"),
            &[],
            None,
            &into,
        )
        .unwrap();
        let read = |file: &str| std::fs::read_to_string(into.join(file)).unwrap();
        let settings = read("settings.gradle");
        let expected = "        mavenCentral()\n        maven { url = 'https://maven.example.org/releases' }\n        maven { url = uri('../ads/maven') }\n    }\n}\nrootProject";
        assert!(settings.contains(expected), "{expected} in {settings}");
        let module = read("rock/build.gradle");
        for expected in [
            "java.srcDirs = ['../../java', '../../ads/gradle-java']",
            "\ndependencies {\n    implementation 'org.example:ads:1.0'\n}\n",
            "def keystoreFile = rootProject.file('../keys/keystore.properties')",
            "storeFile new File(keystoreFile.parentFile, keystoreProps['storeFile'])",
            "release { signingConfig signingConfigs.release }",
        ] {
            assert!(module.contains(expected), "{expected} in {module}");
        }
        assert!(read("rock/AndroidManifest.xml").contains(
            "<meta-data android:name=\"com.example.ads.APPLICATION_ID\" android:value=\"app~1\" />"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_parts_are_the_program_and_its_resources() {
        let (root, manifest) = project("parts");
        let exe = root.join("built");
        write(&exe, b"program").unwrap();
        let outputs = [("rock".to_string(), exe)];
        let app = root.join("out").join("rock.app");
        // a framework that is loaded and one that is inside the program, with its resources
        let loaded = root.join("Loaded.xcframework").join("ios-arm64").join("Loaded.framework");
        write(&loaded.join("Loaded"), b"library").unwrap();
        write(&loaded.join("Headers").join("Loaded.h"), b"for the compiler").unwrap();
        let inside = root.join("Inside.xcframework").join("ios-arm64").join("Inside.framework");
        write(&inside.join("Inside"), b"archive").unwrap();
        write(&inside.join("InsideResources.bundle").join("strings.txt"), b"texts").unwrap();
        let phone = Phone {
            frameworks: vec![
                crate::bundle::PhoneFramework { name: "Loaded".into(), dir: loaded, dynamic: true },
                crate::bundle::PhoneFramework {
                    name: "Inside".into(),
                    dir: inside,
                    dynamic: false,
                },
            ],
            ..Phone::default()
        };
        parts(&root, &manifest, &outputs, MetadataTarget::Ios, Some(&phone), &app).unwrap();
        assert_eq!(std::fs::read(app.join("rock")).unwrap(), b"program");
        assert_eq!(std::fs::read(app.join("data").join("level.txt")).unwrap(), b"one");
        let carried = app.join("Frameworks").join("Loaded.framework");
        assert_eq!(std::fs::read(carried.join("Loaded")).unwrap(), b"library");
        assert!(
            !carried.join("Headers").exists()
                && !app.join("Frameworks").join("Inside.framework").exists()
        );
        assert_eq!(
            std::fs::read(app.join("InsideResources.bundle").join("strings.txt")).unwrap(),
            b"texts"
        );

        let android = root.join("out").join("android");
        write(&android.join("assets").join("old.txt"), b"gone from the project").unwrap();
        parts(&root, &manifest, &outputs, MetadataTarget::Android, None, &android).unwrap();
        assert_eq!(
            std::fs::read(android.join("jniLibs").join("arm64-v8a").join("libmain.so")).unwrap(),
            b"program"
        );
        assert_eq!(
            std::fs::read(android.join("assets").join("data").join("level.txt")).unwrap(),
            b"one"
        );
        assert!(!android.join("assets").join("old.txt").exists());

        // one program at a time, and for a phone
        let two = [outputs[0].clone(), outputs[0].clone()];
        assert!(
            parts(&root, &manifest, &two, MetadataTarget::Ios, None, &app)
                .unwrap_err()
                .contains("--bin")
        );
        assert!(parts(&root, &manifest, &outputs, MetadataTarget::Linux, None, &app).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_path_is_told_from_where_it_is_used() {
        let root = Path::new("/work/me/code/game");
        assert_eq!(relative(root, root), ".");
        assert_eq!(relative(&root.join("ios"), root), "..");
        assert_eq!(relative(&root.join("out").join("ios"), root), "../..");
        assert_eq!(
            relative(&root.join("ios"), &root.join("ios").join("app.entitlements")),
            "app.entitlements"
        );
        assert_eq!(
            relative(&root.join("android").join("game"), &root.join("vendor/sdl3/java")),
            "../../vendor/sdl3/java"
        );
        // a package beside the project, in the one repository
        assert_eq!(
            relative(&root.join("android"), Path::new("/work/me/code/vendor/sdl3/java")),
            "../../vendor/sdl3/java"
        );
        // and one somewhere else altogether, or a project exported far from itself; on
        // Windows a path from the top of the file system is on the drive of the current one
        let full = |path: &str| match std::env::current_dir().unwrap().components().next() {
            Some(std::path::Component::Prefix(drive)) => {
                format!("{}{path}", drive.as_os_str().to_string_lossy())
            }
            _ => path.to_string(),
        };
        assert_eq!(
            relative(root, Path::new("/opt/ebe/vendor/sdl3/java")),
            full("/opt/ebe/vendor/sdl3/java")
        );
        assert_eq!(relative(Path::new("/tmp/export"), root), full("/work/me/code/game"));
        // the top of the file system is still above whatever is in it
        assert_eq!(relative(Path::new("/work/game/ios"), Path::new("/work/game")), "..");
    }

    #[test]
    fn a_project_files_values_are_quoted_when_they_must_be() {
        assert_eq!(pbx("iphoneos"), "iphoneos");
        assert_eq!(pbx("game/Info.plist"), "game/Info.plist");
        assert_eq!(pbx("1,2"), "\"1,2\"");
        assert_eq!(pbx(""), "\"\"");
        assert_eq!(pbx("say \"hi\"\n"), "\"say \\\"hi\\\"\\n\"");
        assert_eq!(pbx("$(SRCROOT)/.."), "\"$(SRCROOT)/..\"");
    }

    #[test]
    fn the_build_phase_runs_ebe_for_what_xcode_builds() {
        let script = xcode_script("the game", Path::new("/opt/ebe/bin/ebe"), &[]);
        assert!(script.contains("ebe=\"${EBE:-/opt/ebe/bin/ebe}\""), "{script}");
        assert!(
            script.contains("--bin 'the game' --project-parts \"$TARGET_BUILD_DIR/$WRAPPER_NAME\""),
            "{script}"
        );
        assert!(script.contains("target=ios-sim") && script.contains("release=--release"));
    }

    #[test]
    fn a_project_builds_with_the_features_it_was_exported_with() {
        assert!(feature_arguments(&[], false).is_empty());
        let words = feature_arguments(&["store".to_string(), "ads/real".to_string()], true);
        assert_eq!(words, ["--no-default-features", "--features", "store,ads/real"]);
        let script = xcode_script("game", Path::new("/opt/ebe/bin/ebe"), &words);
        assert!(
            script.contains(
                "$release '--no-default-features' '--features' 'store,ads/real' --bin 'game' "
            ),
            "{script}"
        );
        let (root, manifest) = project("rock-features");
        let meta = crate::metadata::resolve(&manifest, &root, "rock", MetadataTarget::Android);
        let module = gradle_module(
            "rock",
            &meta,
            &Phone::default(),
            Path::new("/opt/ebe"),
            &words,
            "..",
            &[],
            "AndroidManifest.xml",
            false,
            None,
        );
        assert!(module.contains("['--no-default-features', '--features', 'store,ads/real', '--bin', 'rock', '--project-parts', parts.path]"), "{module}");
    }

    #[test]
    fn a_java_source_says_its_package() {
        assert_eq!(
            java_package("// a class\npackage org.ebe.app;\n\npublic class A {}\n").as_deref(),
            Some("org.ebe.app")
        );
        assert_eq!(java_package("public class A {}\n"), None);
    }
}
