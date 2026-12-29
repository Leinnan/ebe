//! Signing an iOS app for a device, the way Xcode does for a development build, with what
//! Xcode left on this Mac.
//!
//! An iPhone starts an app when three things agree: a certificate with its private key in
//! the keychain (an "identity"), a provisioning profile from Apple that names the
//! certificate, the app's identifier and the devices it may run on, and the entitlements the
//! app is signed with, which the profile must allow. Xcode makes and renews profiles and
//! keeps them in two directories; this module reads them, picks the one that fits the app,
//! and has `codesign` sign with its identity. It makes nothing at Apple: when no profile
//! fits, the way on is an Xcode project (`ebe bundle --export-project`), where Xcode makes
//! one.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::plist::Plist;

/// A certificate with its key in the keychain that can sign code.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    /// The SHA-1 of the certificate, in capital hex digits: how `codesign` is told which.
    pub sha1: String,
    /// What the keychain calls it: `Apple Development: Name (ID)`.
    pub name: String,
}

/// A provisioning profile, as far as choosing one goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// The file, which goes into the app as `embedded.mobileprovision`.
    pub path: PathBuf,
    pub name: String,
    pub uuid: String,
    /// The team's identifier.
    pub team: String,
    /// The identifiers of the apps it covers, with the team's prefix: `TEAM.com.example.app`,
    /// or `TEAM.com.example.*`, or `TEAM.*`.
    pub app_id: String,
    /// What the profile lets an app be signed with.
    pub entitlements: Plist,
    /// The devices it lets the app run on, when it lists them: a store's lists none.
    pub devices: Option<Vec<String>>,
    /// Whether it lets the app run on every device, as an enterprise's does.
    pub all_devices: bool,
    /// Whether a debugger may attach to the app: a development profile.
    pub debuggable: bool,
    /// When it stops being valid, as `2027-01-31T12:00:00Z`.
    pub expires: String,
    /// The SHA-1 of each certificate it names, in capital hex digits.
    pub certificates: Vec<String>,
}

/// What an app is signed with.
#[derive(Debug, Clone, PartialEq)]
pub struct Signing {
    pub identity: Identity,
    pub profile: Profile,
}

/// What the project asks for: `team` and `profile` of `[metadata.ios]`, and the device the
/// app is about to be installed on, when there is one.
#[derive(Debug, Clone, Default)]
pub struct Wanted<'a> {
    pub team: Option<&'a str>,
    /// A profile's name or identifier. A file is read before choosing, and is then the only
    /// profile there is.
    pub profile: Option<&'a str>,
    pub device: Option<&'a str>,
}

fn entry<'a>(list: &'a Plist, key: &str) -> Option<&'a Plist> {
    match list {
        Plist::Dict(entries) => entries.get(key),
        _ => None,
    }
}

fn text<'a>(list: &'a Plist, key: &str) -> Option<&'a str> {
    match entry(list, key) {
        Some(Plist::String(text)) => Some(text),
        Some(Plist::Other(_, text)) => Some(text.trim()),
        _ => None,
    }
}

