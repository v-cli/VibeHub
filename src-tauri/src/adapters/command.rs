//! Stable, shell-free command descriptions shared by Git and v-cli adapters.

use super::protocol::{CommandCapability, ToolCapabilities};
use crate::error::{ApiError, ErrorCode};
use crate::services::process_runner::StreamMode;
use crate::services::task::{OperationClass, RiskLevel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub const DEFAULT_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSpec {
    pub tool: String,
    pub operation: String,
    pub risk_level: RiskLevel,
    pub read_only: bool,
    pub arguments_schema: Value,
    pub supports_json: bool,
    pub supports_json_lines: bool,
    pub supports_dry_run: bool,
    pub supports_cancel: bool,
    pub requires_project: bool,
    pub requires_network: bool,
    pub requires_identity: bool,
    pub output_limit: usize,
    pub timeout_ms: u64,
}

impl CommandSpec {
    pub fn from_capability(tool: &str, capability: &CommandCapability) -> Result<Self, ApiError> {
        validate_schema_shape(&capability.arguments_schema)?;
        let extension_bool = |name: &str| {
            capability
                .extensions
                .get(name)
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let risk_level = capability
            .extensions
            .get("riskLevel")
            .and_then(Value::as_str)
            .map(parse_risk)
            .transpose()?
            .unwrap_or(if capability.read_only {
                RiskLevel::Low
            } else {
                RiskLevel::High
            });
        let output_limit = capability
            .extensions
            .get("outputLimit")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(DEFAULT_OUTPUT_LIMIT)
            .clamp(1, DEFAULT_OUTPUT_LIMIT);
        let timeout_ms = capability
            .extensions
            .get("timeoutMs")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(1, 15 * 60 * 1000);
        Ok(Self {
            tool: tool.to_owned(),
            operation: capability.name.clone(),
            risk_level,
            read_only: capability.read_only,
            arguments_schema: capability.arguments_schema.clone(),
            supports_json: true,
            supports_json_lines: capability.supports_stream,
            supports_dry_run: capability.supports_dry_run,
            supports_cancel: capability.supports_cancel,
            requires_project: extension_bool("requiresProject"),
            requires_network: extension_bool("requiresNetwork"),
            requires_identity: extension_bool("requiresIdentity"),
            output_limit,
            timeout_ms,
        })
    }

    pub fn operation_class(&self) -> OperationClass {
        if self.read_only {
            OperationClass::ReadOnly
        } else if self.requires_network {
            OperationClass::Remote
        } else if matches!(self.risk_level, RiskLevel::Critical) {
            OperationClass::Destructive
        } else {
            OperationClass::Write
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compatibility {
    Compatible,
    GuiTooOld { minimum_gui_version: String },
}

pub fn command_specs_from_capabilities(
    capabilities: &ToolCapabilities,
    gui_version: &str,
) -> Result<(Compatibility, Vec<CommandSpec>), ApiError> {
    let compatibility = match capabilities.minimum_gui_version.as_deref() {
        Some(minimum) if version_is_older(gui_version, minimum)? => Compatibility::GuiTooOld {
            minimum_gui_version: minimum.to_owned(),
        },
        _ => Compatibility::Compatible,
    };
    let specs = capabilities
        .commands
        .iter()
        .map(|command| CommandSpec::from_capability(&capabilities.tool, command))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((compatibility, specs))
}

/// Conservative Git operations. More operations must be added explicitly; arbitrary Git args
/// are never exposed through this adapter.
pub trait CommandAdapter: Send + Sync {
    fn tool(&self) -> &str;
    fn command_specs(
        &self,
        gui_version: &str,
    ) -> Result<(Compatibility, Vec<CommandSpec>), ApiError>;
    fn prepare(
        &self,
        spec: &CommandSpec,
        context: PrepareContext<'_>,
    ) -> Result<PreparedCommand, ApiError>;
}

#[derive(Debug, Default)]
pub struct GitCommandAdapter;

impl CommandAdapter for GitCommandAdapter {
    fn tool(&self) -> &str {
        "git"
    }

    fn command_specs(
        &self,
        _gui_version: &str,
    ) -> Result<(Compatibility, Vec<CommandSpec>), ApiError> {
        Ok((Compatibility::Compatible, git_command_specs()))
    }

    fn prepare(
        &self,
        spec: &CommandSpec,
        context: PrepareContext<'_>,
    ) -> Result<PreparedCommand, ApiError> {
        prepare_git_command(spec, context)
    }
}

#[derive(Debug, Clone)]
pub struct FamilyCommandAdapter {
    capabilities: ToolCapabilities,
}

impl FamilyCommandAdapter {
    pub fn new(capabilities: ToolCapabilities) -> Self {
        Self { capabilities }
    }
}

impl CommandAdapter for FamilyCommandAdapter {
    fn tool(&self) -> &str {
        &self.capabilities.tool
    }

    fn command_specs(
        &self,
        gui_version: &str,
    ) -> Result<(Compatibility, Vec<CommandSpec>), ApiError> {
        command_specs_from_capabilities(&self.capabilities, gui_version)
    }

    fn prepare(
        &self,
        spec: &CommandSpec,
        context: PrepareContext<'_>,
    ) -> Result<PreparedCommand, ApiError> {
        if spec.tool != self.capabilities.tool
            || !self
                .capabilities
                .commands
                .iter()
                .any(|command| command.name == spec.operation)
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "The command is not advertised by this tool.",
            ));
        }
        prepare_family_command(spec, context)
    }
}

/// Legacy family tools expose no dynamic command surface. Callers may probe version and
/// capabilities through `adapters::tool`, but execution must remain explicitly unavailable.
#[derive(Debug)]
pub struct LegacyCommandAdapter {
    tool: String,
}

impl LegacyCommandAdapter {
    pub fn new(tool: impl Into<String>) -> Self {
        Self { tool: tool.into() }
    }
}

impl CommandAdapter for LegacyCommandAdapter {
    fn tool(&self) -> &str {
        &self.tool
    }

    fn command_specs(
        &self,
        _gui_version: &str,
    ) -> Result<(Compatibility, Vec<CommandSpec>), ApiError> {
        Ok((Compatibility::Compatible, Vec::new()))
    }

    fn prepare(
        &self,
        _spec: &CommandSpec,
        _context: PrepareContext<'_>,
    ) -> Result<PreparedCommand, ApiError> {
        Err(error(
            ErrorCode::SecurityBlocked,
            "Legacy tool command execution is not explicitly supported.",
        ))
    }
}

pub fn git_command_specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        tool: "git".to_owned(),
        operation: "status".to_owned(),
        risk_level: RiskLevel::Low,
        read_only: true,
        arguments_schema: serde_json::json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        supports_json: false,
        supports_json_lines: false,
        supports_dry_run: false,
        supports_cancel: true,
        requires_project: true,
        requires_network: false,
        requires_identity: false,
        output_limit: 1024 * 1024,
        timeout_ms: 30_000,
    }]
}

