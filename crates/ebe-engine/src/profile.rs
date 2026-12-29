//! Build profiles: `[profile.<name>]` of the project's ebe.toml, and how each function of a
//! build is built under the one selected.
//!
//! ```toml
//! [profile.dev.package.ebegine]   # a dependency, or "core"
//! opt = "speed"
//!
//! [profile.dev.package."*"]       # every dependency and core, never the project's own code
//! opt = "speed"
//!
//! [profile.profiling]             # a profile of the project's own says what it inherits
//! inherits = "release"
//! ```
//!
//! `dev` and `release` are always there; a table of either changes it. Only the project's
//! manifest has profiles: those of its dependencies are not read.

use std::collections::BTreeMap;
use std::path::Path;

use ebe_codegen::{BuildOptions, BuildProfile, FnConfig, Lto, OptLevel, ProfileName, TargetCpu};
use serde::Deserialize;

use crate::workspace::Manifest;

/// `[profile.<name>]`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileTable {
    /// The profile this one starts from: `dev`, `release` or another of the project's.
    /// Required of a profile of the project's own; `dev` and `release` have none.
    #[serde(default)]
    pub inherits: Option<String>,
    #[serde(default)]
    pub opt: Option<OptLevel>,
    #[serde(default)]
    pub debug_assertions: Option<bool>,
    #[serde(default)]
    pub bounds_checks: Option<bool>,
    #[serde(default)]
    pub overflow_checks: Option<bool>,
    /// Target CPU tuning for LLVM codegen: `generic` or `native`.
    #[serde(default)]
    pub cpu: Option<TargetCpu>,
    /// Whole-program LLVM LTO (`true` or `false`).
    #[serde(default)]
    pub lto: Option<bool>,
    /// `[profile.<name>.package.<dependency>]`, `."core"` and `."*"`.
    #[serde(default)]
    pub package: BTreeMap<String, Settings>,
}

impl ProfileTable {
    /// What the profile says about the project's own code.
    fn settings(&self) -> Settings {
        Settings {
            opt: self.opt,
            debug_assertions: self.debug_assertions,
            bounds_checks: self.bounds_checks,
            overflow_checks: self.overflow_checks,
        }
    }
}

/// What a profile, or its table for a package, says about how code is built.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub opt: Option<OptLevel>,
    /// What `debug_assertions()` says.
    #[serde(default)]
    pub debug_assertions: Option<bool>,
    /// Whether indexing and slicing check their bounds.
    #[serde(default)]
    pub bounds_checks: Option<bool>,
    /// Whether integer arithmetic panics on overflow.
    #[serde(default)]
    pub overflow_checks: Option<bool>,
}

impl Settings {
    /// These settings over `under`: each that is given wins.
    fn over(self, under: Settings) -> Settings {
        Settings {
            opt: self.opt.or(under.opt),
            debug_assertions: self.debug_assertions.or(under.debug_assertions),
            bounds_checks: self.bounds_checks.or(under.bounds_checks),
            overflow_checks: self.overflow_checks.or(under.overflow_checks),
        }
    }

    fn apply(self, config: &mut FnConfig) {
        if let Some(opt) = self.opt {
            config.opt = opt;
        }
        if let Some(on) = self.debug_assertions {
            config.debug_assertions = on;
        }
        if let Some(on) = self.bounds_checks {
            config.bounds_checks = on;
        }
        if let Some(on) = self.overflow_checks {
            config.overflow_checks = on;
        }
    }
}

/// The package names a profile's `package` table may have besides dependencies.
const CORE: &str = "core";
const EVERY: &str = "*";

/// The profile a build is made with, every table it inherits merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// `dev` or `release`, which it inherits from in the end.
    pub base: BuildProfile,
    /// For the project's own code, and the default of everything else.
    own: Settings,
    /// For the packages named, by owner (`core`, or a dependency's name).
    packages: BTreeMap<String, Settings>,
    /// For every package that is not the project's and has no table of its own.
    every: Settings,
    /// Target CPU tuning (`generic` or `native`), if set by the profile.
    pub cpu: Option<TargetCpu>,
    /// Whole-program LLVM LTO, if set by the profile.
    pub lto: Option<Lto>,
}

