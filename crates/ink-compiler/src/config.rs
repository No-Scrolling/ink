use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppConfig {
    name: String,
    package: String,
    #[serde(default = "default_version")]
    version: String,
    #[serde(default = "default_version_code")]
    version_code: u32,
    signing: Option<SigningConfig>,
    lightos: Option<LightOsConfig>,
    network: Option<NetworkConfig>,
    background: Option<BackgroundConfig>,
    overlays: Option<OverlaysConfig>,
    auth: Option<AuthConfig>,
    tool_manager: Option<ToolManagerConfig>,
    #[serde(default)]
    capabilities: Vec<crate::Capability>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SigningConfig {
    keystore: PathBuf,
    key_alias: String,
    certificate_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LightOsConfig {
    #[serde(default = "default_light_server")]
    server: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NetworkConfig {
    #[serde(default)]
    allow_cleartext: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackgroundConfig {
    entry: PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlaysConfig {
    entry: PathBuf,
    #[serde(default)]
    host: OverlayHost,
}

/// Where overlay windows attach.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum OverlayHost {
    /// Android's "Display over other apps" windows, kept by a foreground service.
    #[default]
    Application,
    /// Windows from Ink's accessibility service, which also appear above the lock screen.
    Accessibility,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthConfig {
    redirect_uri: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolManagerConfig {
    title: String,
    folders: Vec<ToolManagerFolder>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ToolManagerFolder {
    label: String,
    path: String,
    header_text: Option<String>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    show_hidden_files: bool,
}

impl ToolManagerConfig {
    fn validate(&self) -> Result<()> {
        anyhow::ensure!(!self.title.trim().is_empty(), "tool_manager.title must not be empty");
        anyhow::ensure!(!self.folders.is_empty(), "tool_manager.folders must not be empty");
        let mut paths = std::collections::BTreeSet::new();
        for folder in &self.folders {
            anyhow::ensure!(!folder.label.trim().is_empty(), "Tool Manager labels must not be empty");
            let path = &folder.path;
            anyhow::ensure!(!path.is_empty() && path != "." && path != ".."
                && !path.contains(['/', '\\', '\0']), "Tool Manager paths must be single relative segments without traversal");
            anyhow::ensure!(paths.insert(path), "Duplicate Tool Manager path: {path}");
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct ReleaseSigning {
    pub keystore: PathBuf,
    pub key_alias: String,
    pub certificate_sha256: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedConfig {
    pub(crate) name: String,
    pub(crate) package: String,
    pub(crate) version: String,
    pub(crate) version_code: u32,
    pub(crate) source: PathBuf,
    pub(crate) android_resources: PathBuf,
    pub(crate) signing: Option<ReleaseSigning>,
    pub(crate) light_server: String,
    pub(crate) capabilities: Vec<crate::Capability>,
    pub(crate) worker_entry: Option<PathBuf>,
    pub(crate) overlay_entry: Option<PathBuf>,
    pub(crate) auth_redirect_uri: Option<String>,
    pub(crate) tool_manager: Option<ToolManagerConfig>,
}

impl ResolvedConfig {
    pub(crate) fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let config: AppConfig =
            toml::from_str(&text).with_context(|| format!("could not parse {}", path.display()))?;
        let directory = path.parent().expect("a canonical config path has a parent");
        validate(&config)?;
        let mut capabilities = config.capabilities;
        if config.tool_manager.is_some() {
            capabilities.push(crate::Capability::LightSdkToolManager);
        }
        if let Some(overlays) = &config.overlays {
            capabilities.push(match overlays.host {
                OverlayHost::Application => crate::Capability::OverlaysApplication,
                OverlayHost::Accessibility => crate::Capability::OverlaysAccessibilityService,
            });
        }
        if config.network.as_ref().is_some_and(|network| network.allow_cleartext) {
            capabilities.push(crate::Capability::NetworkCleartext);
        }

        Ok(Self {
            name: config.name,
            package: config.package,
            version: config.version,
            version_code: config.version_code,
            capabilities,
            tool_manager: config.tool_manager,
            auth_redirect_uri: config.auth.map(|auth| auth.redirect_uri),
            worker_entry: config
                .background
                .map(|background| directory.join(background.entry)),
            overlay_entry: config.overlays.map(|overlays| directory.join(overlays.entry)),
            source: directory.join("app"),
            android_resources: directory.join(".ink/android/res"),
            signing: config.signing.map(|signing| ReleaseSigning {
                keystore: directory.join(signing.keystore),
                key_alias: signing.key_alias,
                certificate_sha256: signing.certificate_sha256,
            }),
            light_server: config
                .lightos
                .map_or_else(default_light_server, |lightos| lightos.server),
        })
    }
}

fn validate(config: &AppConfig) -> Result<()> {
    if let Some(tool_manager) = &config.tool_manager {
        tool_manager.validate()?;
    }
    if let Some(auth) = &config.auth {
        let scheme = auth.redirect_uri.split_once(':').map(|(scheme, _)| scheme).unwrap_or("");
        if scheme.is_empty() || scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
            || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
        {
            anyhow::bail!("auth.redirect_uri must use an app-specific URI scheme");
        }
    }
    if let Some(lightos) = &config.lightos
        && (!lightos.server.split('.').all(valid_package_segment) || !lightos.server.contains('.'))
    {
        anyhow::bail!("lightos.server must be a dotted Android application ID");
    }
    if config.name.trim().is_empty() {
        anyhow::bail!("name must not be empty");
    }
    if config.version.trim().is_empty() {
        anyhow::bail!("version must not be empty");
    }
    if config.version_code == 0 {
        anyhow::bail!("version_code must be greater than zero");
    }
    if !config.package.split('.').all(valid_package_segment) || !config.package.contains('.') {
        anyhow::bail!(
            "package {:?} is invalid; use a dotted Android application ID such as com.example.app",
            config.package
        );
    }
    if let Some(signing) = &config.signing
        && signing.key_alias.trim().is_empty()
    {
        anyhow::bail!("signing.key_alias must not be empty");
    }
    Ok(())
}

fn valid_package_segment(segment: &str) -> bool {
    let mut characters = segment.chars();
    characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

fn default_version_code() -> u32 {
    1
}

fn default_light_server() -> String {
    "com.lightos".to_owned()
}
