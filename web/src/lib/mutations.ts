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
  type AgentRunAcceptedResponse,
  type AgentSessionDetail,
  type LeasePriority,
  type MutationResponse,
} from "./api";
import { keys } from "./queries";
import { toast } from "./toast";

/** The lease owner this console acquires and releases leases as. */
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
        title: `Couldn't override ${input.label ?? input.entityId}`,
        body: errorMessage(error),
      });
    },
    onSettled: invalidate,
  });
}

export function useReleaseLease() {
  const invalidate = useInvalidateAll();
  return useMutation({
    mutationFn: (input: { entityId: string; owner?: string; label?: string }) =>
      unwrap(
        api.DELETE("/api/v1/entities/{id}/leases/{owner}", {
          params: {
            path: { id: input.entityId, owner: input.owner ?? WEB_OWNER },
          },
        }),
      ),
    onSuccess: (result, input) => {
      toast({
        tone: "ok",
        title: `Released ${input.label ?? input.entityId}`,
        body: summarize(result),
      });
    },
    onError: (error, input) => {
      toast({
        tone: "fault",
        title: `Couldn't release ${input.label ?? input.entityId}`,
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

/** A short session title taken from the first prompt. */
function titleFrom(prompt: string): string {
  const line = prompt.trim().split("\n")[0] ?? "";
  return line.length > 60 ? `${line.slice(0, 57).trimEnd()}…` : line;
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

export type SendAgentMessageInput = {
  sessionId: string | null;
  content: string;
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
        const session = await unwrap(
          api.POST("/api/v1/agent/sessions", {
            body: { title: titleFrom(input.content) },
          }),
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
      return unwrap(
        api.POST("/api/v1/agent/sessions/{id}/messages", {
          params: { path: { id: sessionId } },
          body: { content: input.content },
        }),
      );
    },
    onSuccess: (accepted) => markRunning(queryClient, accepted),
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't reach the agent",
        body: errorMessage(error),
      });
    },
  });
}

/** Starts a triage run in a new session. */
export function useRunTriage() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/agent/triage")),
    onSuccess: (accepted) => markRunning(queryClient, accepted),
    onError: (error) => {
      toast({
        tone: "fault",
        title: "Couldn't start a triage",
        body: errorMessage(error),
      });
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