impl Profile {
    /// Whether any package's arithmetic is checked, and the program needs the panic.
    pub fn checks_overflow(&self) -> bool {
        [self.own, self.every]
            .iter()
            .chain(self.packages.values())
            .any(|settings| settings.overflow_checks == Some(true))
    }

    /// How a function of the package `owner` is built: `""` for the project's own code,
    /// `core`, or a dependency's name.
    pub fn config_for(&self, owner: &str) -> FnConfig {
        let mut config = self.base.fn_config();
        let mut settings = self.own;
        if !owner.is_empty() {
            settings = self.every.over(settings);
            if let Some(package) = self.packages.get(owner) {
                settings = package.over(settings);
            }
        }
        settings.apply(&mut config);
        config
    }
}

impl Profile {
    /// `options` with the profile's `cpu` and `lto` where the command line gave none. A
    /// `--target-cpu generic` is one that was given: it used to count as none, so that no
    /// command line could ask for a portable build of a profile with `cpu = "native"`.
    pub fn tune(&self, mut options: BuildOptions) -> BuildOptions {
        if !options.cpu_given
            && options.cpu == TargetCpu::Generic
            && let Some(cpu) = self.cpu
        {
            options.cpu = cpu;
        }
        if options.lto == Lto::None
            && let Some(lto) = self.lto
        {
            options.lto = lto;
        }
        options
    }
}

/// The profile `name` of the manifest, with what it inherits. `dev` and `release` are there
/// without a table.
pub fn resolve(manifest: &Manifest, name: &str) -> Result<Profile, String> {
    let mut chain: Vec<(&str, Option<&ProfileTable>)> = Vec::new();
    let mut at = name;
    let base = loop {
        if chain.iter().any(|(seen, _)| *seen == at) {
            let mut names: Vec<&str> = chain.iter().map(|(n, _)| *n).collect();
            names.push(at);
            return Err(format!("`[profile.{name}]` inherits from itself: {}", names.join(" -> ")));
        }
        let table = manifest.profile.get(at);
        chain.push((at, table));
        match at {
            "dev" => break BuildProfile::Dev,
            "release" => break BuildProfile::Release,
            _ => {}
        }
        let Some(table) = table else {
            let known: Vec<&str> = ["dev", "release"]
                .into_iter()
                .chain(manifest.profile.keys().map(String::as_str))
                .collect();
            return Err(if at == name {
                format!(
                    "there is no profile `{name}`: ebe.toml declares no `[profile.{name}]`{}",
                    ebe_sema::ty::did_you_mean(name, known.iter().copied())
                )
            } else {
                let from = chain[chain.len() - 2].0;
                format!(
                    "`[profile.{from}]` inherits from `{at}`, which is not a profile{}",
                    ebe_sema::ty::did_you_mean(at, known.iter().copied())
                )
            });
        };
        at = table.inherits.as_deref().ok_or_else(|| {
            format!("`[profile.{at}]` must say what it inherits from: `inherits = \"dev\"` or `inherits = \"release\"`")
        })?;
    };
    // from the base up, each table over what it inherits
    let mut profile = Profile {
        base,
        own: Settings::default(),
        packages: BTreeMap::new(),
        every: Settings::default(),
        cpu: None,
        lto: None,
    };
    for (_, table) in chain.iter().rev() {
        let Some(table) = table else { continue };
        profile.own = table.settings().over(profile.own);
        if let Some(cpu) = table.cpu {
            profile.cpu = Some(cpu);
        }
        if let Some(lto) = table.lto {
            profile.lto = Some(if lto { Lto::Full } else { Lto::None });
        }
        for (package, settings) in &table.package {
            if package == EVERY {
                profile.every = settings.over(profile.every);
            } else {
                let under = profile.packages.get(package).copied().unwrap_or_default();
                profile.packages.insert(package.clone(), settings.over(under));
            }
        }
    }
    Ok(profile)
}

