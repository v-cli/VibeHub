//! Strict VibeVersion adapter layered on the shared family CLI protocol.

use crate::adapters::command::{
    command_specs_from_capabilities, prepare_family_command, CommandSpec, Compatibility,
    PrepareContext, PreparedCommand,
};
use crate::adapters::protocol::ToolCapabilities;
use crate::error::{ApiError, ErrorCode};
use crate::services::task::RiskLevel;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const VV_OPERATIONS: [&str; 6] = ["init", "save", "list", "show", "diff", "restore"];

#[derive(Debug, Clone)]
pub struct VvAdapter {
    capabilities: ToolCapabilities,
    specs: BTreeMap<String, CommandSpec>,
}

impl VvAdapter {
    pub fn from_capabilities(
        capabilities: ToolCapabilities,
        gui_version: &str,
    ) -> Result<(Compatibility, Self), ApiError> {
        if capabilities.tool != "vv" {
            return Err(error(
                ErrorCode::ProtocolMismatch,
                "VibeVersion capabilities identified a different tool.",
            ));
        }
        let (compatibility, mut specs) =
            command_specs_from_capabilities(&capabilities, gui_version)?;
        // init/save only write the isolated snapshot store. They do not modify the Git workspace.
        // Restore remains high/critical and preview-only in this task.
        for spec in &mut specs {
            if matches!(spec.operation.as_str(), "init" | "save")
                && matches!(spec.risk_level, RiskLevel::High)
            {
                spec.risk_level = RiskLevel::Medium;
            }
        }
        let advertised = specs
            .iter()
            .map(|spec| spec.operation.as_str())
            .collect::<BTreeSet<_>>();
        let missing = VV_OPERATIONS
            .iter()
            .filter(|operation| !advertised.contains(**operation))
            .copied()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(error_with_detail(
                ErrorCode::ProtocolMismatch,
                "VibeVersion does not advertise the required snapshot operations.",
                "missingOperations",
                Value::Array(
                    missing
                        .into_iter()
                        .map(|v| Value::String(v.to_owned()))
                        .collect(),
                ),
            ));
        }

        let restore = specs
            .iter()
            .find(|spec| spec.operation == "restore")
            .unwrap();
        let has_impact_preview = restore
            .arguments_schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| {
                properties.contains_key("impactPreview") || properties.contains_key("previewToken")
            });
        if !restore.supports_dry_run || !has_impact_preview {
            return Err(error(
                ErrorCode::ProtocolMismatch,
                "VibeVersion restore must support dry-run and an impact preview token.",
            ));
        }

        let specs = specs
            .into_iter()
            .map(|spec| (spec.operation.clone(), spec))
            .collect();
        Ok((
            compatibility,
            Self {
                capabilities,
                specs,
            },
        ))
    }

    pub fn tool_version(&self) -> &str {
        &self.capabilities.tool_version
    }

    pub fn spec(&self, operation: &str) -> Result<&CommandSpec, ApiError> {
        self.specs.get(operation).ok_or_else(|| {
            error(
                ErrorCode::InvalidArgument,
                "Unsupported VibeVersion operation.",
            )
        })
    }

    pub fn prepare(
        &self,
        operation: &str,
        context: PrepareContext<'_>,
    ) -> Result<PreparedCommand, ApiError> {
        if operation == "restore" && !context.dry_run {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "Snapshot restore execution is reserved for the confirmed restore workflow.",
            ));
        }
        let spec = self.spec(operation)?;
        let command = prepare_family_command(spec, context)?;
        // `--project` is mandatory at the vv protocol boundary, not merely implied by cwd.
        if !command.args.iter().any(|arg| arg == "--project") {
            return Err(error(
                ErrorCode::InvalidArgument,
                "VibeVersion commands require an explicit project argument.",
            ));
        }
        Ok(command)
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

fn error_with_detail(
    code: ErrorCode,
    message: impl Into<String>,
    key: &str,
    value: Value,
) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable: false,
        details: Some(BTreeMap::from([(key.to_owned(), value)])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::protocol::CommandCapability;

    fn capabilities(restore_dry_run: bool, restore_preview: bool) -> ToolCapabilities {
        ToolCapabilities {
            protocol_version: "1.0".to_owned(),
            tool: "vv".to_owned(),
            tool_version: "1.2.0".to_owned(),
            commands: VV_OPERATIONS
                .iter()
                .map(|name| CommandCapability {
                    name: (*name).to_owned(),
                    read_only: matches!(*name, "list" | "show" | "diff"),
                    supports_dry_run: *name == "restore" && restore_dry_run,
                    supports_stream: matches!(*name, "save" | "diff" | "restore"),
                    supports_cancel: true,
                    arguments_schema: serde_json::json!({
                        "type": "object",
                        "properties": {
                            "project": {"type": "string", "format": "path"},
                            "impactPreview": if *name == "restore" && restore_preview {
                                serde_json::json!({"type": "string"})
                            } else {
                                serde_json::json!({"type": "boolean"})
                            }
                        },
                        "additionalProperties": false
                    }),
                    extensions: BTreeMap::from([("requiresProject".to_owned(), Value::Bool(true))]),
                })
                .collect(),
            dependencies: vec![],
            minimum_gui_version: Some("0.1.0".to_owned()),
            extensions: BTreeMap::new(),
        }
    }

    #[test]
    fn rejects_restore_without_dry_run_or_impact_preview() {
        assert_eq!(
            VvAdapter::from_capabilities(capabilities(false, true), "0.1.0")
                .unwrap_err()
                .code,
            ErrorCode::ProtocolMismatch
        );
        let mut missing_preview = capabilities(true, false);
        missing_preview
            .commands
            .iter_mut()
            .find(|command| command.name == "restore")
            .unwrap()
            .arguments_schema["properties"]
            .as_object_mut()
            .unwrap()
            .remove("impactPreview");
        assert_eq!(
            VvAdapter::from_capabilities(missing_preview, "0.1.0")
                .unwrap_err()
                .code,
            ErrorCode::ProtocolMismatch
        );
    }
}
