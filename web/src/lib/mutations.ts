import {
  useMutation,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";

import { withMessage } from "./agent-stream";
import {
  api,
  errorMessage,
  unwrap,
  type AcquireLeaseRequest,
  type AgentAttachment,
  type AgentAutonomy,
  type AgentRunAcceptedResponse,
  type AgentSessionDetail,
  type AgentSessionsResponse,
  type ApplyProposalRequest,
  type CommitMessageRequest,
  type CreateApiKeyRequest,
  type CreateUserRequest,
  type DiscoveryDraftRequest,
  type InputView,
  type LeasePriority,
  type MutationResponse,
  type SendAgentMessageRequest,
  type UpdateUserRequest,
  type WriteConfigFileRequest,
} from "./api";
import { inputsQuery, keys } from "./queries";
import { toast } from "./toast";

/** The owner this console sets and clears its overrides as. */
export const WEB_OWNER = "web";

/** How long a dashboard control holds its override, in seconds. */
export const DASHBOARD_TTL_SECONDS = 3600;

function summarize(result: MutationResponse): string {
  const commands = result.commands_emitted;
  if (commands === 0) {
    return "No commands needed; devices already match.";
  }
  return commands === 1 ? "1 command sent." : `${commands} commands sent.`;
}

function useInvalidateAll() {
  const queryClient = useQueryClient();
  return () => queryClient.invalidateQueries();
}

export type LeaseInput = {
  entityId: string;
  desired: Record<string, unknown>;
  reason: string;
  priority?: LeasePriority;
  ttlSeconds?: number | null;
  /** Shown in the confirmation; defaults to the entity id. */
  label?: string;
  quiet?: boolean;
};

export function useAcquireLease() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: LeaseInput) => {
      const body: AcquireLeaseRequest = {
        owner: WEB_OWNER,
        priority: input.priority ?? "manual",
        desired: input.desired,
        reason: input.reason,
        ttl_seconds:
          input.ttlSeconds === undefined
            ? DASHBOARD_TTL_SECONDS
            : input.ttlSeconds,
      };
      return unwrap(
        api.POST("/api/v1/entities/{id}/leases", {
          params: { path: { id: input.entityId } },
          body,
        }),
      );
    },
    onSuccess: (result, input) => {
      if (input.quiet !== true) {
        toast({
          tone: "ok",
          title: `Override set on ${input.label ?? input.entityId}`,
          body: summarize(result),
        });
      }
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't change ${input.label ?? input.entityId}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useReleaseLease() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: {
      entityId: string;
      owner?: string;
      label?: string;
      auto?: boolean;
    }) =>
      unwrap(
        api.DELETE("/api/v1/entities/{id}/leases/{owner}", {
          params: {
            path: { id: input.entityId, owner: input.owner ?? WEB_OWNER },
          },
        }),
      ),
    onSuccess: (result, input) => {
      const target = input.label ?? input.entityId;
      toast({
        tone: "ok",
        title:
          input.auto === false
            ? `Override cleared on ${target}`
            : `${target} is back on auto`,
        body: summarize(result),
      });
    },
    onError: (error, input) => {
      const target = input.label ?? input.entityId;
      toast({
        tone: "fault",
        title:
          input.auto === false
            ? `Couldn't clear override on ${target}`
            : `Couldn't resume auto on ${target}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useActivateScene() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: { sceneId: string; label?: string }) =>
      unwrap(
        api.POST("/api/v1/scenes/{id}/activate", {
          params: { path: { id: input.sceneId } },
        }),
      ),
    onSuccess: (result, input) => {
      toast({
        tone: "ok",
        title: `${input.label ?? input.sceneId} activated`,
        body: summarize(result),
      });
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't activate ${input.label ?? input.sceneId}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useInvokeAction() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: {
      action: string;
      args?: Record<string, unknown>;
      label?: string;
    }) =>
      unwrap(
        api.POST("/api/v1/actions/{action}", {
          params: { path: { action: input.action } },
          body: input.args ? { args: input.args } : undefined,
        }),
      ),
    onSuccess: (result, input) => {
      const label = input.label ?? input.action;
      const parts: string[] = [];
      if (result.immediate_actions > 0) {
        parts.push(
          result.immediate_actions === 1
            ? "1 step sent"
            : `${result.immediate_actions} steps sent`,
        );
      }
      if (result.delayed_actions > 0) {
        parts.push(
          result.delayed_actions === 1
            ? "1 follow-up scheduled"
            : `${result.delayed_actions} follow-ups scheduled`,
        );
      }
      toast({
        tone: "ok",
        title: label,
        body: parts.length > 0 ? `${parts.join(", ")}.` : "Done.",
      });
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't run ${input.label ?? input.action}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

function updateInputCache(queryClient: QueryClient, updated: InputView) {
  queryClient.setQueryData(inputsQuery.queryKey, (current) => {
    if (current === undefined) {
      return current;
    }
    return {
      ...current,
      inputs: current.inputs.map((item) =>
        item.key === updated.key ? updated : item,
      ),
    };
  });
}

export function useSetInput() {
  const queryClient = useQueryClient();
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: { key: string; value: unknown; label?: string }) =>
      unwrap(
        api.PUT("/api/v1/inputs/{key}", {
          params: { path: { key: input.key } },
          body: { value: input.value },
        }),
      ),
    onSuccess: (updated) => {
      updateInputCache(queryClient, updated);
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't update ${input.label ?? input.key}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useResetInput() {
  const queryClient = useQueryClient();
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: { key: string; label?: string }) =>
      unwrap(
        api.DELETE("/api/v1/inputs/{key}", {
          params: { path: { key: input.key } },
        }),
      ),
    onSuccess: (updated) => {
      updateInputCache(queryClient, updated);
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't reset ${input.label ?? input.key}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useSetAutomationEnabled() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: { name: string; enabled: boolean; title?: string }) =>
      unwrap(
        api.PUT("/api/v1/automations/{name}", {
          params: { path: { name: input.name } },
          body: { enabled: input.enabled },
        }),
      ),
    onSuccess: (result, input) => {
      toast({
        tone: "ok",
        title: `${input.title ?? input.name} ${result.enabled ? "enabled" : "disabled"}`,
      });
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't update ${input.title ?? input.name}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useTriggerEntity() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: {
      entityId: string;
      action?: string | null;
      label?: string;
    }) => {
      const body: AcquireLeaseRequest = {
        owner: WEB_OWNER,
        priority: "manual",
        desired: {
          kind: "trigger_only",
          action: input.action ?? null,
        },
        reason: input.action
          ? `Triggered ${input.action} from the web console`
          : "Triggered from the web console",
        ttl_seconds: null,
      };
      return unwrap(
        api.POST("/api/v1/entities/{id}/leases", {
          params: { path: { id: input.entityId } },
          body,
        }),
      );
    },
    onSuccess: (result, input) => {
      const label = input.label ?? input.action ?? input.entityId;
      toast({
        tone: "ok",
        title: `${label} sent`,
        body: summarize(result),
      });
    },
    onError: (error, input) => {
      const label = input.label ?? input.action ?? input.entityId;
      toast({
        tone: "fault",
        title: `Couldn't trigger ${label}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useReloadConfig() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/config/reload")),
    onSuccess: (health) => {
      toast({
        tone: "ok",
        title: "Configuration reloaded",
        body: `${health.entities_count} entities, ${health.automations_count} automations and ${health.dashboards_count} dashboards loaded.`,
      });
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Reload failed; the previous configuration is still running",
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useRollbackConfig() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/config/rollback")),
    onSuccess: (result) => {
      const head = result.head_commit
        ? ` Now at ${result.head_commit.slice(0, 8)}.`
        : "";
      toast(
        result.reverted
          ? {
              tone: "ok",
              title: "Configuration rolled back",
              body: `${result.message}${head}`,
            }
          : {
              tone: "info",
              title: "Nothing to roll back",
              body: result.message,
            },
      );
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Rollback failed; the current configuration is still running",
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

/**
 * Validates, simulates, commits and hot-reloads one config file. Failures
 * are left to the caller, which shows the kernel's exact message inline
 * beside the editor rather than in a passing toast.
 */
export function useWriteConfigFile() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: WriteConfigFileRequest) =>
      unwrap(api.PUT("/api/v1/config/file", { body })),
    onSuccess: (outcome, body) => {
      if (outcome.applied) {
        queryClient.setQueryData(keys.configFile(body.path), {
          path: body.path,
          content: body.content,
        });
      }
      // Everything may have changed: entities, automations, dashboards.
      void queryClient.invalidateQueries({
        predicate: (query) =>
          !(
            query.queryKey[0] === "config" &&
            query.queryKey[1] === "file" &&
            query.queryKey[2] === body.path
          ),
      });
    },
  });
}

/**
 * Asks the kernel's fast model for a Conventional Commit subject line
 * describing an unsaved edit. Falls back to a plain message when no model
 * is configured (`generated: false`).
 */
export function useSuggestCommitMessage() {
  return useMutation({
    mutationFn: (body: CommitMessageRequest) =>
      unwrap(api.POST("/api/v1/config/commit-message", { body })),
    onError: (error) =>
      toast({
        tone: "fault",
        title: "Couldn't suggest a commit message",
        body: errorMessage(error),
      }),
  });
}

/**
 * Drafts the topology change that adopts a discovered device, without
 * writing it: the kernel returns the whole edited file to review.
 */
export function useDraftDiscoveredDevice() {
  return useMutation({
    mutationFn: (body: DiscoveryDraftRequest) =>
      unwrap(api.POST("/api/v1/discovery/draft", { body })),
    onError: (error) =>
      toast({
        tone: "fault",
        title: "Couldn't draft this device",
        body: errorMessage(error),
      }),
  });
}

/** Marks a cached session as running with the prompt that started it. */
function markRunning(
  queryClient: QueryClient,
  accepted: AgentRunAcceptedResponse,
) {
  const key = keys.agentSession(accepted.session_id);
  const cached = queryClient.getQueryData<AgentSessionDetail>(key);
  if (cached === undefined) {
    void queryClient.invalidateQueries({ queryKey: key });
  } else {
    queryClient.setQueryData<AgentSessionDetail>(key, {
      ...withMessage(cached, accepted.user_message),
      running: accepted.running,
      active_run: null,
      last_error: null,
    });
  }
  void queryClient.invalidateQueries({ queryKey: keys.agentSessions });
}

/** Whether a session still has the kernel's placeholder title. */
export function isDefaultSessionTitle(title: string): boolean {
  const text = title.trim().toLowerCase();
  return (
    text === "" ||
    text === "new session" ||
    text === "new conversation" ||
    text === "new thread" ||
    text === "untitled"
  );
}

/** How long after the first prompt the kernel usually has a title ready. */
const TITLE_REFETCH_MS = [2_500, 7_000] as const;

/**
 * Refetches a new session and the session list a little after its first
 * prompt, so the title the kernel writes for it shows up on its own.
 */
function watchForTitle(queryClient: QueryClient, sessionId: string) {
  for (const delay of TITLE_REFETCH_MS) {
    window.setTimeout(() => {
      const cached = queryClient.getQueryData<AgentSessionDetail>(
        keys.agentSession(sessionId),
      );
      if (cached !== undefined && !isDefaultSessionTitle(cached.title)) {
        return;
      }
      void queryClient.invalidateQueries({ queryKey: keys.agentSessions });
      void queryClient.invalidateQueries({
        queryKey: keys.agentSession(sessionId),
      });
    }, delay);
  }
}

export type SendAgentMessageInput = {
  sessionId: string | null;
  content: string;
  model?: string | null;
  /** "low", "medium" or "high"; leave out to let the model decide. */
  reasoningEffort?: string | null;
  /** "propose" (review before applying) or "direct" (apply immediately). */
  autonomy?: AgentAutonomy | null;
  attachments?: AgentAttachment[];
  /** Called as soon as a new session exists, before the run starts. */
  onSession?: (sessionId: string) => void;
};

/**
 * Starts an agent run, creating a session first when `sessionId` is null.
 * Resolves once the kernel accepts the run; follow it with
 * `useAgentRunStream`.
 */
export function useSendAgentMessage() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (input: SendAgentMessageInput) => {
      let sessionId = input.sessionId;
      if (sessionId === null) {
        // Leave the title to the kernel, which names it from the first prompt.
        const session = await unwrap(
          api.POST("/api/v1/agent/sessions", { body: {} }),
        );
        sessionId = session.id;
        queryClient.setQueryData(keys.agentSession(session.id), session);
        void queryClient.invalidateQueries({ queryKey: keys.agentSessions });
        input.onSession?.(session.id);
      }
      // Don't let an older read of the session land after the run starts.
      await queryClient.cancelQueries({
        queryKey: keys.agentSession(sessionId),
      });
      const body: SendAgentMessageRequest = { content: input.content };
      if (input.model) {
        body.model = input.model;
      }
      if (input.reasoningEffort) {
        body.reasoning_effort = input.reasoningEffort;
      }
      if (input.autonomy) {
        body.autonomy = input.autonomy;
      }
      if (input.attachments !== undefined && input.attachments.length > 0) {
        body.attachments = input.attachments;
      }
      return unwrap(
        api.POST("/api/v1/agent/sessions/{id}/messages", {
          params: { path: { id: sessionId } },
          body,
        }),
      );
    },
    onSuccess: (accepted) => {
      const cached = queryClient.getQueryData<AgentSessionDetail>(
        keys.agentSession(accepted.session_id),
      );
      markRunning(queryClient, accepted);
      if (cached === undefined || isDefaultSessionTitle(cached.title)) {
        watchForTitle(queryClient, accepted.session_id);
      }
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't reach the agent",
        body: errorMessage(error),
      });
    },
  });
}