/// What is wrong with the project's `[profile]` tables, given the names of its dependencies.
pub fn problems<'a>(
    manifest: &Manifest,
    dependencies: impl Iterator<Item = &'a str> + Clone,
) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, table) in &manifest.profile {
        if let Err(e) = ProfileName::new(name) {
            problems.push(format!("`[profile.{name}]`: {e}"));
        }
        if matches!(name.as_str(), "dev" | "release") {
            if table.inherits.is_some() {
                problems.push(format!(
                    "`[profile.{name}]` is built in and inherits from nothing: leave out `inherits`"
                ));
            }
        } else if let Err(e) = resolve(manifest, name) {
            problems.push(e);
        }
        for package in table.package.keys() {
            if package == CORE || package == EVERY || dependencies.clone().any(|d| d == package) {
                continue;
            }
            let message = if package == &manifest.package.name {
                format!(
                    "`[profile.{name}.package.{package}]`: the project's own code is built as `[profile.{name}]` \
                     itself says"
                )
            } else {
                let known = dependencies.clone().chain([CORE, EVERY]);
                format!(
                    "`[profile.{name}.package.{package}]`: `{package}` is not a dependency: the packages a profile \
                     names are dependencies, `core` and `\"*\"`{}",
                    ebe_sema::ty::did_you_mean(package, known)
                )
            };
            problems.push(message);
        }
    }
    problems
}

