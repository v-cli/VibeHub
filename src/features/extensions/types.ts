import type { OperationRisk, ToolArgumentField } from "../../lib/ipc/types";

export type PluginTrust = "built_in" | "trusted" | "untrusted" | "invalid";
export type PluginCompatibility =
  | "compatible"
  | "protocol_too_new"
  | "protocol_too_old"
  | "gui_too_old"
  | "gui_too_new";

export interface PluginCommandInfo {
  name: string;
  title: string;
  description: string;
  readOnly: boolean;
  risk: OperationRisk;
  permissions: string[];
  supportsDryRun: boolean;
  supportsStream: boolean;
  supportsCancel: boolean;
  arguments: ToolArgumentField[];
}

export interface PluginInfo {
  id: string;
  name: string;
  displayName: string;
  version: string;
  protocolVersion: string;
  minimumGuiVersion: string;
  source: string;
  signature: string | null;
  trust: PluginTrust;
  compatibility: PluginCompatibility;
  capabilities: string[];
  permissions: string[];
  dependencies: string[];
  commands: PluginCommandInfo[];
  executableCommands: string[];
  upgradeAdvice: string | null;
}

export type VcRisk = "low" | "medium" | "high" | "critical";
export interface VcExplainRequest {
  command: string;
  projectId?: string;
  providerKeyReference?: string;
}
export interface VcAlternative {
  command: string;
  reason: string;
  risk: VcRisk;
}
export interface VcExplanation {
  summary: string;
  explanation: string[];
  risk: VcRisk;
  impact: string[];
  alternatives: VcAlternative[];
  generatedCommand: string | null;
  requiresPreview: true;
  providerKeyReference: string | null;
}

export type SearchSourceType = "private" | "git" | "snapshot" | "remote";
export interface UnifiedSearchRequest {
  query: string;
  sources: SearchSourceType[];
  page: number;
  pageSize: number;
  includeRemote: boolean;
}
export interface UnifiedSearchResult {
  id: string;
  sourceType: SearchSourceType;
  sourceLabel: string;
  title: string;
  location: string;
  excerpt: string | null;
  privateContentRedacted: boolean;
  permission: "allowed" | "denied";
}
export interface UnifiedSearchPage {
  taskId: string;
  items: UnifiedSearchResult[];
  page: number;
  pageSize: number;
  total: number;
  status: "running" | "completed" | "cancelled";
  privacyBoundary: string;
}