impl Profile {
    /// The profile in the property list a `.mobileprovision` file holds.
    pub fn from_plist(path: &Path, list: &Plist) -> Result<Profile, String> {
        let entitlements = entry(list, "Entitlements").cloned().ok_or("it has no entitlements")?;
        let app_id = text(&entitlements, "application-identifier")
            .or_else(|| text(&entitlements, "com.apple.application-identifier"))
            .ok_or("it names no app")?
            .to_string();
        let team = match entry(list, "TeamIdentifier") {
            Some(Plist::Array(teams)) => match teams.first() {
                Some(Plist::String(team)) => team.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        let team =
            if team.is_empty() { app_id.split('.').next().unwrap_or("").to_string() } else { team };
        let devices = match entry(list, "ProvisionedDevices") {
            Some(Plist::Array(devices)) => Some(
                devices
                    .iter()
                    .filter_map(|device| match device {
                        Plist::String(udid) => Some(udid.clone()),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        };
        let certificates = match entry(list, "DeveloperCertificates") {
            Some(Plist::Array(certificates)) => certificates
                .iter()
                .filter_map(|certificate| match certificate {
                    Plist::Other(_, encoded) => Some(hex(&sha1(&base64(encoded)))),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        Ok(Profile {
            path: path.to_path_buf(),
            name: text(list, "Name").unwrap_or("").to_string(),
            uuid: text(list, "UUID").unwrap_or("").to_string(),
            team,
            app_id,
            debuggable: entry(&entitlements, "get-task-allow") == Some(&Plist::Bool(true)),
            entitlements,
            devices,
            all_devices: entry(list, "ProvisionsAllDevices") == Some(&Plist::Bool(true)),
            expires: text(list, "ExpirationDate").unwrap_or("").to_string(),
            certificates,
        })
    }

    /// How closely the profile names the app `id`: `None` when it does not cover it, more
    /// for a profile of this very app than for one of a family of them.
    pub fn covers(&self, id: &str) -> Option<usize> {
        let (_, pattern) = self.app_id.split_once('.')?;
        match pattern.strip_suffix('*') {
            Some(start) => id.starts_with(start).then_some(start.len()),
            None => (pattern == id).then_some(usize::MAX),
        }
    }

    /// Whether the profile lets the app run on the device of this identifier.
    pub fn allows(&self, device: &str) -> bool {
        self.all_devices
            || self
                .devices
                .as_ref()
                .is_some_and(|devices| devices.iter().any(|one| one.eq_ignore_ascii_case(device)))
    }
}

/// The identities in what `security find-identity -v -p codesigning` wrote: lines of
/// `  1) 0123..CDEF "Apple Development: Name (ID)"`.
pub fn identities_in(listing: &str) -> Vec<Identity> {
    let mut found: Vec<Identity> = Vec::new();
    for line in listing.lines() {
        let Some((_, rest)) = line.trim().split_once(") ") else { continue };
        let Some((sha1, name)) = rest.split_once(' ') else { continue };
        if sha1.len() != 40 || !sha1.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let identity = Identity {
            sha1: sha1.to_ascii_uppercase(),
            name: name.trim().trim_matches('"').to_string(),
        };
        // the same certificate is listed once for each keychain that has it
        if !found.contains(&identity) {
            found.push(identity);
        }
    }
    found
}

/// The identities of this Mac's keychains that sign code.
pub fn identities() -> Result<Vec<Identity>, String> {
    let out = Command::new("/usr/bin/security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
        .map_err(|e| format!("cannot run security: {e}"))?;
    Ok(identities_in(&String::from_utf8_lossy(&out.stdout)))
}

/// The profile in a `.mobileprovision` file: a signed message with a property list in it,
/// which `security` takes out.
pub fn read_profile(file: &Path) -> Result<Profile, String> {
    let out = Command::new("/usr/bin/security")
        .args(["cms", "-D", "-i"])
        .arg(file)
        .output()
        .map_err(|e| format!("cannot run security: {e}"))?;
    if !out.status.success() {
        return Err(format!("{} is not a provisioning profile", file.display()));
    }
    let list = Plist::from_xml(&String::from_utf8_lossy(&out.stdout))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Profile::from_plist(file, &list).map_err(|e| format!("{}: {e}", file.display()))
}

/// Where Xcode keeps the profiles it made or downloaded: its own directory since Xcode 16,
/// and the one before it.
pub fn profile_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME") else { return Vec::new() };
    let library = Path::new(&home).join("Library");
    vec![
        library.join("Developer").join("Xcode").join("UserData").join("Provisioning Profiles"),
        library.join("MobileDevice").join("Provisioning Profiles"),
    ]
}

/// Every profile on this Mac that can be read.
pub fn profiles() -> Vec<Profile> {
    let mut found = Vec::new();
    for dir in profile_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "mobileprovision"))
            .collect();
        files.sort();
        for file in files {
            if let Ok(profile) = read_profile(&file) {
                found.push(profile);
            }
        }
    }
    found
}

/// The moment `seconds` after 1970 began, as a profile writes its dates: `2027-01-31T12:00:00Z`.
pub fn date(seconds: u64) -> String {
    let days = seconds / 86400;
    let rest = seconds % 86400;
    // civil date from days, after Howard Hinnant's algorithm
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let day_of_era = z.rem_euclid(146097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn now() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    date(seconds)
}

/// The profile and the identity to sign the app `id` with, among those there are, at the
/// moment `now` (as [date] writes one).
///
/// A profile fits when it covers the app, has not run out, names a certificate whose key is
/// in the keychain, is of the team asked for, and lets the app run on the device when one is
/// named. Among those that fit, a development profile goes before a distribution one (the
/// app is to be started and watched), then the one that names the app most closely, then
/// the one that lasts longest.
pub fn choose(
    profiles: &[Profile],
    identities: &[Identity],
    id: &str,
    wanted: &Wanted,
    now: &str,
) -> Result<Signing, String> {
    let asked = |profile: &Profile| match wanted.profile {
        Some(name) => profile.name == name || profile.uuid.eq_ignore_ascii_case(name),
        None => true,
    };
    let of_team = |profile: &Profile| wanted.team.is_none_or(|team| profile.team == team);
    let identity_of = |profile: &Profile| {
        identities.iter().find(|identity| profile.certificates.contains(&identity.sha1))
    };
    let on_device = |profile: &Profile| wanted.device.is_none_or(|device| profile.allows(device));
    let alive = |profile: &Profile| profile.expires.as_str() > now;

    let mut fitting: Vec<(&Profile, &Identity, usize)> = Vec::new();
    for profile in profiles {
        if !asked(profile) || !of_team(profile) || !alive(profile) || !on_device(profile) {
            continue;
        }
        let (Some(closeness), Some(identity)) = (profile.covers(id), identity_of(profile)) else {
            continue;
        };
        fitting.push((profile, identity, closeness));
    }
    fitting.sort_by(|a, b| {
        (b.0.debuggable, b.2, b.0.expires.as_str()).cmp(&(
            a.0.debuggable,
            a.2,
            a.0.expires.as_str(),
        ))
    });
    if let Some((profile, identity, _)) = fitting.first() {
        return Ok(Signing { identity: (*identity).clone(), profile: (*profile).clone() });
    }

    // why not: the first thing asked that leaves no profile standing, after those that
    // narrowed the choice
    let covers = |profile: &Profile| profile.covers(id).is_some();
    let has_key = |profile: &Profile| identity_of(profile).is_some();
    type Fits<'a> = &'a dyn Fn(&Profile) -> bool;
    let steps: [(Fits, String, String); 6] = [
        (&asked, format!("is called `{}`", wanted.profile.unwrap_or("")), String::new()),
        (
            &of_team,
            format!("is of the team {}", wanted.team.unwrap_or("")),
            format!("are of the team {}", wanted.team.unwrap_or("")),
        ),
        (
            &covers,
            format!("covers an app with the identifier `{id}`"),
            format!("cover an app with the identifier `{id}`"),
        ),
        (&alive, "is still valid".to_string(), "are still valid".to_string()),
        (
            &has_key,
            "names a certificate whose key is in the keychain".to_string(),
            "name a certificate whose key is in the keychain".to_string(),
        ),
        (
            &on_device,
            format!("lets the app run on the device {}", wanted.device.unwrap_or("")),
            String::new(),
        ),
    ];
    let mut why = "there is no provisioning profile on this Mac".to_string();
    let mut left: Vec<&Profile> = profiles.iter().collect();
    let mut narrowed: Vec<String> = Vec::new();
    for (fits, one, many) in steps {
        if left.is_empty() {
            break;
        }
        let still: Vec<&Profile> = left.iter().copied().filter(|profile| fits(profile)).collect();
        if still.is_empty() {
            why = if narrowed.is_empty() {
                format!("none of the {} provisioning profiles on this Mac {one}", profiles.len())
            } else {
                format!(
                    "of the provisioning profiles on this Mac that {}, none {one}",
                    narrowed.join(" and ")
                )
            };
        } else if still.len() < left.len() {
            narrowed.push(many);
        }
        left = still;
    }
    Err(format!(
        "cannot sign `{id}` for an iPhone: {why}. Xcode makes a profile for an app when it builds it for a device: \
         `ebe bundle --target ios --export-project` writes the Xcode project, and after one build there `ebe` finds \
         the profile. `team` and `profile` in `[metadata.ios]` choose among several"
    ))
}

/// The profile and the identity to sign the app `id` with, from this Mac's keychains and
/// Xcode's profiles.
pub fn find(id: &str, wanted: &Wanted) -> Result<Signing, String> {
    let identities = identities()?;
    if identities.is_empty() {
        return Err(format!(
            "cannot sign `{id}` for an iPhone: the keychain has no certificate to sign code with. Xcode makes one \
             for an Apple account under Settings, Accounts, Manage Certificates"
        ));
    }
    let profiles = match wanted.profile.map(Path::new).filter(|file| file.is_file()) {
        Some(file) => vec![read_profile(file)?],
        None => profiles(),
    };
    let wanted = Wanted {
        profile: wanted.profile.filter(|name| !Path::new(name).is_file()),
        ..wanted.clone()
    };
    choose(&profiles, &identities, id, &wanted, &now())
}

/// What there is on this Mac to sign an app for an iPhone with, in a few words, for
/// `ebe doctor`: the identities, and the profiles that are valid and name one of them.
pub fn summary() -> Result<String, String> {
    let identities = identities()?;
    if identities.is_empty() {
        return Err("the keychain has no certificate to sign code with; Xcode makes one for an Apple account under \
                    Settings, Accounts, Manage Certificates"
            .to_string());
    }
    let now = now();
    let usable: Vec<Profile> = profiles()
        .into_iter()
        .filter(|profile| profile.expires.as_str() > now.as_str())
        .filter(|profile| {
            identities.iter().any(|identity| profile.certificates.contains(&identity.sha1))
        })
        .collect();
    if usable.is_empty() {
        return Err(format!(
            "{} in the keychain, and no valid provisioning profile that names it; Xcode makes a profile when it builds \
             an app for a device (`ebe bundle --target ios --export-project` writes the project)",
            identities[0].name
        ));
    }
    // the one that signs: the first a usable profile names
    let signer = identities
        .iter()
        .find(|identity| usable.iter().any(|profile| profile.certificates.contains(&identity.sha1)))
        .unwrap_or(&identities[0]);
    let any_app: Vec<&str> = usable
        .iter()
        .filter(|profile| profile.app_id.ends_with(".*"))
        .map(|profile| profile.app_id.as_str())
        .collect();
    Ok(format!(
        "{}; {}{}",
        signer.name,
        if usable.len() == 1 {
            "1 valid profile".to_string()
        } else {
            format!("{} valid profiles", usable.len())
        },
        match any_app.first() {
            Some(pattern) => format!(", one of them for every app named {pattern}"),
            None => ", each for an app of its own".to_string(),
        }
    ))
}

/// The entitlements the app `id` is signed with under `profile`: who it is, by the
/// profile's word, and what the project adds (`entitlements` of `[metadata.ios]`), which
/// the profile has to allow for the phone to take the app.
pub fn entitlements(profile: &Profile, id: &str, own: Option<Plist>) -> Plist {
    let prefix = profile.app_id.split('.').next().unwrap_or(&profile.team);
    let full = format!("{prefix}.{id}");
    let mut list = Plist::dict([
        ("application-identifier", Plist::string(full.clone())),
        ("com.apple.developer.team-identifier", Plist::string(profile.team.clone())),
        ("get-task-allow", Plist::Bool(profile.debuggable)),
    ]);
    if entry(&profile.entitlements, "keychain-access-groups").is_some() {
        list.merge(Plist::dict([("keychain-access-groups", Plist::strings([full.as_str()]))]));
    }
    if let Some(own) = own {
        list.merge(own);
    }
    list
}

/// Sign the app at `app` for a device: the profile goes in beside the program, and
/// `codesign` seals the whole with the identity and the entitlements, which are written to
/// `work` for it.
pub fn sign(
    app: &Path,
    signing: &Signing,
    entitlements: &Plist,
    work: &Path,
) -> Result<(), String> {
    std::fs::copy(&signing.profile.path, app.join("embedded.mobileprovision"))
        .map_err(|e| format!("cannot copy {}: {e}", signing.profile.path.display()))?;
    std::fs::create_dir_all(work).map_err(|e| format!("cannot make {}: {e}", work.display()))?;
    let file = work.join("app.entitlements");
    std::fs::write(&file, entitlements.to_xml())
        .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    let out = Command::new("/usr/bin/codesign")
        .args([
            "--force",
            "--sign",
            &signing.identity.sha1,
            "--timestamp=none",
            "--generate-entitlement-der",
            "--entitlements",
        ])
        .arg(&file)
        .arg(app)
        .output()
        .map_err(|e| format!("cannot run codesign: {e}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "codesign could not sign with `{}`: {}. If the keychain asked whether codesign may use the key, allow it \
             and build again",
            signing.identity.name,
            said.trim()
        ));
    }
    Ok(())
}

/// The bytes a base64 text stands for; what is not of the alphabet (line ends, padding) is
/// passed over.
pub fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// The SHA-1 of `data`: what a certificate goes by in the keychain's listing.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => (b & c | !b & d, 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => (b & c | b & d | c & d, 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (sum, add) in state.iter_mut().zip([a, b, c, d, e]) {
            *sum = sum.wrapping_add(add);
        }
    }
    let mut out = [0u8; 20];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Bytes as capital hex digits.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_and_base64_are_the_known_ones() {
        assert_eq!(hex(&sha1(b"")), "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709");
        assert_eq!(hex(&sha1(b"abc")), "A9993E364706816ABA3E25717850C26C9CD0D89D");
        assert_eq!(
            hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "84983E441C3BD26EBAAE4AA1F95129E5E54670F1"
        );
        // more than one block, and a length that leaves no room for the padding in its block
        assert_eq!(hex(&sha1(&[b'a'; 119])), "EE971065AAA017E0632A8CA6C77BB3BF8B1DFC56");
        assert_eq!(base64("aGVsbG8sIHdvcmxk"), b"hello, world");
        assert_eq!(base64("aGk=\n"), b"hi");
        assert_eq!(base64("\t/+8A\n\tAQ==\n"), [0xff, 0xef, 0x00, 0x01]);
    }

    #[test]
    fn a_moment_is_written_as_a_profile_writes_its_dates() {
        assert_eq!(date(0), "1970-01-01T00:00:00Z");
        assert_eq!(date(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(date(1_796_435_696), "2026-12-05T01:54:56Z");
        assert_eq!(date(4_102_444_799), "2099-12-31T23:59:59Z");
    }

    #[test]
    fn the_keychains_listing_gives_each_identity_once() {
        let listing = "  1) 0123456789ABCDEF0123456789abcdef01234567 \"Apple Development: Ann Example (AB12CD34EF)\"\n  \
                       2) 1111111111111111111111111111111111111111 \"Apple Distribution: Example Ltd (TEAM123456)\"\n  \
                       3) 0123456789ABCDEF0123456789ABCDEF01234567 \"Apple Development: Ann Example (AB12CD34EF)\"\n     \
                       3 valid identities found\n";
        let found = identities_in(listing);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].sha1, "0123456789ABCDEF0123456789ABCDEF01234567");
        assert_eq!(found[0].name, "Apple Development: Ann Example (AB12CD34EF)");
        assert_eq!(found[1].name, "Apple Distribution: Example Ltd (TEAM123456)");
        assert!(identities_in("     0 valid identities found\n").is_empty());
    }

    /// A profile's property list, as `security cms -D` writes one. `certificate` is base64.
    fn profile_xml(
        name: &str,
        app_id: &str,
        expires: &str,
        debuggable: bool,
        devices: Option<&[&str]>,
        certificate: &str,
    ) -> String {
        let devices = match devices {
            Some(devices) => format!(
                "<key>ProvisionedDevices</key><array>{}</array>",
                devices.iter().map(|d| format!("<string>{d}</string>")).collect::<String>()
            ),
            None => String::new(),
        };
        let team = app_id.split('.').next().unwrap();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
             <key>Name</key><string>{name}</string><key>UUID</key><string>uuid-of-{name}</string>\
             <key>TeamIdentifier</key><array><string>{team}</string></array>\
             <key>ExpirationDate</key><date>{expires}</date>{devices}\
             <key>DeveloperCertificates</key><array><data>\n\t{certificate}\n\t</data></array>\
             <key>Entitlements</key><dict><key>application-identifier</key><string>{app_id}</string>\
             <key>get-task-allow</key><{debuggable}/><key>keychain-access-groups</key><array><string>{team}.*</string></array>\
             <key>com.apple.developer.team-identifier</key><string>{team}</string></dict>\
             </dict></plist>"
        )
    }

    fn profile(
        name: &str,
        app_id: &str,
        expires: &str,
        debuggable: bool,
        devices: Option<&[&str]>,
        certificate: &str,
    ) -> Profile {
        let list =
            Plist::from_xml(&profile_xml(name, app_id, expires, debuggable, devices, certificate))
                .unwrap();
        Profile::from_plist(Path::new(&format!("/profiles/{name}.mobileprovision")), &list).unwrap()
    }

    /// The identity of the certificate whose bytes are `text`.
    fn identity(text: &str) -> Identity {
        Identity { sha1: hex(&sha1(text.as_bytes())), name: format!("Apple Development: {text}") }
    }

    // "ann" and "bob" in base64
    const ANN: &str = "YW5u";
    const BOB: &str = "Ym9i";
    const NOW: &str = "2026-12-05T00:00:00Z";
    const LATER: &str = "2027-06-01T00:00:00Z";

    #[test]
    fn a_profile_is_read_from_its_property_list() {
        let one = profile(
            "dev",
            "TEAM123456.com.example.*",
            LATER,
            true,
            Some(&["00008150-AAAA", "00008120-BBBB"]),
            ANN,
        );
        assert_eq!(one.name, "dev");
        assert_eq!(one.uuid, "uuid-of-dev");
        assert_eq!(one.team, "TEAM123456");
        assert_eq!(one.app_id, "TEAM123456.com.example.*");
        assert_eq!(one.expires, LATER);
        assert!(one.debuggable);
        assert_eq!(one.certificates, vec![identity("ann").sha1]);
        assert_eq!(one.devices.as_ref().map(Vec::len), Some(2));
        assert!(one.allows("00008150-aaaa") && !one.allows("00008150-CCCC"));
        // a store's profile names no device
        let store = profile("store", "TEAM123456.com.example.game", LATER, false, None, ANN);
        assert!(!store.debuggable && !store.allows("00008150-AAAA"));
        assert!(Profile::from_plist(Path::new("x"), &Plist::dict([])).is_err());
    }

    #[test]
    fn a_profile_covers_its_app_or_its_family_of_apps() {
        let exact = profile("a", "TEAM123456.com.example.game", LATER, true, None, ANN);
        let family = profile("b", "TEAM123456.com.example.*", LATER, true, None, ANN);
        let any = profile("c", "TEAM123456.*", LATER, true, None, ANN);
        assert_eq!(exact.covers("com.example.game"), Some(usize::MAX));
        assert_eq!(exact.covers("com.example.game2"), None);
        assert_eq!(family.covers("com.example.game"), Some("com.example.".len()));
        assert_eq!(family.covers("org.example.game"), None);
        assert_eq!(any.covers("anything-at-all"), Some(0));
    }

    #[test]
    fn the_profile_that_names_the_app_most_closely_is_chosen() {
        let devices: &[&str] = &["PHONE"];
        let profiles = [
            profile("any", "TEAM123456.*", LATER, true, Some(devices), ANN),
            profile(
                "store",
                "TEAM123456.com.example.game",
                "2028-01-01T00:00:00Z",
                false,
                None,
                ANN,
            ),
            profile("game", "TEAM123456.com.example.game", LATER, true, Some(devices), ANN),
            profile(
                "old",
                "TEAM123456.com.example.game",
                "2026-01-01T00:00:00Z",
                true,
                Some(devices),
                ANN,
            ),
            profile("other", "OTHER00000.com.example.game", LATER, true, Some(devices), BOB),
        ];
        let keys = [identity("ann")];
        let wanted = Wanted::default();
        let signing = choose(&profiles, &keys, "com.example.game", &wanted, NOW).unwrap();
        assert_eq!(
            (signing.profile.name.as_str(), signing.identity.sha1.as_str()),
            ("game", keys[0].sha1.as_str())
        );
        // another app of the team has the wildcard only
        assert_eq!(
            choose(&profiles, &keys, "ebegine-cube", &wanted, NOW).unwrap().profile.name,
            "any"
        );
        // a profile asked for by name or by identifier
        let named = Wanted { profile: Some("any"), ..Wanted::default() };
        assert_eq!(
            choose(&profiles, &keys, "com.example.game", &named, NOW).unwrap().profile.name,
            "any"
        );
        let named = Wanted { profile: Some("UUID-OF-STORE"), ..Wanted::default() };
        assert_eq!(
            choose(&profiles, &keys, "com.example.game", &named, NOW).unwrap().profile.name,
            "store"
        );
        // with both teams' keys, the team says which
        let both = [identity("ann"), identity("bob")];
        let team = Wanted { team: Some("OTHER00000"), ..Wanted::default() };
        assert_eq!(
            choose(&profiles, &both, "com.example.game", &team, NOW).unwrap().profile.name,
            "other"
        );
        // a device the store's profile does not name leaves the development ones
        let phone = Wanted { device: Some("PHONE"), profile: None, team: None };
        assert_eq!(
            choose(&profiles, &keys, "com.example.game", &phone, NOW).unwrap().profile.name,
            "game"
        );
    }

    #[test]
    fn what_stands_in_the_way_of_signing_is_said() {
        let devices: &[&str] = &["PHONE"];
        let profiles = [
            profile("any", "TEAM123456.com.example.*", LATER, true, Some(devices), ANN),
            profile(
                "old",
                "TEAM123456.org.other.*",
                "2026-01-01T00:00:00Z",
                true,
                Some(devices),
                ANN,
            ),
        ];
        let keys = [identity("ann")];
        let says = |id: &str, keys: &[Identity], wanted: &Wanted| {
            choose(&profiles, keys, id, wanted, NOW).unwrap_err()
        };
        let none = Wanted::default();
        assert!(says("net.elsewhere", &keys, &none).contains("none of the 2 provisioning profiles on this Mac covers an app with the identifier `net.elsewhere`"));
        assert!(
            says("org.other.game", &keys, &none)
                .contains("cover an app with the identifier `org.other.game`, none is still valid"),
            "{}",
            says("org.other.game", &keys, &none)
        );
        assert!(
            says("com.example.game", &[identity("bob")], &none)
                .contains("none names a certificate whose key is in the keychain")
        );
        let tablet = Wanted { device: Some("TABLET"), ..Wanted::default() };
        assert!(
            says("com.example.game", &keys, &tablet)
                .contains("none lets the app run on the device TABLET")
        );
        let team = Wanted { team: Some("OTHER00000"), ..Wanted::default() };
        assert!(
            says("com.example.game", &keys, &team).contains(
                "none of the 2 provisioning profiles on this Mac is of the team OTHER00000"
            )
        );
        let named = Wanted { profile: Some("mine"), ..Wanted::default() };
        assert!(says("com.example.game", &keys, &named).contains("is called `mine`"));
        let error = choose(&[], &keys, "com.example.game", &none, NOW).unwrap_err();
        assert!(
            error.contains("there is no provisioning profile on this Mac")
                && error.contains("--export-project")
        );
    }

    #[test]
    fn an_app_is_signed_as_itself_under_a_profile_of_many() {
        let any = profile("any", "TEAM123456.*", LATER, true, None, ANN);
        let list = entitlements(&any, "com.example.game", None);
        assert_eq!(
            entry(&list, "application-identifier"),
            Some(&Plist::string("TEAM123456.com.example.game"))
        );
        assert_eq!(
            entry(&list, "com.apple.developer.team-identifier"),
            Some(&Plist::string("TEAM123456"))
        );
        assert_eq!(entry(&list, "get-task-allow"), Some(&Plist::Bool(true)));
        assert_eq!(
            entry(&list, "keychain-access-groups"),
            Some(&Plist::strings(["TEAM123456.com.example.game"]))
        );
        // the project's own are laid over
        let own = Plist::dict([
            ("com.apple.developer.game-center", Plist::Bool(true)),
            ("get-task-allow", Plist::Bool(false)),
        ]);
        let list = entitlements(&any, "com.example.game", Some(own));
        assert_eq!(entry(&list, "com.apple.developer.game-center"), Some(&Plist::Bool(true)));
        assert_eq!(entry(&list, "get-task-allow"), Some(&Plist::Bool(false)));
    }
}