#[derive(Debug, Clone)]
pub struct PrepareContext<'a> {
    pub executable: &'a Path,
    pub request_id: Uuid,
    pub arguments: &'a BTreeMap<String, Value>,
    pub cwd: Option<&'a Path>,
    pub dry_run: bool,
    pub has_identity: bool,
    /// Untrusted executables may only be used by the separate read-only discovery probe path.
    pub trusted_executable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedCommand {
    pub request_id: Uuid,
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    pub redacted_preview: String,
    pub cwd: Option<PathBuf>,
    pub stream_mode: StreamMode,
    pub timeout: Duration,
    pub output_limit: usize,
}

pub fn prepare_family_command(
    spec: &CommandSpec,
    context: PrepareContext<'_>,
) -> Result<PreparedCommand, ApiError> {
    validate_context(spec, &context)?;
    let validated = validate_arguments(&spec.arguments_schema, context.arguments)?;
    let mut args = vec![OsString::from(&spec.operation)];
    let mut preview = vec![spec.operation.clone()];
    append_validated_arguments(&mut args, &mut preview, validated);
    if context.dry_run {
        args.push("--dry-run".into());
        preview.push("--dry-run".to_owned());
    }
    args.extend([
        OsString::from("--request-id"),
        OsString::from(context.request_id.to_string()),
        OsString::from("--non-interactive"),
        OsString::from("--no-color"),
    ]);
    preview.extend([
        "--request-id".to_owned(),
        context.request_id.to_string(),
        "--non-interactive".to_owned(),
        "--no-color".to_owned(),
    ]);
    if spec.supports_json_lines {
        args.push("--json-lines".into());
        preview.push("--json-lines".to_owned());
    } else if spec.supports_json {
        args.push("--json".into());
        preview.push("--json".to_owned());
    }
    Ok(prepared(spec, context, args, preview))
}