export type ApplyAgentProposalInput = {
  id: string;
  sessionId?: string;
  model?: string | null;
  reasoningEffort?: string | null;
  autonomy?: AgentAutonomy | null;
};

/** Applies a pending Steward config proposal, reloads the kernel, and continues the session. */
export function useApplyAgentProposal() {
  const queryClient = useQueryClient();
  const invalidateAll = useInvalidateAll();
  return useMutation({
    mutationFn: async (input: ApplyAgentProposalInput) => {
      if (input.sessionId !== undefined) {
        await queryClient.cancelQueries({
          queryKey: keys.agentSession(input.sessionId),
        });
      }
      const body: ApplyProposalRequest = {};
      if (input.sessionId !== undefined) {
        body.session_id = input.sessionId;
      }
      if (input.model) {
        body.model = input.model;
      }
      if (input.reasoningEffort) {
        body.reasoning_effort = input.reasoningEffort;
      }
      if (input.autonomy) {
        body.autonomy = input.autonomy;
      }
      return unwrap(
        api.POST("/api/v1/agent/proposals/{id}/apply", {
          params: { path: { id: input.id } },
          body,
        }),
      );
    },
    onSuccess: (data, input) => {
      queryClient.setQueryData(keys.agentProposal(input.id), data.proposal);
      if (data.continuation !== undefined && data.continuation !== null) {
        markRunning(queryClient, data.continuation);
      }
      void invalidateAll();
    },
    onError: (_err, input) => {
      void queryClient.invalidateQueries({
        queryKey: keys.agentProposal(input.id),
      });
    },
  });
}

