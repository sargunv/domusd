import "@typespec/http";
import "@typespec/openapi";
import "@typespec/sse";
import "@typespec/events";
import "@typespec/streams";
import "@typespec/http/streams";

using TypeSpec.Http;
using TypeSpec.OpenAPI;
using TypeSpec.SSE;
using TypeSpec.Events;

// NOTE — v0 API evolution policy:
// During the v0 epoch, breaking changes to this schema are welcome whenever
// they keep the API cleaner. Do NOT add backwards-compatibility shims,
// deprecated aliases, or fallback fields yet.
//
// The `/api/v1` prefix, the `HealthResponse` handshake (`api_version`,
// `min_client_version`), and the optional `X-Domusd-Client` request header
// (e.g. `domusd-android/1.2.3 (Android 16)`, logged on the request span) are
// lightweight scaffolding for a future v1.0, when self-hosted servers and
// store-updated mobile apps will skew in both directions.
@service(#{ title: "domusd Kernel API" })
@info(#{ version: "0.1.0" })
namespace Domusd;

enum GitMode {
  embedded,
  remote,
  readonly,
}

enum TemperatureUnit {
  C,
  F,
}

enum TraitKind {
  switchable,
  dimmable,
  color_temp,
  color_rgb,
  contact_sensor,
  button,
  air_quality,
  media_player,
  climate,
  energy_meter,
  sensor,
  binary_sensor,
  trigger_only,
  number,
  select,
}

enum ValueQuality {
  ok,
  stale,
  unavailable,
}

enum LeasePriority {
  automation,
  agent,
  manual,
}

enum DriverStatus {
  healthy,
  degraded,
  auth_expired,
  unreachable,
}

model HealthResponse {
  status: string;
  version: string;

  /** Monotonic wire-contract version; frozen to additive-only evolution at v1.0. */
  api_version: int32;

  /** Minimum client version required by this server, or null when unenforced (v0). */
  min_client_version: string | null;

  home_name: string;
  temperature_unit: TemperatureUnit;
  git_mode: GitMode;
  uptime_seconds: int64;
  entities_count: int32;
  automations_count: int32;
  dashboards_count: int32;
}

model ObservedTrait {
  value: Record<unknown>;
  quality: ValueQuality;
  last_reported: utcDateTime;
  last_changed: utcDateTime;
  source_driver: string;
}

model Lease {
  id: string;
  entity_id: string;
  trait_kind: TraitKind;
  owner: string;
  priority: LeasePriority;
  desired: Record<unknown>;
  reason: string;
  acquired_at: utcDateTime;
  expires_at?: utcDateTime | null;
  trace_id?: string | null;
}

model ScheduledChange {
  entity_id: string;
  desired: Record<unknown>;
  reason: string;
}

model ScheduledTransition {
  at: utcDateTime;
  changes: ScheduledChange[];
}

model EntityScheduledChange {
  automation: string;
  at: utcDateTime;
  desired: Record<unknown>;
  reason: string;
}

model TraitMeta {
  default?: unknown;
  min?: float64 | null;
  max?: float64 | null;
  step?: float64 | null;
  unit?: string | null;
  options?: string[];
}

model ButtonTrigger {
  kind: "button";
  entity_id: string;
}

model LeaseExpiredTrigger {
  kind: "lease_expired";
  entity_id: string;
  owner?: string | null;
}

model ActionTrigger {
  kind: "action";
  name: string;
}

@discriminated(#{ envelope: "none", discriminatorPropertyName: "kind" })
union AutomationTrigger {
  button: ButtonTrigger,
  lease_expired: LeaseExpiredTrigger,
  action: ActionTrigger,
}

model EntityView {
  id: string;
  name: string;
  room: string;
  tags: string[];
  declared_traits: TraitKind[];
  observed: Record<ObservedTrait>;
  active_leases: Lease[];
  matter_expose: boolean;
  is_virtual?: boolean;
  trait_meta?: Record<TraitMeta>;
  automation_wants: Record<unknown>;
  next_scheduled?: EntityScheduledChange | null;
  schedule_readers?: string[];
  schedule_upcoming?: ScheduledTransition[];
  trigger_actions?: string[];
}

model EntitiesResponse {
  entities: EntityView[];
  rooms: Record<string>;
  temperature_unit: TemperatureUnit;
}

model TraitExplanation {
  trait_kind: TraitKind;
  observed?: ObservedTrait | null;
  winning_lease?: Lease | null;
  suppressed_leases: Lease[];
  converged: boolean;
}

model ExplainReport {
  entity_id: string;
  room: string;
  traits: TraitExplanation[];
  evaluated_at: utcDateTime;
}

model AcquireLeaseRequest {
  owner: string;
  priority: LeasePriority;
  desired: Record<unknown>;
  reason: string;
  ttl_seconds?: int64 | null;
}

model CommandFailure {
  entity_id: string;
  driver: string;

  /** Why the driver couldn't deliver the command, e.g. its device is offline. */
  error: string;
}

model MutationResponse {
  events_recorded: int32;
  commands_emitted: int32;
  trace_id: string;

  /**
   * Commands a driver couldn't deliver. The lease still stands, so the entity
   * changes once the device is back; clients say so rather than wait for it.
   */
  command_failures: CommandFailure[];
}

model InvokeActionRequest {
  args?: Record<unknown>;
}

model ActionInvokeResult {
  action: string;
  handled_by: string[];
  immediate_actions: int32;
  delayed_actions: int32;
  trace_id: string;
}

model DashboardWidget {
  type: string;
  label?: string | null;
  scene?: string | null;
  action?: string | null;
  args?: Record<unknown>;
  entity_id?: string | null;
  room_id?: string | null;
  title?: string | null;
  entity_ids?: string[];
  metrics?: string[];
}

model DashboardSection {
  title: string;
  layout?: string | null;
  columns?: int32 | null;
  widgets: DashboardWidget[];
}

model DashboardPage {
  id: string;
  title: string;
  sections: DashboardSection[];
}

model DashboardsResponse {
  dashboards: DashboardPage[];
}

model AutomationFile {
  name: string;
  path: string;
  source: string;
  enabled: boolean;
  scheduled: boolean;
  clock: boolean;
  on: AutomationTrigger[];
  reads: string[];
  writes: string[];
  upcoming: ScheduledTransition[];
  updated_at?: utcDateTime | null;
  updated_by?: string | null;
}

model AutomationsResponse {
  automations: AutomationFile[];
}

model SetAutomationEnabledRequest {
  enabled: boolean;
}

model AutomationStateResponse {
  name: string;
  enabled: boolean;
  updated_at: utcDateTime;
  updated_by: string;
}

model DiscoveredDevice {
  driver: string;
  external_id: string;
  name: string;
  manufacturer?: string | null;
  `model`?: string | null;
  suggested_traits: TraitKind[];
  first_seen: utcDateTime;
  last_seen: utcDateTime;
}

model DiscoveryResponse {
  devices: DiscoveredDevice[];
}

model DiscoveryDraftRequest {
  driver: string;
  external_id: string;
  room?: string | null;
  entity_id?: string | null;
  target_path?: string | null;
}

model DiscoveryDraftResponse {
  path: string;
  entity_id: string;
  content: string;
}

model DriverHealth {
  driver: string;
  status: DriverStatus;
  message?: string | null;
  last_seen: utcDateTime;
}

model DriversResponse {
  drivers: DriverHealth[];
}

model KernelEvent {
  id: string;
  trace_id: string;
  timestamp: utcDateTime;
  payload: Record<unknown>;
}

model EventsResponse {
  events: KernelEvent[];
}

model TraceSpan {
  trace_id: string;
  span_id: string;
  parent_span_id?: string | null;
  name: string;
  entity_id?: string | null;
  started_at: utcDateTime;
  duration_us: int64;
  status: string;
  attributes: Record<unknown>;
}

model TracesResponse {
  spans: TraceSpan[];
}

model MetricPoint {
  entity_id: string;
  metric_name: string;
  timestamp: utcDateTime;
  value: float64;
}

model MetricsResponse {
  points: MetricPoint[];
}

model ConfigCommit {
  hash: string;
  timestamp: string;
  author: string;
  message: string;
}

model ConfigHistoryResponse {
  mode: GitMode;
  commits: ConfigCommit[];
}

enum ConfigFileKind {
  config,
  topology,
  automation,
  dashboard,
  other,
}

model ConfigFileSummary {
  path: string;
  kind: ConfigFileKind;
  bytes: int64;
}

model ConfigFilesResponse {
  files: ConfigFileSummary[];
}

model ConfigFileContent {
  path: string;
  content: string;
}

model WriteConfigFileRequest {
  path: string;
  content: string;
  commit_message?: string | null;
}

model CommitMessageRequest {
  path: string;
  content: string;
}

model CommitMessageResponse {
  message: string;
  generated: boolean;
}

model WriteConfigOutcome {
  applied: boolean;
  proposal_id?: string | null;
  path: string;
  commit_message?: string | null;
  commit_hash?: string | null;
  simulation_actions: int32;
  simulation_errors: string[];
  summary: string;
  diff?: string | null;
  proposed_content?: string | null;
}

model ConfigDiffFile {
  path: string;
  old_content: string;
  new_content: string;
}

model ConfigCommitDiff {
  hash: string;
  timestamp: string;
  author: string;
  message: string;
  patch: string;
  files: ConfigDiffFile[];
}

enum AgentAutonomy {
  direct,
  propose,
}

model AgentStatusResponse {
  enabled: boolean;
  `model`?: string | null;
  autonomy: AgentAutonomy;
}

model AgentToolCallRecord {
  tool: string;
  arguments: Record<unknown>;
  result: string;
  ok: boolean;
}

model AgentReasoningPart {
  type: "reasoning";
  text: string;
}

model AgentToolCallPart {
  type: "tool_call";
  id: string;
  tool: string;
  arguments: Record<unknown>;
  status: ActiveToolStatus;
  result?: string | null;
}

model AgentTextPart {
  type: "text";
  text: string;
}

@discriminated(#{ envelope: "none", discriminatorPropertyName: "type" })
union AgentMessagePart {
  reasoning: AgentReasoningPart,
  tool_call: AgentToolCallPart,
  text: AgentTextPart,
}

model AgentAttachment {
  name?: string | null;
  media_type: string;
  data_base64: string;
}

model AgentMessage {
  id: string;
  role: string;
  content: string;
  thinking: string;
  tool_calls: AgentToolCallRecord[];
  parts: AgentMessagePart[];
  attachments?: AgentAttachment[];
  created_at: utcDateTime;
}

enum ActiveToolStatus {
  running,
  ok,
  error,
}

model ActiveToolCall {
  id: string;
  tool: string;
  arguments: Record<unknown>;
  status: ActiveToolStatus;
  result?: string | null;
}

model ActiveAgentRun {
  session_id: string;
  started_at: utcDateTime;
  thinking: string;
  text: string;
  tool_calls: ActiveToolCall[];
  parts: AgentMessagePart[];
}

/** First event on every connection: the run so far, or why it isn't running. */
model AgentStreamSnapshot {
  type: "snapshot";
  running: boolean;
  active_run?: ActiveAgentRun;
  last_error?: string;
}

model AgentStreamRunStarted {
  type: "run_started";
  session_id: string;
  started_at: utcDateTime;
}

model AgentStreamThinkingDelta {
  type: "thinking_delta";
  text: string;
}

model AgentStreamToolCallStarted {
  type: "tool_call_started";
  id: string;
  tool: string;
  arguments: Record<unknown>;
}

model AgentStreamToolCallFinished {
  type: "tool_call_finished";
  id: string;
  tool: string;
  ok: boolean;
  result: string;
}

model AgentStreamTextDelta {
  type: "text_delta";
  text: string;
}

model AgentStreamRunCompleted {
  type: "run_completed";
  message: AgentMessage;
}

model AgentStreamRunFailed {
  type: "run_failed";
  error: string;
}

model AgentStreamRunCancelled {
  type: "run_cancelled";
}

/**
 * Events on `GET /api/v1/agent/sessions/{id}/stream`. Each SSE frame's
 * `event:` field is the variant name and its `data:` is this JSON object, whose
 * `type` repeats the variant name. The server closes the stream after a
 * terminal event, or right after the snapshot when no run is in flight.
 */
@events
@discriminated(#{ envelope: "none", discriminatorPropertyName: "type" })
union AgentStreamEvent {
  snapshot: AgentStreamSnapshot,
  run_started: AgentStreamRunStarted,
  thinking_delta: AgentStreamThinkingDelta,
  tool_call_started: AgentStreamToolCallStarted,
  tool_call_finished: AgentStreamToolCallFinished,
  text_delta: AgentStreamTextDelta,
  @terminalEvent run_completed: AgentStreamRunCompleted,
  @terminalEvent run_failed: AgentStreamRunFailed,
  @terminalEvent run_cancelled: AgentStreamRunCancelled,
}

/** Raw `text/event-stream` body. Each operation documents its event union. */
#suppress "@typespec/openapi3/streams-not-supported" "We emit OpenAPI 3.1 so every client generator can read the spec; the event union is still a named schema."
scalar ServerSentEvents extends string;

// Same as `TypeSpec.SSE.SSEStream`, but with a body type we own so the
// OpenAPI 3.1 "no itemSchema" warning can be suppressed. Emitting 3.2.0
// instead restores the per-event `itemSchema`.
/** A Server-Sent Events stream. */
model EventStream<Events extends Reflection.Union> is Http.Streams.HttpStream<
  Events,
  "text/event-stream",
  ServerSentEvents
>;

model AgentSessionSummary {
  id: string;
  title: string;
  created_at: utcDateTime;
  updated_at: utcDateTime;
  message_count: int32;
  running: boolean;
}

model AgentSessionsResponse {
  sessions: AgentSessionSummary[];
}

model AgentSessionDetail {
  id: string;
  title: string;
  created_at: utcDateTime;
  updated_at: utcDateTime;
  messages: AgentMessage[];
  running: boolean;
  active_run?: ActiveAgentRun | null;
  last_error?: string | null;
}

model AgentModelsResponse {
  default_model?: string | null;
  models: string[];
  effort_levels: string[];
}

model CreateAgentSessionRequest {
  title?: string | null;
}

model RenameAgentSessionRequest {
  title: string;
}

model RenameAgentSessionResponse {
  id: string;
  title: string;
}

model DeleteAgentSessionResponse {
  deleted: boolean;
}

model SendAgentMessageRequest {
  content: string;
  `model`?: string | null;
  reasoning_effort?: string | null;
  autonomy?: AgentAutonomy | null;
  attachments?: AgentAttachment[];
}

enum ConfigProposalStatus {
  pending,
  applied,
  dismissed,
}

model AgentConfigProposal {
  id: string;
  path: string;
  commit_message: string;
  old_content: string;
  new_content: string;
  simulation_actions: int64;
  status: ConfigProposalStatus;
  commit_hash?: string | null;
  created_at: string;
  resolved_at?: string | null;
  current_matches_base: boolean;
}

model ApplyProposalRequest {
  session_id?: string | null;
  `model`?: string | null;
  reasoning_effort?: string | null;
  autonomy?: AgentAutonomy | null;
}

model ApplyProposalResponse {
  proposal: AgentConfigProposal;
  outcome: WriteConfigOutcome;
  continuation?: AgentRunAcceptedResponse | null;
}

model AgentRunAcceptedResponse {
  session_id: string;
  running: boolean;
  user_message: AgentMessage;
}

model CancelAgentRunResponse {
  cancelled: boolean;
}

model MatterPairingInfo {
  manual_code: string;
  qr_payload: string;
  discriminator: int32;
  passcode: int32;
  vendor_id: int32;
  product_id: int32;
}

model MatterEndpoint {
  endpoint_id: int32;
  entity_id: string;
  name: string;
  room: string;
  device_type: string;
  device_type_id: int32;
}

model MatterBridgeStatus {
  enabled: boolean;
  listening: boolean;
  port: int32;
  device_name: string;
  commissioned_fabrics: int32;
  commissioning_open: boolean;
  `interface`?: string | null;
  pairing?: MatterPairingInfo | null;
  endpoints: MatterEndpoint[];
}

model AuthUser {
  `sub`: string;
  email?: string | null;
  name?: string | null;
  exp: int64;
}

enum UserRole {
  admin,
  member,
  guest,
}

model AuthPrincipal {
  username: string;
  display_name: string;
  email?: string | null;
  role: UserRole;
  auth_method: string;
}

model UserRecord {
  id: string;
  username: string;
  email?: string | null;
  display_name: string;
  role: UserRole;
  oidc_sub?: string | null;
  disabled: boolean;
  created_at: utcDateTime;
  last_seen_at?: utcDateTime | null;
}

model UsersResponse {
  users: UserRecord[];
}

model CreateUserRequest {
  username: string;
  email?: string | null;
  display_name?: string | null;
  role: UserRole;
}

model UpdateUserRequest {
  display_name?: string | null;
  email?: string | null;
  role?: UserRole;
  disabled?: boolean;
}

model DeleteUserResponse {
  deleted: boolean;
}

model ApiKeyRecord {
  id: string;
  name: string;
  key_prefix: string;
  role: UserRole;
  created_by: string;

  /** When set, the key acts as this user (their current identity and role) and stops working once they are disabled or deleted. */
  user_id?: string | null;

  created_at: utcDateTime;
  expires_at?: utcDateTime | null;
  last_used_at?: utcDateTime | null;
}

model ApiKeysResponse {
  api_keys: ApiKeyRecord[];
}

model CreateApiKeyRequest {
  name: string;
  role: UserRole;
  expires_in_days?: int64 | null;
}

model CreatedApiKey {
  key: ApiKeyRecord;
  token: string;
}

model RevokeApiKeyResponse {
  revoked: boolean;
}

model SecretRecord {
  name: string;
  description: string;
  updated_at: utcDateTime;
}

model SecretsResponse {
  secrets: SecretRecord[];
}

model UpsertSecretRequest {
  value: string;
  description?: string | null;
  reload?: boolean;
}

model UpsertSecretResponse {
  secret: SecretRecord;
  reloaded: boolean;
}

model DeleteSecretResponse {
  deleted: boolean;
}

model DiscoveredAppleTv {
  name: string;
  host: string;
  ip?: string | null;
  `model`?: string | null;
  companion_port?: int32 | null;
  airplay_port?: int32 | null;
  device_id?: string | null;
}

model AppleTvDiscoverResponse {
  devices: DiscoveredAppleTv[];
}

model AppleTvPairStartRequest {
  host: string;
  protocol: string;
  port?: int32 | null;
}

model AppleTvPairStartResponse {
  session_id: string;
  protocol: string;
  port: int32;
}

model AppleTvPairFinishRequest {
  session_id: string;
  pin: string;
  secret_name: string;
  client_name?: string | null;
  target_id?: string | null;
  host?: string | null;
  configure_bridge?: boolean;
}

model AppleTvPairFinishResponse {
  status: string;
  protocol: string;
  secret_name: string;
  configured: boolean;
}

model SmartHqLoginRequest {
  email?: string;
  password?: string;
  use_saved_credentials?: boolean;
  save_credentials?: boolean;
  region?: string;
  secret_name?: string;
  configure_bridge?: boolean;
}

model SmartHqMfaRequest {
  session_id: string;
  code: string;
  region?: string;
  secret_name?: string;
  configure_bridge?: boolean;
}

model SmartHqAuthResponse {
  status: string;
  secret_name?: string | null;
  configured?: boolean | null;
  session_id?: string | null;
  method?: string | null;
  methods?: string[] | null;
}

model NestAuthorizeRequest {
  project_id: string;
  client_id?: string | null;
  client_secret?: string | null;
  redirect_uri?: string;
}

model NestAuthorizeResponse {
  authorize_url: string;
  redirect_uri: string;
}

model NestExchangeRequest {
  project_id: string;
  redirect_uri?: string;
  code_or_url: string;
  configure_bridge?: boolean;
}

model NestDiscoveredDevice {
  device_id: string;
  device_type: string;
  display_name: string;
}

model NestExchangeResponse {
  status: string;
  devices: NestDiscoveredDevice[];
  configured: boolean;
}

model ConfiguredIntegration {
  id: string;
  kind: string;
  name: string;
  summary: string;
  status: string;
  message?: string | null;
  target_id?: string | null;
  host?: string | null;
  project_id?: string | null;
  region?: string | null;
  has_saved_credentials?: boolean | null;
}

model IntegrationsStatusResponse {
  configured: ConfiguredIntegration[];
}

model AuthStatusResponse {
  /**
   * Whether OIDC sign-in is configured. The native apps sign in only through
   * SSO (the mobile handoff on `login_url`), so they need this to be true.
   */
  oidc_enabled: boolean;

  /** Whether the request carries a browser OIDC session cookie. Bearer clients use `/api/v1/auth/me`. */
  authenticated: boolean;

  user?: AuthUser | null;

  /**
   * Absolute OIDC login URL on the configured public origin. Start login here,
   * not on whatever host the client used to reach domusd, so the transaction
   * cookie lands on the host the IdP calls back to. Native apps append
   * `redirect_uri` and `code_challenge`.
   */
  login_url?: string | null;

  logout_url?: string | null;
}

model MobileOidcExchangeRequest {
  /** The one-time `code` from the `domusd://auth/callback?code=…` redirect. */
  code: string;

  /** The PKCE verifier whose S256 challenge started the login. */
  code_verifier: string;

  /** Names the issued API key (trimmed to 64 characters; default "Mobile app"). */
  device_name?: string | null;
}

model MobileOidcExchangeResponse {
  /** Long-lived bearer token for `Authorization: Bearer`. Shown only once. */
  token: string;

  /** The issued key, owned by `user` (revoke with `POST /api/v1/auth/logout`). */
  key: ApiKeyRecord;

  user: AuthPrincipal;
}

model ApiError {
  error: string;
}

model RollbackResponse {
  reverted: boolean;
  message: string;
  head_commit?: string | null;
}

@route("/api/v1")
interface KernelApi {
  @get @route("/health") getHealth(): HealthResponse;
  @get @route("/entities") listEntities(): EntitiesResponse;
  @get @route("/entities/{id}") getEntity(@path id: string): EntityView;
  @get @route("/entities/{id}/explain") explainEntity(
    @path id: string,
  ): ExplainReport;

  @post @route("/entities/{id}/leases") acquireLease(
    @path id: string,
    @body body: AcquireLeaseRequest,
  ): MutationResponse;

  @delete @route("/entities/{id}/leases/{owner}") releaseLease(
    @path id: string,
    @path owner: string,
  ): MutationResponse;

  @post @route("/scenes/{id}/activate") activateScene(
    @path id: string,
  ): MutationResponse;

  @post @route("/actions/{action}") invokeAction(
    @path action: string,
    @body body?: InvokeActionRequest,
  ): ActionInvokeResult;

  @get @route("/dashboards") listDashboards(): DashboardsResponse;
  @get @route("/automations") listAutomations(): AutomationsResponse;
  @put @route("/automations/{name}") setAutomationEnabled(
    @path name: string,
    @body body: SetAutomationEnabledRequest,
  ):
    | AutomationStateResponse
    | {
        @statusCode statusCode: 404;
        @body body: ApiError;
      };
  @get @route("/discovery") listDiscovery(): DiscoveryResponse;
  @post @route("/discovery/draft") draftDiscoveryEntity(
    @body body: DiscoveryDraftRequest,
  ):
    | DiscoveryDraftResponse
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 404;
        @body body: ApiError;
      };
  @get @route("/drivers") listDrivers(): DriversResponse;

  @get @route("/events") listEvents(
    @query entity_id?: string,
    @query limit?: int32,
  ): EventsResponse;

  @get @route("/traces") listTraces(
    @query entity_id?: string,
    @query limit?: int32,
  ): TracesResponse;

  @get @route("/metrics/{entity_id}/{metric_name}") queryMetrics(
    @path entity_id: string,
    @path metric_name: string,
    @query limit?: int32,
  ): MetricsResponse;

  @get @route("/config/files") listConfigFiles():
    | ConfigFilesResponse
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 500;
        @body body: ApiError;
      };
  @get @route("/config/file") readConfigFile(@query path: string):
    | ConfigFileContent
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      };
  @put @route("/config/file") writeConfigFile(
    @body body: WriteConfigFileRequest,
  ):
    | WriteConfigOutcome
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      };
  @post @route("/config/commit-message") suggestCommitMessage(
    @body body: CommitMessageRequest,
  ):
    | CommitMessageResponse
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      };
  @get @route("/config/diff") getConfigDiff(@query hash: string):
    | ConfigCommitDiff
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      };
  @get @route("/config/history") configHistory(): ConfigHistoryResponse;
  @post @route("/config/reload") reloadConfig(): HealthResponse;
  @post @route("/config/rollback") rollbackConfig(): RollbackResponse;

  @get @route("/agent/status") getAgentStatus(): AgentStatusResponse;
  @get @route("/agent/models") listAgentModels(): AgentModelsResponse;
  @get @route("/agent/sessions") listAgentSessions(): AgentSessionsResponse;
  @post @route("/agent/sessions") createAgentSession(
    @body body: CreateAgentSessionRequest,
  ): AgentSessionDetail;
  @get @route("/agent/sessions/{id}") getAgentSession(
    @path id: string,
  ): AgentSessionDetail;
  @patch @route("/agent/sessions/{id}") renameAgentSession(
    @path id: string,
    @body body: RenameAgentSessionRequest,
  ): RenameAgentSessionResponse;
  @delete @route("/agent/sessions/{id}") deleteAgentSession(
    @path id: string,
  ): DeleteAgentSessionResponse;
  @post @route("/agent/sessions/{id}/messages") sendAgentMessage(
    @path id: string,
    @body body: SendAgentMessageRequest,
  ): {
    @statusCode statusCode: 202;
    @body body: AgentRunAcceptedResponse;
  };
  @post @route("/agent/sessions/{id}/cancel") cancelAgentRun(
    @path id: string,
  ): CancelAgentRunResponse;

  /**
   * Follows a session's agent run as Server-Sent Events. OpenAPI 3.1 has no
   * per-item stream schema, so clients decode each frame's `data:` as
   * `components.schemas.AgentStreamEvent`.
   */
  @get
  @route("/agent/sessions/{id}/stream")
  streamAgentSession(@path id: string): EventStream<AgentStreamEvent>;
  @get @route("/agent/proposals/{id}") getAgentProposal(
    @path id: string,
  ): AgentConfigProposal;
  @post @route("/agent/proposals/{id}/apply") applyAgentProposal(
    @path id: string,
    @body body?: ApplyProposalRequest,
  ): ApplyProposalResponse;
  @post @route("/agent/proposals/{id}/dismiss") dismissAgentProposal(
    @path id: string,
  ): AgentConfigProposal;
  @get @route("/matter/status") getMatterStatus(): MatterBridgeStatus;
  @post
  @route("/matter/commissioning-window")
  openMatterCommissioningWindow(): MatterBridgeStatus;
  @get @route("/auth/status") getAuthStatus(): AuthStatusResponse;

  /**
   * Starts OIDC sign-in in a browser. Without query parameters it ends in a
   * session cookie for the web console. Native apps open it in a browser tab
   * with `redirect_uri=domusd://auth/callback` and a PKCE S256
   * `code_challenge`; after sign-in the server redirects to
   * `domusd://auth/callback?code=<one-time code>` (valid for 2 minutes), which
   * the app trades at `POST /api/v1/auth/oidc/mobile/exchange`.
   */
  @get @route("/auth/oidc/login") oidcLogin(
    /** Must be exactly `domusd://auth/callback`. */
    @query redirect_uri?: string,

    /** base64url(SHA-256(code_verifier)), 43–128 characters. */
    @query code_challenge?: string,

    @query code_challenge_method?: "S256",
  ):
    | {
        @statusCode statusCode: 307;
        @header location: string;
      }
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 404;
        @body body: ApiError;
      };

  /**
   * Trades a one-time mobile code and its PKCE verifier for a long-lived API
   * key that acts as the signed-in user. Each code works once, even when the
   * verifier is wrong.
   */
  @post @route("/auth/oidc/mobile/exchange") exchangeMobileOidc(
    @body body: MobileOidcExchangeRequest,
  ):
    | MobileOidcExchangeResponse
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 401;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 403;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 404;
        @body body: ApiError;
      };

  /**
   * Signs out. With `Authorization: Bearer` and a user-owned key (as issued
   * to native apps) it revokes that key and answers 204; otherwise it clears
   * the browser session cookie and redirects to `/`.
   */
  @post @route("/auth/logout") logout():
    | {
        @statusCode statusCode: 204;
      }
    | {
        @statusCode statusCode: 307;
        @header location: string;
      }
    | {
        @statusCode statusCode: 400;
        @body body: ApiError;
      }
    | {
        @statusCode statusCode: 401;
        @body body: ApiError;
      };
  @get @route("/auth/me") getAuthMe(): AuthPrincipal;
  @get @route("/users") listUsers(): UsersResponse;
  @post @route("/users") createUser(@body body: CreateUserRequest): {
    @statusCode statusCode: 201;
    @body body: UserRecord;
  };
  @patch @route("/users/{id}") updateUser(
    @path id: string,
    @body body: UpdateUserRequest,
  ): UserRecord;
  @delete @route("/users/{id}") deleteUser(
    @path id: string,
  ): DeleteUserResponse;
  @get @route("/api-keys") listApiKeys(): ApiKeysResponse;
  @post @route("/api-keys") createApiKey(@body body: CreateApiKeyRequest): {
    @statusCode statusCode: 201;
    @body body: CreatedApiKey;
  };
  @delete @route("/api-keys/{id}") revokeApiKey(
    @path id: string,
  ): RevokeApiKeyResponse;

  @get @route("/secrets") listSecrets(): SecretsResponse;
  @put @route("/secrets/{name}") upsertSecret(
    @path name: string,
    @body body: UpsertSecretRequest,
  ): UpsertSecretResponse;
  @delete @route("/secrets/{name}") deleteSecret(
    @path name: string,
  ): DeleteSecretResponse;

  @get
  @route("/integrations/status")
  integrationsStatus(): IntegrationsStatusResponse;

  @get
  @route("/integrations/apple-tv/discover")
  discoverAppleTvs(): AppleTvDiscoverResponse;
  @post
  @route("/integrations/apple-tv/pair/start")
  appleTvPairStart(
    @body body: AppleTvPairStartRequest,
  ): AppleTvPairStartResponse;
  @post
  @route("/integrations/apple-tv/pair/finish")
  appleTvPairFinish(
    @body body: AppleTvPairFinishRequest,
  ): AppleTvPairFinishResponse;

  @post
  @route("/integrations/smarthq/login")
  smarthqLogin(@body body: SmartHqLoginRequest): SmartHqAuthResponse;
  @post
  @route("/integrations/smarthq/mfa")
  smarthqMfa(@body body: SmartHqMfaRequest): SmartHqAuthResponse;

  @post
  @route("/integrations/nest/authorize")
  nestAuthorize(@body body: NestAuthorizeRequest): NestAuthorizeResponse;
  @post
  @route("/integrations/nest/exchange")
  nestExchange(@body body: NestExchangeRequest): NestExchangeResponse;
}