pub fn prepare_git_command(
    spec: &CommandSpec,
    context: PrepareContext<'_>,
) -> Result<PreparedCommand, ApiError> {
    validate_context(spec, &context)?;
    validate_arguments(&spec.arguments_schema, context.arguments)?;
    let (args, preview) = match spec.operation.as_str() {
        "status" => (
            vec!["status".into(), "--porcelain=v2".into(), "--branch".into()],
            vec![
                "status".to_owned(),
                "--porcelain=v2".to_owned(),
                "--branch".to_owned(),
            ],
        ),
        _ => {
            return Err(error(
                ErrorCode::InvalidArgument,
                "Unsupported Git operation.",
            ))
        }
    };
    Ok(prepared(spec, context, args, preview))
}

fn prepared(
    spec: &CommandSpec,
    context: PrepareContext<'_>,
    args: Vec<OsString>,
    preview: Vec<String>,
) -> PreparedCommand {
    PreparedCommand {
        request_id: context.request_id,
        executable: context.executable.to_path_buf(),
        args,
        redacted_preview: format!("{} {}", context.executable.display(), preview.join(" ")),
        cwd: context.cwd.map(Path::to_path_buf),
        stream_mode: if spec.supports_json_lines {
            StreamMode::JsonLines
        } else if spec.supports_json {
            StreamMode::Json
        } else {
            StreamMode::RawText
        },
        timeout: Duration::from_millis(spec.timeout_ms),
        output_limit: spec.output_limit,
    }
}

fn validate_context(spec: &CommandSpec, context: &PrepareContext<'_>) -> Result<(), ApiError> {
    if !context.trusted_executable {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Untrusted executables are restricted to read-only discovery probes.",
        ));
    }
    if !spec.read_only
        && matches!(spec.risk_level, RiskLevel::High | RiskLevel::Critical)
        && !spec.supports_dry_run
        && !context.dry_run
    {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "A dangerous command without dry-run support is blocked by policy.",
        ));
    }
    if context.dry_run && !spec.supports_dry_run {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Dry-run is not supported.",
        ));
    }
    if spec.requires_project && context.cwd.is_none() {
        return Err(error(
            ErrorCode::PathInvalid,
            "A project directory is required.",
        ));
    }
    if spec.requires_identity && !context.has_identity {
        return Err(error(ErrorCode::AuthRequired, "An identity is required."));
    }
    Ok(())
}

#[derive(Debug)]
struct ValidatedArgument {
    name: String,
    value: Value,
    sensitive: bool,
}

