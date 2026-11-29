//! Tool Plugin manifest validation and trust policy.

use crate::error::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const PLUGIN_MANIFEST_VERSION: u32 = 1;
pub const GUI_PROTOCOL_MAJOR: u64 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginTrust {
    BuiltIn,
    Trusted,
    Untrusted,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSourceKind {
    BuiltIn,
    User,
    Managed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSource {
    pub kind: PluginSourceKind,
    pub location: String,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub signer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCommand {
    pub name: String,
    pub description: String,
    pub read_only: bool,
    pub risk: String,
    pub arguments_schema: Value,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub supports_dry_run: bool,
    #[serde(default)]
    pub supports_stream: bool,
    #[serde(default)]
    pub supports_cancel: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolPluginManifest {
    pub manifest_version: u32,
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub protocol_version: String,
    pub minimum_gui_version: String,
    #[serde(default)]
    pub maximum_gui_version: Option<String>,
    pub executable: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    pub source: PluginSource,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCompatibility {
    Compatible,
    ProtocolTooNew,
    ProtocolTooOld,
    GuiTooOld,
    GuiTooNew,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedPlugin {
    pub manifest: ToolPluginManifest,
    pub trust: PluginTrust,
    pub compatibility: PluginCompatibility,
    pub executable_commands: Vec<String>,
    #[serde(default)]
    pub upgrade_advice: Option<String>,
}

pub fn parse_and_validate_manifest(
    bytes: &[u8],
    gui_version: &str,
    trusted_sources: &BTreeSet<String>,
) -> Result<ValidatedPlugin, ApiError> {
    if bytes.len() > 256 * 1024 {
        return Err(error(
            ErrorCode::OutputLimitExceeded,
            "Plugin manifest is too large.",
        ));
    }
    let manifest: ToolPluginManifest = serde_json::from_slice(bytes).map_err(|_| {
        error(
            ErrorCode::MalformedOutput,
            "Plugin manifest is not valid JSON.",
        )
    })?;
    validate_manifest(manifest, gui_version, trusted_sources)
}

pub fn validate_manifest(
    manifest: ToolPluginManifest,
    gui_version: &str,
    trusted_sources: &BTreeSet<String>,
) -> Result<ValidatedPlugin, ApiError> {
    if manifest.manifest_version != PLUGIN_MANIFEST_VERSION {
        return Err(error(
            ErrorCode::ProtocolMismatch,
            "Unsupported plugin manifest version.",
        ));
    }
    if !valid_tool_name(&manifest.name)
        || manifest.display_name.trim().is_empty()
        || !valid_version(&manifest.version)
        || !valid_version(&manifest.minimum_gui_version)
        || manifest.executable.trim().is_empty()
        || manifest.executable.contains('/')
        || manifest.executable.contains('\\')
    {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Plugin manifest identity is invalid.",
        ));
    }
    let protocol_major = version_major(&manifest.protocol_version).ok_or_else(|| {
        error(
            ErrorCode::MalformedOutput,
            "Plugin protocol version must use MAJOR.MINOR form.",
        )
    })?;
    let compatibility = if protocol_major > GUI_PROTOCOL_MAJOR {
        PluginCompatibility::ProtocolTooNew
    } else if protocol_major < GUI_PROTOCOL_MAJOR {
        PluginCompatibility::ProtocolTooOld
    } else if version_is_older(gui_version, &manifest.minimum_gui_version)? {
        PluginCompatibility::GuiTooOld
    } else if manifest
        .maximum_gui_version
        .as_deref()
        .is_some_and(|maximum| version_is_older(maximum, gui_version).unwrap_or(false))
    {
        PluginCompatibility::GuiTooNew
    } else {
        PluginCompatibility::Compatible
    };

    let allowed_permissions: BTreeSet<&str> = [
        "project.read_metadata",
        "project.read_content",
        "snapshot.read_metadata",
        "repository.read_metadata",
        "network.provider",
        "keyring.reference",
    ]
    .into_iter()
    .collect();
    if manifest
        .permissions
        .iter()
        .chain(
            manifest
                .commands
                .iter()
                .flat_map(|command| &command.permissions),
        )
        .any(|permission| !allowed_permissions.contains(permission.as_str()))
    {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Plugin requests a permission outside the fixed host allowlist.",
        ));
    }

    let mut names = BTreeSet::new();
    for command in &manifest.commands {
        if !valid_tool_name(&command.name)
            || !names.insert(command.name.as_str())
            || !matches!(
                command.risk.as_str(),
                "read_only" | "reversible_write" | "remote_change" | "destructive"
            )
            || !command.arguments_schema.is_object()
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "Plugin command declaration is invalid.",
            ));
        }
        if !command.read_only && !command.supports_dry_run {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "Writable plugin commands must support dry-run.",
            ));
        }
    }

    let trust = match manifest.source.kind {
        PluginSourceKind::BuiltIn => PluginTrust::BuiltIn,
        PluginSourceKind::Managed
            if manifest.source.signature.is_some()
                && trusted_sources.contains(&manifest.source.location) =>
        {
            PluginTrust::Trusted
        }
        _ => PluginTrust::Untrusted,
    };
    let executable_commands = if compatibility != PluginCompatibility::Compatible {
        Vec::new()
    } else if matches!(trust, PluginTrust::BuiltIn | PluginTrust::Trusted) {
        manifest
            .commands
            .iter()
            .map(|command| command.name.clone())
            .collect()
    } else {
        manifest
            .commands
            .iter()
            .filter(|command| command.read_only && is_safe_probe(&command.name))
            .map(|command| command.name.clone())
            .collect()
    };
    let upgrade_advice = match compatibility {
        PluginCompatibility::Compatible => None,
        PluginCompatibility::ProtocolTooNew => {
            Some("Upgrade VibeHub to a version supporting this plugin protocol.".into())
        }
        PluginCompatibility::ProtocolTooOld => Some("Upgrade the plugin to protocol 1.x.".into()),
        PluginCompatibility::GuiTooOld => Some(format!(
            "Upgrade VibeHub to {} or later.",
            manifest.minimum_gui_version
        )),
        PluginCompatibility::GuiTooNew => {
            Some("Upgrade the plugin for this VibeHub version.".into())
        }
    };
    Ok(ValidatedPlugin {
        manifest,
        trust,
        compatibility,
        executable_commands,
        upgrade_advice,
    })
}

