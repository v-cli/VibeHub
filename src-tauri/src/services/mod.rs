//! Application services. Services orchestrate domain logic and adapters.

pub mod advanced_sync;
pub mod automation;
pub mod command_orchestrator;
pub mod confirmation;
pub mod task;
pub mod task_worker;

pub mod tool_registry;
pub mod transform_workflow;

// Keep the public module path while naming its implementation after the adapter.
#[path = "keyring.rs"]
pub mod credentials;
pub mod diff;
pub mod git_advanced;
pub mod git_identity;
pub mod git_network;
pub mod git_remote;
pub mod local_tools;

pub mod workbench;
pub mod workspace;

pub mod watcher;

pub mod process_runner;
pub mod proposals;
pub mod recovery_worker;
pub mod release;

pub mod manifest_recovery;
pub mod pre_sync_snapshot;
pub mod project_index;
pub mod safe_write;
pub mod snapshot;
pub mod snapshot_catalog;
pub mod sync_apply;
pub mod sync_lock;
pub mod sync_plan;
pub mod sync_reconcile;
pub mod sync_recovery;
pub mod write_readiness;