fn validate_arguments(
    schema: &Value,
    arguments: &BTreeMap<String, Value>,
) -> Result<Vec<ValidatedArgument>, ApiError> {
    validate_schema_shape(schema)?;
    let object = schema.as_object().expect("validated object schema");
    let properties = object
        .get("properties")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let required = object
        .get("required")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    for name in &required {
        if !arguments.contains_key(*name) {
            return Err(argument_error(name, "is required"));
        }
    }
    if object.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
        if let Some(name) = arguments
            .keys()
            .find(|name| !properties.contains_key(*name))
        {
            return Err(argument_error(name, "is not allowed"));
        }
    }
    let mut validated = Vec::new();
    for (name, value) in arguments {
        let property = properties
            .get(name)
            .ok_or_else(|| argument_error(name, "is not declared by the command schema"))?;
        validate_value(name, value, property)?;
        validated.push(ValidatedArgument {
            name: name.clone(),
            value: value.clone(),
            sensitive: property
                .get("x-sensitive")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    Ok(validated)
}

fn validate_value(name: &str, value: &Value, property: &Value) -> Result<(), ApiError> {
    let kind = property
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("string");
    let type_matches = match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "array" => value.is_array(),
        _ => false,
    };
    if !type_matches {
        return Err(argument_error(name, "has the wrong type"));
    }
    if let Some(choices) = property.get("enum").and_then(Value::as_array) {
        if !choices.contains(value) {
            return Err(argument_error(name, "is not an allowed value"));
        }
    }
    if let Some(text) = value.as_str() {
        if text.contains('\0') {
            return Err(argument_error(name, "contains a NUL byte"));
        }
        if property.get("format").and_then(Value::as_str) == Some("path")
            && !Path::new(text).is_absolute()
        {
            return Err(argument_error(name, "must be an absolute path"));
        }
    }
    if let Some(values) = value.as_array() {
        let item_schema = property.get("items").unwrap_or(&Value::Null);
        for item in values {
            validate_value(name, item, item_schema)?;
        }
    }
    Ok(())
}

fn append_validated_arguments(
    args: &mut Vec<OsString>,
    preview: &mut Vec<String>,
    arguments: Vec<ValidatedArgument>,
) {
    for argument in arguments {
        let flag = format!("--{}", camel_to_kebab(&argument.name));
        match argument.value {
            Value::Bool(true) => {
                args.push(flag.clone().into());
                preview.push(flag);
            }
            Value::Bool(false) | Value::Null => {}
            Value::Array(values) => {
                for value in values {
                    push_pair(args, preview, &flag, scalar(&value), argument.sensitive);
                }
            }
            value => push_pair(args, preview, &flag, scalar(&value), argument.sensitive),
        }
    }
}

fn push_pair(
    args: &mut Vec<OsString>,
    preview: &mut Vec<String>,
    flag: &str,
    value: String,
    sensitive: bool,
) {
    args.push(flag.into());
    args.push(value.clone().into());
    preview.push(flag.to_owned());
    preview.push(if sensitive { "***".to_owned() } else { value });
}

fn scalar(value: &Value) -> String {
    value
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| value.to_string())
}

fn validate_schema_shape(schema: &Value) -> Result<(), ApiError> {
    if !schema.is_object() || schema.get("type").and_then(Value::as_str) != Some("object") {
        return Err(error(
            ErrorCode::ProtocolMismatch,
            "Command argumentsSchema must describe an object.",
        ));
    }
    if schema
        .get("properties")
        .is_some_and(|properties| !properties.is_object())
    {
        return Err(error(
            ErrorCode::ProtocolMismatch,
            "Command schema properties must be an object.",
        ));
    }
    Ok(())
}

fn parse_risk(value: &str) -> Result<RiskLevel, ApiError> {
    match value {
        "low" => Ok(RiskLevel::Low),
        "medium" => Ok(RiskLevel::Medium),
        "high" => Ok(RiskLevel::High),
        "critical" => Ok(RiskLevel::Critical),
        _ => Err(error(
            ErrorCode::ProtocolMismatch,
            "Unknown command risk level.",
        )),
    }
}

fn version_is_older(current: &str, minimum: &str) -> Result<bool, ApiError> {
    fn parts(version: &str) -> Option<Vec<u64>> {
        let core = version.split(['-', '+']).next()?;
        core.split('.').map(|part| part.parse().ok()).collect()
    }
    let current =
        parts(current).ok_or_else(|| error(ErrorCode::InvalidArgument, "Invalid GUI version."))?;
    let minimum = parts(minimum)
        .ok_or_else(|| error(ErrorCode::ProtocolMismatch, "Invalid minimumGuiVersion."))?;
    for index in 0..current.len().max(minimum.len()) {
        let left = current.get(index).copied().unwrap_or(0);
        let right = minimum.get(index).copied().unwrap_or(0);
        if left != right {
            return Ok(left < right);
        }
    }
    Ok(false)
}

fn camel_to_kebab(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_ascii_uppercase() {
            output.push('-');
            output.push(character.to_ascii_lowercase());
        } else if character == '_' {
            output.push('-');
        } else {
            output.push(character);
        }
    }
    output
}