fn is_safe_probe(name: &str) -> bool {
    matches!(name, "version" | "capabilities" | "doctor" | "probe")
}

fn valid_tool_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '-' | '_' | '.')
        })
}

fn valid_version(value: &str) -> bool {
    version_parts(value).is_some()
}

fn version_major(value: &str) -> Option<u64> {
    let (major, minor) = value.split_once('.')?;
    if major.is_empty()
        || minor.is_empty()
        || !major.chars().all(|c| c.is_ascii_digit())
        || !minor.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    major.parse().ok()
}

fn version_parts(value: &str) -> Option<Vec<u64>> {
    let core = value.split(['-', '+']).next()?;
    let parts = core
        .split('.')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (parts.len() >= 2).then_some(parts)
}

fn version_is_older(found: &str, required: &str) -> Result<bool, ApiError> {
    let found = version_parts(found)
        .ok_or_else(|| error(ErrorCode::InvalidArgument, "GUI version is invalid."))?;
    let required = version_parts(required).ok_or_else(|| {
        error(
            ErrorCode::InvalidArgument,
            "Manifest GUI version is invalid.",
        )
    })?;
    let width = found.len().max(required.len());
    Ok((0..width)
        .map(|index| {
            (
                *found.get(index).unwrap_or(&0),
                *required.get(index).unwrap_or(&0),
            )
        })
        .find(|(left, right)| left != right)
        .is_some_and(|(left, right)| left < right))
}

fn error(code: ErrorCode, message: impl Into<String>) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable: false,
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> ToolPluginManifest {
        ToolPluginManifest {
            manifest_version: 1,
            name: "third-party-tool".into(),
            display_name: "Third Party Tool".into(),
            version: "1.2.0".into(),
            protocol_version: "1.0".into(),
            minimum_gui_version: "0.1.0".into(),
            maximum_gui_version: None,
            executable: "third-party-tool".into(),
            capabilities: vec!["doctor".into()],
            commands: vec![PluginCommand {
                name: "doctor".into(),
                description: "Safe diagnostics".into(),
                read_only: true,
                risk: "read_only".into(),
                arguments_schema: serde_json::json!({"type":"object"}),
                permissions: vec!["project.read_metadata".into()],
                supports_dry_run: false,
                supports_stream: true,
                supports_cancel: true,
            }],
            permissions: vec![],
            dependencies: vec![],
            source: PluginSource {
                kind: PluginSourceKind::User,
                location: "/plugins/example".into(),
                signature: None,
                signer: None,
            },
            extensions: BTreeMap::new(),
        }
    }

    #[test]
    fn valid_third_party_manifest_is_untrusted_and_probe_only() {
        let plugin = validate_manifest(manifest(), "0.1.0", &BTreeSet::new()).unwrap();
        assert_eq!(plugin.trust, PluginTrust::Untrusted);
        assert_eq!(plugin.executable_commands, vec!["doctor"]);
    }

    #[test]
    fn malicious_permission_and_writable_without_dry_run_are_blocked() {
        let mut value = manifest();
        value.permissions.push("tauri.shell.execute".into());
        assert_eq!(
            validate_manifest(value, "0.1.0", &BTreeSet::new())
                .unwrap_err()
                .code,
            ErrorCode::SecurityBlocked
        );
        let mut value = manifest();
        value.commands[0].name = "delete".into();
        value.commands[0].read_only = false;
        value.commands[0].risk = "destructive".into();
        assert_eq!(
            validate_manifest(value, "0.1.0", &BTreeSet::new())
                .unwrap_err()
                .code,
            ErrorCode::SecurityBlocked
        );
    }

    #[test]
    fn incompatible_manifest_returns_upgrade_advice_and_no_commands() {
        let mut value = manifest();
        value.protocol_version = "2.0".into();
        let plugin = validate_manifest(value, "0.1.0", &BTreeSet::new()).unwrap();
        assert_eq!(plugin.compatibility, PluginCompatibility::ProtocolTooNew);
        assert!(plugin.executable_commands.is_empty());
        assert!(plugin.upgrade_advice.is_some());
    }
}
