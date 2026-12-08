import createClient from "openapi-fetch";

import type { components, paths } from "../gen/api";

type Schemas = components["schemas"];

export type HealthResponse = Schemas["HealthResponse"];
export type EntityView = Schemas["EntityView"];
export type EntitiesResponse = Schemas["EntitiesResponse"];
export type ObservedTrait = Schemas["ObservedTrait"];
export type Lease = Schemas["Lease"];
export type LeasePriority = Schemas["LeasePriority"];
export type TraitKind = Schemas["TraitKind"];
export type TemperatureUnit = Schemas["TemperatureUnit"];
export type ValueQuality = Schemas["ValueQuality"];
export type ExplainReport = Schemas["ExplainReport"];
export type TraitExplanation = Schemas["TraitExplanation"];
export type AcquireLeaseRequest = Schemas["AcquireLeaseRequest"];
export type MutationResponse = Schemas["MutationResponse"];
export type DashboardPage = Schemas["DashboardPage"];
export type DashboardSection = Schemas["DashboardSection"];
export type DashboardWidget = Schemas["DashboardWidget"];
export type DiscoveredDevice = Schemas["DiscoveredDevice"];
export type DriverHealth = Schemas["DriverHealth"];
export type DriverStatus = Schemas["DriverStatus"];
export type KernelEvent = Schemas["KernelEvent"];
export type TraceSpan = Schemas["TraceSpan"];
export type ConfigCommit = Schemas["ConfigCommit"];
export type ConfigHistoryResponse = Schemas["ConfigHistoryResponse"];
export type GitMode = Schemas["GitMode"];
export type RollbackResponse = Schemas["RollbackResponse"];
export type AgentAutonomy = Schemas["AgentAutonomy"];
export type AgentStatusResponse = Schemas["AgentStatusResponse"];
export type AgentMessage = Schemas["AgentMessage"];
export type AgentToolCallRecord = Schemas["AgentToolCallRecord"];
export type AgentSessionSummary = Schemas["AgentSessionSummary"];
export type AgentSessionDetail = Schemas["AgentSessionDetail"];
export type AgentSessionsResponse = Schemas["AgentSessionsResponse"];
export type AgentRunAcceptedResponse = Schemas["AgentRunAcceptedResponse"];
export type ActiveAgentRun = Schemas["ActiveAgentRun"];
export type AgentStreamEvent = Schemas["AgentStreamEvent"];
export type ActiveToolCall = Schemas["ActiveToolCall"];
export type ActiveToolStatus = Schemas["ActiveToolStatus"];
export type AgentMessagePart = Schemas["AgentMessagePart"];
export type AgentAttachment = Schemas["AgentAttachment"];
export type AgentModelsResponse = Schemas["AgentModelsResponse"];
export type SendAgentMessageRequest = Schemas["SendAgentMessageRequest"];
export type ConfigProposalStatus = Schemas["ConfigProposalStatus"];
export type AgentConfigProposal = Schemas["AgentConfigProposal"];
export type ApplyProposalRequest = Schemas["ApplyProposalRequest"];
export type ApplyProposalResponse = Schemas["ApplyProposalResponse"];
export type AuthPrincipal = Schemas["AuthPrincipal"];
export type AuthStatusResponse = Schemas["AuthStatusResponse"];
export type UserRecord = Schemas["UserRecord"];
export type UserRole = Schemas["UserRole"];
export type CreateUserRequest = Schemas["CreateUserRequest"];
export type UpdateUserRequest = Schemas["UpdateUserRequest"];
export type ApiKeyRecord = Schemas["ApiKeyRecord"];
export type CreateApiKeyRequest = Schemas["CreateApiKeyRequest"];
export type CreatedApiKey = Schemas["CreatedApiKey"];
export type MatterBridgeStatus = Schemas["MatterBridgeStatus"];
export type MatterEndpoint = Schemas["MatterEndpoint"];
export type MatterPairingInfo = Schemas["MatterPairingInfo"];
export type AutomationFile = Schemas["AutomationFile"];
export type AutomationTrigger = Schemas["AutomationTrigger"];
export type TraitMeta = Schemas["TraitMeta"];
export type ScheduledChange = Schemas["ScheduledChange"];
export type ScheduledTransition = Schemas["ScheduledTransition"];
export type EntityScheduledChange = Schemas["EntityScheduledChange"];
export type ConfigFileKind = Schemas["ConfigFileKind"];
export type ConfigFileSummary = Schemas["ConfigFileSummary"];
export type ConfigCommitDiff = Schemas["ConfigCommitDiff"];
export type ConfigDiffFile = Schemas["ConfigDiffFile"];
export type WriteConfigFileRequest = Schemas["WriteConfigFileRequest"];
export type WriteConfigOutcome = Schemas["WriteConfigOutcome"];
export type CommitMessageRequest = Schemas["CommitMessageRequest"];
export type CommitMessageResponse = Schemas["CommitMessageResponse"];
export type DiscoveryDraftRequest = Schemas["DiscoveryDraftRequest"];
export type DiscoveryDraftResponse = Schemas["DiscoveryDraftResponse"];
export type SecretRecord = Schemas["SecretRecord"];
export type ConfiguredIntegration = Schemas["ConfiguredIntegration"];
export type DiscoveredAppleTv = Schemas["DiscoveredAppleTv"];
export type NestDiscoveredDevice = Schemas["NestDiscoveredDevice"];

export const api = createClient<paths>({ baseUrl: "/" });

/** A failed kernel request, with the HTTP status and the kernel's reason. */
export class ApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

function describe(error: unknown, response: Response): string {
  if (typeof error === "string" && error.trim() !== "") {
    return error;
  }
  if (typeof error === "object" && error !== null) {
    for (const key of ["message", "error", "detail"]) {
      const value: unknown = Reflect.get(error, key);
      if (typeof value === "string" && value !== "") {
        return value;
      }
    }
  }
  if (response.status === 0 || response.status >= 502) {
    return "The kernel isn't responding. Check that domusd is running.";
  }
  return `${response.status} ${response.statusText}`.trim();
}

/** Returns a request's data, or throws an {@link ApiError}. */
export async function unwrap<T>(
  request: Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<T> {
  const { data, error, response } = await request;
  if (!response.ok || data === undefined) {
    throw new ApiError(response.status, describe(error, response));
  }
  return data;
}

export function errorMessage(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return "Something went wrong talking to the kernel.";
}