fn argument_error(name: &str, reason: &str) -> ApiError {
    let mut details = BTreeMap::new();
    details.insert("argument".to_owned(), Value::String(name.to_owned()));
    ApiError {
        code: ErrorCode::InvalidArgument,
        message: format!("Command argument {name} {reason}."),
        retryable: false,
        details: Some(details),
    }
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

    fn spec(schema: Value) -> CommandSpec {
        CommandSpec {
            tool: "vr".to_owned(),
            operation: "push".to_owned(),
            risk_level: RiskLevel::High,
            read_only: false,
            arguments_schema: schema,
            supports_json: true,
            supports_json_lines: false,
            supports_dry_run: true,
            supports_cancel: true,
            requires_project: true,
            requires_network: true,
            requires_identity: true,
            output_limit: DEFAULT_OUTPUT_LIMIT,
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }

    fn context<'a>(arguments: &'a BTreeMap<String, Value>) -> PrepareContext<'a> {
        PrepareContext {
            executable: Path::new("/trusted/vr"),
            request_id: Uuid::nil(),
            arguments,
            cwd: Some(Path::new("/tmp/project with spaces 🚀")),
            dry_run: true,
            has_identity: true,
            trusted_executable: true,
        }
    }

    #[test]
    fn validates_arguments_and_redacts_sensitive_preview_without_changing_argv() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "remoteName": {"type": "string", "enum": ["origin", "mirror-🚀"]},
                "token": {"type": "string", "x-sensitive": true},
                "sourcePath": {"type": "string", "format": "path"}
            },
            "required": ["remoteName", "token"],
            "additionalProperties": false
        });
        let temp = tempfile::tempdir().unwrap();
        let path = temp
            .path()
            .join("project 🚀 space")
            .to_string_lossy()
            .into_owned();
        let arguments = BTreeMap::from([
            (
                "remoteName".to_owned(),
                Value::String("mirror-🚀".to_owned()),
            ),
            ("token".to_owned(), Value::String("secret value".to_owned())),
            ("sourcePath".to_owned(), Value::String(path.clone())),
        ]);
        let command = prepare_family_command(&spec(schema), context(&arguments)).unwrap();
        let args = command
            .args
            .iter()
            .map(|value| value.to_string_lossy())
            .collect::<Vec<_>>();
        assert!(args.iter().any(|value| value == "secret value"));
        assert!(args.iter().any(|value| value == &path));
        assert!(!command.redacted_preview.contains("secret value"));
        assert!(command.redacted_preview.contains("***"));
        assert!(args.iter().any(|value| value == "--request-id"));
        assert!(args.iter().any(|value| value == "--non-interactive"));
        assert!(args.iter().any(|value| value == "--no-color"));
    }

    #[test]
    fn blocks_injection_as_unknown_argument_and_never_builds_shell_text() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {"remote": {"type": "string"}},
            "additionalProperties": false
        });
        let arguments = BTreeMap::from([("; rm -rf /".to_owned(), Value::String("x".to_owned()))]);
        assert_eq!(
            prepare_family_command(&spec(schema), context(&arguments))
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn blocks_untrusted_executable_and_dangerous_command_without_dry_run() {
        let schema =
            serde_json::json!({"type":"object","properties":{},"additionalProperties":false});
        let arguments = BTreeMap::new();
        let mut command_spec = spec(schema);
        let mut request = context(&arguments);
        request.trusted_executable = false;
        assert_eq!(
            prepare_family_command(&command_spec, request)
                .unwrap_err()
                .code,
            ErrorCode::SecurityBlocked
        );

        command_spec.supports_dry_run = false;
        let mut request = context(&arguments);
        request.dry_run = false;
        assert_eq!(
            prepare_family_command(&command_spec, request)
                .unwrap_err()
                .code,
            ErrorCode::SecurityBlocked
        );
    }

    #[test]
    fn checks_minimum_gui_version_and_capability_defaults() {
        let capabilities = ToolCapabilities {
            protocol_version: "1.0".to_owned(),
            tool: "vr".to_owned(),
            tool_version: "2.0.0".to_owned(),
            commands: vec![CommandCapability {
                name: "status".to_owned(),
                read_only: true,
                supports_dry_run: false,
                supports_stream: true,
                supports_cancel: true,
                arguments_schema: serde_json::json!({"type":"object","properties":{}}),
                extensions: BTreeMap::new(),
            }],
            dependencies: vec![],
            minimum_gui_version: Some("0.2.0".to_owned()),
            extensions: BTreeMap::new(),
        };
        let (compatibility, specs) =
            command_specs_from_capabilities(&capabilities, "0.1.0").unwrap();
        assert!(matches!(compatibility, Compatibility::GuiTooOld { .. }));
        assert_eq!(specs[0].risk_level, RiskLevel::Low);
        assert!(specs[0].supports_json_lines);
    }
}
