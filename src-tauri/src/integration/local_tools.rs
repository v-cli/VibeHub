use super::{failure, success, AppState};
use crate::{
    domain::ApiResult,
    services::local_tools::{EnableRequest, Inventory, RunRequest},
};
use serde_json::Value;

impl AppState {
    pub fn draft_workbench_proposal(
        &self,
        request: crate::services::proposals::ProposalRequest,
    ) -> ApiResult<crate::services::proposals::Proposal> {
        use crate::services::proposals::{propose, OfflinePrototype, ProposalContext};
        let catalog = match request.context {
            ProposalContext::VrExclude => Vec::new(),
            ProposalContext::LocalTools => match self.local_tools.proposal_catalog() {
                Ok(catalog) => catalog,
                Err(error) => return failure(error),
            },
        };
        match propose(&OfflinePrototype, &request, &catalog) {
            Ok(draft) => success(draft),
            Err(error) => failure(error),
        }
    }

    pub fn local_tool_inventory(&self) -> ApiResult<Inventory> {
        match self.local_tools.inventory() {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    pub async fn local_tool_review(
        &self,
        request: &EnableRequest,
    ) -> Result<(String, blake3::Hash), crate::error::ApiError> {
        self.local_tools.review(request).await
    }

    pub async fn enable_local_tool(
        &self,
        request: EnableRequest,
        reviewed_binary: blake3::Hash,
    ) -> ApiResult<Inventory> {
        match self
            .local_tools
            .enable(&self.process_runner, request, reviewed_binary)
            .await
        {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    pub fn disable_local_tool(&self, tool_id: &str) -> ApiResult<Inventory> {
        self.local_tools.disable(tool_id);
        self.local_tool_inventory()
    }

    pub fn local_tool_operation_label(
        &self,
        tool_id: &str,
        operation_id: &str,
        digest: &str,
    ) -> Result<String, crate::error::ApiError> {
        self.local_tools
            .operation_label(tool_id, operation_id, digest)
    }

    pub async fn run_local_tool(&self, request: RunRequest) -> ApiResult<Option<LocalOutput>> {
        match self.local_tools.run(&self.process_runner, request).await {
            Ok(value) => success(Some(LocalOutput { value })),
            Err(error) => failure(error),
        }
    }
}

#[derive(Debug, serde::Serialize)]
pub struct LocalOutput {
    pub value: Value,
}