/** Dismisses a pending Steward config proposal without applying it. */
export function useDismissAgentProposal() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) =>
      unwrap(
        api.POST("/api/v1/agent/proposals/{id}/dismiss", {
          params: { path: { id } },
        }),
      ),
    onSuccess: (proposal, id) => {
      queryClient.setQueryData(keys.agentProposal(id), proposal);
      void queryClient.invalidateQueries({ queryKey: ["agent", "proposals"] });
    },
    onError: (_err, id) => {
      void queryClient.invalidateQueries({ queryKey: keys.agentProposal(id) });
    },
  });
}

/** Stops a session's run. The stream reports when it has stopped. */
export function useCancelAgentRun() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (sessionId: string) =>
      unwrap(
        api.POST("/api/v1/agent/sessions/{id}/cancel", {
          params: { path: { id: sessionId } },
        }),
      ),
    onSuccess: (result, sessionId) => {
      if (!result.cancelled) {
        // Nothing was running; the run must have just ended.
        void queryClient.invalidateQueries({
          queryKey: keys.agentSession(sessionId),
        });
      }
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't stop the agent",
        body: errorMessage(error),
      });
    },
  });
}

/** Renames a session, updating the list straight away. */
export function useRenameAgentSession() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: { sessionId: string; title: string }) =>
      unwrap(
        api.PATCH("/api/v1/agent/sessions/{id}", {
          params: { path: { id: input.sessionId } },
          body: { title: input.title },
        }),
      ),
    onMutate: ({ sessionId, title }) => {
      queryClient.setQueryData<AgentSessionsResponse>(
        keys.agentSessions,
        (current) =>
          current && {
            ...current,
            sessions: current.sessions.map((session) =>
              session.id === sessionId ? { ...session, title } : session,
            ),
          },
      );
      queryClient.setQueryData<AgentSessionDetail>(
        keys.agentSession(sessionId),
        (current) => current && { ...current, title },
      );
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't rename this chat",
        body: errorMessage(error),
      });
    },
    onSettled: (_result, _error, { sessionId }) => {
      void queryClient.invalidateQueries({ queryKey: keys.agentSessions });
      void queryClient.invalidateQueries({
        queryKey: keys.agentSession(sessionId),
      });
    },
  });
}

