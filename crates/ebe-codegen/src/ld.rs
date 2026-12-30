//! Running the system linker without the C compiler driver, on macOS.
//!
//! `cc` costs a link about 13 ms before the linker starts: `/usr/bin/cc` is a shim that asks
//! `xcrun` where Xcode is, and the clang driver then works out the linker's arguments (the
//! SDK, the platform version, `-lSystem`, the compiler runtime). Those arguments are the
//! same for every link of a process, so the driver is asked once, with `-###`, for the
//! command it would run, and later links run that command with their own inputs put in.
//!
//! Whatever the driver would do differently is left to the driver: inputs that are not
//! plain linker inputs, a driver that prints nothing usable, or a link that fails (whose
//! message is then the driver's own) all go through `cc` as before. `EBE_LINK_DRIVER=cc`
//! turns this off; `EBE_LINK_DRIVER=ld` never falls back, for testing.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

const OUTPUT: &str = "/ebe-link-output";
const INPUTS: &str = "/ebe-link-inputs";

/// The linker command the driver runs, split where a link's own output and inputs go.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Template {
    linker: String,
    /// Before `-o <output>`.
    head: Vec<String>,
    /// Between the output and the inputs (`-L` paths the driver adds).
    middle: Vec<String>,
    /// After the inputs: the system library and the compiler runtime.
    tail: Vec<String>,
}

impl Template {
    /// The command for one link: `inputs` are linker arguments already.
    pub(crate) fn command(&self, output: &Path, inputs: &[String]) -> Command {
        let mut cmd = Command::new(&self.linker);
        cmd.args(&self.head).arg("-o").arg(output).args(&self.middle).args(inputs).args(&self.tail);
        cmd
    }

    /// The resolved linker executable path.
    pub(crate) fn linker(&self) -> &str {
        &self.linker
    }

    /// The `-arch` and `-platform_version` arguments from `head`, for partial links (`ld -r`).
    pub(crate) fn platform_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.head.len() {
            if self.head[i] == "-arch" && i + 1 < self.head.len() {
                out.extend([self.head[i].clone(), self.head[i + 1].clone()]);
                i += 2;
            } else if self.head[i] == "-platform_version" && i + 3 < self.head.len() {
                out.extend([
                    self.head[i].clone(),
                    self.head[i + 1].clone(),
                    self.head[i + 2].clone(),
                    self.head[i + 3].clone(),
                ]);
                i += 4;
            } else {
                i += 1;
            }
        }
        out
    }
}

/// What the driver said, by driver and arguments.
type Templates = HashMap<(String, Vec<String>), Option<Template>>;

/// The template for links that the driver gets `driver_args` for (the target and what to
/// make), asked of `cc` once per process and set of arguments.
pub(crate) fn template(cc: &str, driver_args: &[String]) -> Option<Template> {
    if std::env::var("EBE_LINK_DRIVER").is_ok_and(|v| v == "cc") {
        return None;
    }
    static TEMPLATES: Mutex<Option<Templates>> = Mutex::new(None);
    let key = (cc.to_string(), driver_args.to_vec());
    if let Some(found) = TEMPLATES.lock().unwrap().get_or_insert_default().get(&key) {
        return found.clone();
    }
    let out = Command::new(cc)
        .args(driver_args)
        .args(["-###", "-o", OUTPUT])
        .arg(format!("-Wl,{INPUTS}"))
        .output()
        .ok()
        .filter(|out| out.status.success());
    let made = out.and_then(|out| parse(&String::from_utf8_lossy(&out.stderr)));
    TEMPLATES.lock().unwrap().get_or_insert_default().insert(key, made.clone());
    made
}

/// The linker command in what `cc -###` printed: its last line that names the output.
fn parse(text: &str) -> Option<Template> {
    let line = text.lines().rev().find(|line| line.contains(OUTPUT) && line.contains(INPUTS))?;
    let words = quoted_words(line)?;
    let (linker, rest) = words.split_first()?;
    let output = rest.windows(2).position(|pair| pair[0] == "-o" && pair[1] == OUTPUT)?;
    let inputs = rest.iter().position(|word| word == INPUTS)?;
    if inputs < output + 2 {
        return None;
    }
    let linker_name = Path::new(linker).file_name()?.to_string_lossy().into_owned();
    if !linker_name.starts_with("ld") {
        return None;
    }
    Some(Template {
        linker: linker.clone(),
        head: rest[..output].to_vec(),
        middle: rest[output + 2..inputs].to_vec(),
        tail: rest[inputs + 1..].to_vec(),
    })
}

/// The words of a line that clang printed with `-###`: each in double quotes, with `\"`
/// and `\\` escaped.
fn quoted_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut chars = line.trim().chars();
    loop {
        match chars.next() {
            None => return Some(words),
            Some(' ') => continue,
            Some('"') => {
                let mut word = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => word.push(chars.next()?),
                        c => word.push(c),
                    }
                }
                words.push(word);
            }
            Some(_) => return None,
        }
    }
}

/// The driver's arguments for a link as the linker's own, or `None` for one that only the
/// driver understands.
pub(crate) fn linker_args(driver: &[String]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut words = driver.iter();
    while let Some(word) = words.next() {
        if let Some(list) = word.strip_prefix("-Wl,") {
            out.extend(list.split(',').map(str::to_string));
        } else if word == "-Xlinker" || word == "-framework" || word == "-weak_framework" {
            let next = words.next()?;
            if word != "-Xlinker" {
                out.push(word.clone());
            }
            out.push(next.clone());
        } else if word == "-pthread" {
            // threads are in libSystem
        } else if (word.starts_with("-l") || word.starts_with("-L") || word.starts_with("-F"))
            && word.len() > 2
        {
            out.push(word.clone());
        } else if !word.starts_with('-') {
            // an object, an archive or a library to link
            out.push(word.clone());
        } else {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_line_splits_around_the_output_and_the_inputs() {
        let line = r#" "/X/ld" "-demangle" "-arch" "arm64" "-o" "/ebe-link-output" "-L/usr/local/lib" "/ebe-link-inputs" "-lSystem" "/X/lib/a b.a""#;
        let template = parse(&format!("Apple clang\nTarget: arm64\n{line}\n")).unwrap();
        assert_eq!(template.linker, "/X/ld");
        assert_eq!(template.head, ["-demangle", "-arch", "arm64"]);
        assert_eq!(template.middle, ["-L/usr/local/lib"]);
        assert_eq!(template.tail, ["-lSystem", "/X/lib/a b.a"]);
    }

    #[test]
    fn escaped_quotes_stay_in_their_word() {
        assert_eq!(quoted_words(r#""a\"b" "c\\d""#).unwrap(), ["a\"b", "c\\d"]);
        assert_eq!(quoted_words("unquoted"), None);
    }

    #[test]
    fn only_plain_linker_inputs_are_translated() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            linker_args(&args(&[
                "a.o",
                "-lz",
                "-L/x",
                "-framework",
                "Cocoa",
                "-Wl,-w,-rpath,/y",
                "-pthread"
            ])),
            Some(args(&["a.o", "-lz", "-L/x", "-framework", "Cocoa", "-w", "-rpath", "/y"]))
        );
        assert_eq!(linker_args(&args(&["-fsanitize=address"])), None);
    }
}