/// The profile a command asks for, by `--profile` or `--release`, as [ebe_codegen::BuildOptions]
/// carries it: `dev` or `release`, and the project's own profile, if it is one.
pub fn select(
    root: &Path,
    name: Option<&str>,
    release: bool,
) -> Result<(BuildProfile, Option<ProfileName>), String> {
    let name = match name {
        None if release => return Ok((BuildProfile::Release, None)),
        None | Some("dev") => return Ok((BuildProfile::Dev, None)),
        Some("release") => return Ok((BuildProfile::Release, None)),
        Some(name) => name,
    };
    let checked = ProfileName::new(name)?;
    let manifest = crate::workspace::read_manifest(root)?;
    let profile = resolve(&manifest, name)?;
    Ok((profile.base, Some(checked)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(profiles: &str) -> Manifest {
        toml::from_str(&format!("[package]\nname = \"game\"\n[dependencies]\nengine = {{ path = \"engine\" }}\n{profiles}"))
            .unwrap()
    }

    #[test]
    fn packages_take_their_own_settings_over_every_package_over_the_profile() {
        let m = manifest(
            "[profile.dev]\nopt = \"size\"\n[profile.dev.package.\"*\"]\nopt = \"speed\"\n[profile.dev.package.core]\nopt = \"none\"\n",
        );
        let p = resolve(&m, "dev").unwrap();
        assert_eq!(p.config_for("").opt, OptLevel::Size);
        assert_eq!(p.config_for("engine").opt, OptLevel::Speed);
        assert_eq!(p.config_for("core").opt, OptLevel::None);
        assert!(p.config_for("").debug_assertions);
    }

    #[test]
    fn checks_are_turned_off_per_package_but_the_build_stays_a_development_one() {
        let m = manifest(
            "[profile.dev.package.\"*\"]\ndebug_assertions = false\nbounds_checks = false\n\
             [profile.dev.package.engine]\nbounds_checks = true\n",
        );
        let p = resolve(&m, "dev").unwrap();
        let (own, engine, core) = (p.config_for(""), p.config_for("engine"), p.config_for("core"));
        assert!(own.debug_assertions && own.bounds_checks);
        assert!(!engine.debug_assertions && engine.bounds_checks);
        assert!(!core.debug_assertions && !core.bounds_checks);
        assert!(own.development && engine.development && core.development);
    }

    #[test]
    fn a_profile_inherits_and_overrides() {
        let m = manifest(
            "[profile.release.package.engine]\nopt = \"size\"\n[profile.fast]\ninherits = \"release\"\nopt = \"none\"\n\
             [profile.faster]\ninherits = \"fast\"\n[profile.faster.package.\"*\"]\nopt = \"speed\"\n",
        );
        let p = resolve(&m, "faster").unwrap();
        assert_eq!(p.base, BuildProfile::Release);
        assert_eq!(p.config_for("").opt, OptLevel::None);
        // a package's own table, even inherited, wins over `"*"`
        assert_eq!(p.config_for("engine").opt, OptLevel::Size);
        assert_eq!(p.config_for("core").opt, OptLevel::Speed);
        assert!(!p.config_for("").debug_assertions);
        assert_eq!(resolve(&m, "dev").unwrap().config_for("engine"), FnConfig::DEV);
    }

    #[test]
    fn cpu_and_lto_inherit_and_override() {
        let m = manifest(
            "[profile.release]\ncpu = \"native\"\nlto = true\n\
             [profile.portable]\ninherits = \"release\"\ncpu = \"generic\"\nlto = false\n",
        );
        let rel = resolve(&m, "release").unwrap();
        assert_eq!(rel.cpu, Some(TargetCpu::Native));
        assert_eq!(rel.lto, Some(Lto::Full));
        let portable = resolve(&m, "portable").unwrap();
        assert_eq!(portable.cpu, Some(TargetCpu::Generic));
        assert_eq!(portable.lto, Some(Lto::None));
    }

    /// What the command line gives wins over the profile, a `--target-cpu generic` too.
    #[test]
    fn a_cpu_given_on_the_command_line_wins_over_the_profile() {
        let m = manifest(
            "[profile.release]\ncpu = \"native\"\n[profile.small]\ninherits = \"release\"\ncpu = \"generic\"\n",
        );
        let release = resolve(&m, "release").unwrap();
        let llvm = BuildOptions {
            backend: ebe_codegen::Backend::Llvm,
            profile: BuildProfile::Release,
            ..BuildOptions::default()
        };
        // none given: the profile's
        assert_eq!(release.tune(llvm).variant_name(), "release+native");
        // `--target-cpu generic`: a portable build, in the directory of one
        let generic = BuildOptions { cpu_given: true, ..llvm };
        assert_eq!(release.tune(generic).cpu, TargetCpu::Generic);
        assert_eq!(release.tune(generic).variant_name(), "release");
        // `--target-cpu native` over a profile that says `generic`
        let native = BuildOptions { cpu: TargetCpu::Native, cpu_given: true, ..llvm };
        assert_eq!(resolve(&m, "small").unwrap().tune(native).cpu, TargetCpu::Native);
        assert_eq!(resolve(&m, "small").unwrap().tune(llvm).cpu, TargetCpu::Generic);
    }

    #[test]
    fn mistakes_in_profiles_are_reported() {
        let m = manifest(
            "[profile.loop-a]\ninherits = \"loop-b\"\n[profile.loop-b]\ninherits = \"loop-a\"\n[profile.orphan]\n\
             [profile.dev]\ninherits = \"release\"\n[profile.dev.package.engin]\nopt = \"speed\"\n\
             [profile.dev.package.game]\nopt = \"speed\"\n[profile.Bad]\ninherits = \"dev\"\n",
        );
        let problems = problems(&m, ["engine"].into_iter()).join("\n");
        assert!(
            problems.contains("inherits from itself: loop-a -> loop-b -> loop-a"),
            "{problems}"
        );
        assert!(
            problems.contains("`[profile.orphan]` must say what it inherits from"),
            "{problems}"
        );
        assert!(problems.contains("`[profile.dev]` is built in"), "{problems}");
        assert!(problems.contains("`engin` is not a dependency: the packages"), "{problems}");
        assert!(problems.contains("and `\"*\"`; did you mean `engine`?"), "{problems}");
        assert!(
            problems.contains("the project's own code is built as `[profile.dev]` itself says"),
            "{problems}"
        );
        assert!(problems.contains("`Bad` cannot name a profile"), "{problems}");
        assert!(resolve(&m, "nope").unwrap_err().contains("there is no profile `nope`"));
        assert!(
            toml::from_str::<Manifest>("[package]\nname = \"g\"\n[profile.dev]\nopt = \"fast\"\n")
                .is_err()
        );
    }
}