/** Deletes a session and its messages. */
export function useDeleteAgentSession() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (sessionId: string) =>
      unwrap(
        api.DELETE("/api/v1/agent/sessions/{id}", {
          params: { path: { id: sessionId } },
        }),
      ),
    onSuccess: (_result, sessionId) => {
      queryClient.setQueryData<AgentSessionsResponse>(
        keys.agentSessions,
        (current) =>
          current && {
            ...current,
            sessions: current.sessions.filter(
              (session) => session.id !== sessionId,
            ),
          },
      );
      queryClient.removeQueries({ queryKey: keys.agentSession(sessionId) });
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't delete this chat",
        body: errorMessage(error),
      });
    },
    onSettled: () =>
      void queryClient.invalidateQueries({ queryKey: keys.agentSessions }),
  });
}

/* ---------------------------------------------------------------------------
 * Household members
 * ------------------------------------------------------------------------- */

function useInvalidateUsers() {
  const queryClient = useQueryClient();
  return () => {
    void queryClient.invalidateQueries({ queryKey: keys.users });
    void queryClient.invalidateQueries({ queryKey: keys.authMe });
  };
}

export function useCreateUser() {
  const invalidate = useInvalidateUsers();
  return useMutation({
    mutationFn: (body: CreateUserRequest) =>
      unwrap(api.POST("/api/v1/users", { body })),
    onSuccess: (user) => {
      toast({
        tone: "ok",
        title: `Added ${user.display_name}`,
        body: `They can sign in as ${user.username}.`,
      });
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't add this member",
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useUpdateUser() {
  const invalidate = useInvalidateUsers();
  return useMutation({
    mutationFn: (input: {
      id: string;
      label: string;
      body: UpdateUserRequest;
    }) =>
      unwrap(
        api.PATCH("/api/v1/users/{id}", {
          params: { path: { id: input.id } },
          body: input.body,
        }),
      ),
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't update ${input.label}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useDeleteUser() {
  const invalidate = useInvalidateUsers();
  return useMutation({
    mutationFn: (input: { id: string; label: string }) =>
      unwrap(
        api.DELETE("/api/v1/users/{id}", {
          params: { path: { id: input.id } },
        }),
      ),
    onSuccess: (_result, input) => {
      toast({ tone: "ok", title: `Removed ${input.label}` });
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't remove ${input.label}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useCreateApiKey() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: CreateApiKeyRequest) =>
      unwrap(api.POST("/api/v1/api-keys", { body })),
    onSuccess: (created) => {
      toast({
        tone: "ok",
        title: `Created API key “${created.key.name}”`,
        body: "Copy the token now — it won't be shown again.",
      });
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't create API key",
        body: errorMessage(error),
      });
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: keys.apiKeys });
    },
  });
}

export function useRevokeApiKey() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: { id: string; label: string }) =>
      unwrap(
        api.DELETE("/api/v1/api-keys/{id}", {
          params: { path: { id: input.id } },
        }),
      ),
    onSuccess: (_result, input) => {
      toast({ tone: "ok", title: `Revoked “${input.label}”` });
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't revoke “${input.label}”`,
        body: errorMessage(error),
      });
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: keys.apiKeys });
    },
  });
}

export function useOpenMatterCommissioningWindow() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/matter/commissioning-window")),
    onSuccess: (status) => {
      queryClient.setQueryData(keys.matter, status);
      toast({
        tone: "ok",
        title: "Pairing window opened",
        body: "Home apps can pair with this bridge for the next 15 minutes.",
      });
    },
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't open pairing window",
        body: errorMessage(error),
      });
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: keys.matter });
    },
  });
}
