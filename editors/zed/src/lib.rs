//! Zed extension for Ebe. It starts `ebe lsp` in follow mode or pins it to a worktree setting.

use serde::Deserialize;
use zed::serde_json::{self, Value};
use zed::settings::LspSettings;
use zed_extension_api as zed;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Configuration {
    target: Option<String>,
    features: Vec<String>,
    no_default_features: bool,
}

fn lsp_arguments(settings: Option<&Value>) -> zed::Result<Vec<String>> {
    let mut args = vec!["lsp".into()];
    let Some(configuration) = settings
        .and_then(|settings| settings.get("configuration"))
        .filter(|value| !value.is_null())
    else {
        return Ok(args);
    };
    let Configuration {
        target,
        features,
        no_default_features,
    } = serde_json::from_value(configuration.clone())
        .map_err(|error| format!("invalid lsp.ebe.settings.configuration: {error}"))?;

    // An empty configuration still pins host with the project's default features.
    let target = target
        .as_deref()
        .map(str::trim)
        .filter(|target| !target.is_empty())
        .unwrap_or("host");
    args.extend(["--target".into(), target.into()]);
    for features in features {
        args.extend(["--features".into(), features]);
    }
    if no_default_features {
        args.push("--no-default-features".into());
    }
    Ok(args)
}

struct EbeExtension;

impl zed::Extension for EbeExtension {
    fn new() -> Self {
        EbeExtension
    }

    fn language_server_command(
        &mut self,
        language_server_id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::Command> {
        let settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree)?;
        let args = lsp_arguments(settings.settings.as_ref())?;
        let command = worktree.which("ebe").ok_or_else(|| {
            "the `ebe` executable was not found on PATH; build it with `cargo install --path crates/ebe`"
                .to_string()
        })?;
        Ok(zed::Command {
            command,
            args,
            env: worktree.shell_env(),
        })
    }
}

zed::register_extension!(EbeExtension);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn follows_without_a_pin() {
        for settings in [None, Some(json!({})), Some(json!({"configuration": null}))] {
            assert_eq!(lsp_arguments(settings.as_ref()).unwrap(), ["lsp"]);
        }
    }

    #[test]
    fn passes_the_worktree_pin_as_cli_flags() {
        let settings = json!({"configuration": {
            "target": "ios-sim", "features": ["editor", "extra/fast"], "noDefaultFeatures": true
        }});
        assert_eq!(
            lsp_arguments(Some(&settings)).unwrap(),
            [
                "lsp",
                "--target",
                "ios-sim",
                "--features",
                "editor",
                "--features",
                "extra/fast",
                "--no-default-features"
            ],
        );
        assert_eq!(
            lsp_arguments(Some(&json!({"configuration": {}}))).unwrap(),
            ["lsp", "--target", "host"],
        );
    }

    #[test]
    fn reports_an_invalid_pin() {
        let settings = json!({"configuration": {"features": "editor"}});
        assert!(lsp_arguments(Some(&settings))
            .unwrap_err()
            .contains("lsp.ebe.settings.configuration"));
    }
}
