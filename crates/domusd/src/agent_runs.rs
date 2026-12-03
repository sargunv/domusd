use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};

use chrono::Utc;
use domus_agent::{
    ActiveAgentRun, ActiveToolCall, ActiveToolStatus, AgentConfig, AgentRunOptions,
    AgentStreamEvent, KernelBackend, run_agent_turn_stream,
};
use domus_store::{AgentMessagePart, AgentMessageRecord, ToolPartStatus};
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;
use tracing::{info, warn};
use uuid::Uuid;

use crate::runtime::KernelRuntime;

/// Holds the live snapshot and broadcast sender under one synchronous mutex so
/// snapshot capture + channel subscription is strictly atomic (zero duplicated
/// or dropped deltas).
struct LiveRunChannel {
    snapshot: ActiveAgentRun,
    tx: broadcast::Sender<AgentStreamEvent>,
}

struct RunningEntry {
    run_id: Uuid,
    channel: Arc<StdMutex<LiveRunChannel>>,
    handle: JoinHandle<()>,
}

#[derive(Clone, Default)]
pub struct AgentRunRegistry {
    inner: Arc<Mutex<RegistryInner>>,
}

#[derive(Default)]
struct RegistryInner {
    active: HashMap<Uuid, RunningEntry>,
    last_errors: HashMap<Uuid, String>,
}

impl AgentRunRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn is_running(&self, session_id: Uuid) -> bool {
        let guard = self.inner.lock().await;
        guard.active.contains_key(&session_id)
    }

    pub async fn running_sessions(&self) -> std::collections::HashSet<Uuid> {
        let guard = self.inner.lock().await;
        guard.active.keys().copied().collect()
    }

    pub async fn status_for(
        &self,
        session_id: Uuid,
    ) -> (bool, Option<ActiveAgentRun>, Option<String>) {
        let guard = self.inner.lock().await;
        if let Some(entry) = guard.active.get(&session_id) {
            let snap = entry.channel.lock().ok().map(|c| c.snapshot.clone());
            (true, snap, None)
        } else {
            (false, None, guard.last_errors.get(&session_id).cloned())
        }
    }

    /// Atomically captures the current snapshot and subscribes to future events
    /// under the same `LiveRunChannel` mutex so no delta can ever be duplicated
    /// or missed between snapshot and stream.
    pub async fn subscribe(
        &self,
        session_id: Uuid,
    ) -> (
        AgentStreamEvent,
        Option<broadcast::Receiver<AgentStreamEvent>>,
    ) {
        let guard = self.inner.lock().await;
        if let Some(entry) = guard.active.get(&session_id)
            && let Ok(ch) = entry.channel.lock()
        {
            let rx = ch.tx.subscribe();
            let snap = ch.snapshot.clone();
            return (
                AgentStreamEvent::Snapshot {
                    running: true,
                    active_run: Some(snap),
                    last_error: None,
                },
                Some(rx),
            );
        }
        (
            AgentStreamEvent::Snapshot {
                running: false,
                active_run: None,
                last_error: guard.last_errors.get(&session_id).cloned(),
            },
            None,
        )
    }

    /// Starts a detached agent run for `session_id`. Returns `Err` if a run is
    /// already active for this session.
    pub async fn start_run(
        &self,
        rt: KernelRuntime,
        agent_cfg: AgentConfig,
        session_id: Uuid,
        prior_messages: Vec<AgentMessageRecord>,
        user_prompt: String,
        options: AgentRunOptions,
    ) -> anyhow::Result<()> {
        let mut guard = self.inner.lock().await;
        if guard.active.contains_key(&session_id) {
            anyhow::bail!("an agent run is already in progress for this session");
        }
        guard.last_errors.remove(&session_id);

        let run_id = Uuid::now_v7();
        let started_at = Utc::now();
        let (tx, _) = broadcast::channel(512);
        let _ = tx.send(AgentStreamEvent::RunStarted {
            session_id,
            started_at,
        });

        let channel = Arc::new(StdMutex::new(LiveRunChannel {
            snapshot: ActiveAgentRun {
                session_id,
                started_at,
                thinking: String::new(),
                text: String::new(),
                tool_calls: Vec::new(),
                parts: Vec::new(),
            },
            tx,
        }));

        let registry = self.clone();
        let ch_task = channel.clone();

        let handle = tokio::spawn(async move {
            let backend: Arc<dyn KernelBackend> = Arc::new(rt.clone());
            let ch_cb = ch_task.clone();

            let result = run_agent_turn_stream(
                &agent_cfg,
                backend,
                &prior_messages,
                &user_prompt,
                &options,
                move |ev| {
                    if let Ok(mut ch) = ch_cb.lock() {
                        apply_event_to_snapshot(&mut ch.snapshot, &ev);
                        let _ = ch.tx.send(ev);
                    }
                },
            )
            .await;

            // Serialize completion persistence with cancellation and subsequent
            // prompts via the per-session lock.
            let session_lock = rt.session_lock(session_id).await;
            let _session_guard = session_lock.lock().await;

            // Verify this run was not already cancelled before persisting.
            let still_owner = {
                let inner = registry.inner.lock().await;
                inner
                    .active
                    .get(&session_id)
                    .is_some_and(|e| e.run_id == run_id)
            };
            if !still_owner {
                return;
            }

            let terminal_event = match result {
                Ok(turn) => {
                    match rt
                        .store
                        .append_agent_message(
                            session_id,
                            "assistant",
                            &turn.reply,
                            &turn.thinking,
                            &turn.tool_calls,
                            &turn.parts,
                        )
                        .await
                    {
                        Ok(msg) => {
                            info!(
                                session_id = %session_id,
                                tools = turn.tool_calls.len(),
                                thinking_bytes = turn.thinking.len(),
                                "agent run completed"
                            );
                            AgentStreamEvent::RunCompleted { message: msg }
                        }
                        Err(err) => {
                            let msg = format!("failed to save assistant reply: {err}");
                            warn!(session_id = %session_id, error = %msg);
                            let mut inner = registry.inner.lock().await;
                            inner.last_errors.insert(session_id, msg.clone());
                            AgentStreamEvent::RunFailed { error: msg }
                        }
                    }
                }
                Err(err) => {
                    let msg = format!("agent turn failed: {err}");
                    warn!(session_id = %session_id, error = %msg);
                    let mut inner = registry.inner.lock().await;
                    inner.last_errors.insert(session_id, msg.clone());
                    AgentStreamEvent::RunFailed { error: msg }
                }
            };

            {
                let mut inner = registry.inner.lock().await;
                if inner
                    .active
                    .get(&session_id)
                    .is_some_and(|e| e.run_id == run_id)
                {
                    inner.active.remove(&session_id);
                }
            }
            if let Ok(ch) = ch_task.lock() {
                let _ = ch.tx.send(terminal_event);
            }
        });

        guard.active.insert(
            session_id,
            RunningEntry {
                run_id,
                channel,
                handle,
            },
        );
        Ok(())
    }

    pub async fn cancel_run(&self, rt: &KernelRuntime, session_id: Uuid) -> anyhow::Result<bool> {
        let session_lock = rt.session_lock(session_id).await;
        let _session_guard = session_lock.lock().await;

        let removed = {
            let mut guard = self.inner.lock().await;
            guard.active.remove(&session_id)
        };
        let Some(entry) = removed else {
            return Ok(false);
        };
        entry.handle.abort();

        let snap_opt = entry.channel.lock().ok().map(|c| c.snapshot.clone());
        if let Some(snap) = snap_opt
            && (!snap.text.is_empty() || !snap.thinking.is_empty() || !snap.tool_calls.is_empty())
        {
            let content = if snap.text.trim().is_empty() {
                "*(Stopped before final response)*".to_string()
            } else {
                format!("{}\n\n*(Stopped)*", snap.text.trim_end())
            };
            let tool_records: Vec<domus_store::AgentToolCallRecord> = snap
                .tool_calls
                .into_iter()
                .map(|tc| domus_store::AgentToolCallRecord {
                    tool: tc.tool,
                    arguments: tc.arguments,
                    result: tc.result.unwrap_or_else(|| "cancelled".to_string()),
                    ok: tc.status == ActiveToolStatus::Ok,
                })
                .collect();
            let mut parts = snap.parts;
            for part in &mut parts {
                if let AgentMessagePart::ToolCall { status, result, .. } = part
                    && *status == ToolPartStatus::Running
                {
                    *status = ToolPartStatus::Error;
                    *result = Some("cancelled".to_string());
                }
            }
            rt.store
                .append_agent_message(
                    session_id,
                    "assistant",
                    &content,
                    &snap.thinking,
                    &tool_records,
                    &parts,
                )
                .await?;
        }
        if let Ok(ch) = entry.channel.lock() {
            let _ = ch.tx.send(AgentStreamEvent::RunCancelled);
        }
        info!(session_id = %session_id, "agent run cancelled by user");
        Ok(true)
    }

    /// Aborts any active run for `session_id` without persisting partial output.
    /// Caller MUST hold `rt.session_lock(session_id)`.
    pub async fn abort_for_delete_locked(&self, session_id: Uuid) {
        let removed = {
            let mut guard = self.inner.lock().await;
            guard.last_errors.remove(&session_id);
            guard.active.remove(&session_id)
        };
        if let Some(entry) = removed {
            entry.handle.abort();
            if let Ok(ch) = entry.channel.lock() {
                let _ = ch.tx.send(AgentStreamEvent::RunCancelled);
            }
        }
    }
}

fn apply_event_to_snapshot(snap: &mut ActiveAgentRun, ev: &AgentStreamEvent) {
    match ev {
        AgentStreamEvent::ThinkingDelta { text } => {
            snap.thinking.push_str(text);
            if let Some(AgentMessagePart::Reasoning { text: buf }) = snap.parts.last_mut() {
                buf.push_str(text);
            } else {
                snap.parts
                    .push(AgentMessagePart::Reasoning { text: text.clone() });
            }
        }
        AgentStreamEvent::TextDelta { text } => {
            snap.text.push_str(text);
            if let Some(AgentMessagePart::Text { text: buf }) = snap.parts.last_mut() {
                buf.push_str(text);
            } else {
                snap.parts
                    .push(AgentMessagePart::Text { text: text.clone() });
            }
        }
        AgentStreamEvent::ToolCallStarted {
            id,
            tool,
            arguments,
        } => {
            snap.tool_calls.push(ActiveToolCall {
                id: id.clone(),
                tool: tool.clone(),
                arguments: arguments.clone(),
                status: ActiveToolStatus::Running,
                result: None,
            });
            snap.parts.push(AgentMessagePart::ToolCall {
                id: id.clone(),
                tool: tool.clone(),
                arguments: arguments.clone(),
                status: ToolPartStatus::Running,
                result: None,
            });
        }
        AgentStreamEvent::ToolCallFinished {
            id,
            tool,
            ok,
            result,
        } => {
            if let Some(existing) = snap.tool_calls.iter_mut().rev().find(|t| t.id == *id) {
                existing.status = if *ok {
                    ActiveToolStatus::Ok
                } else {
                    ActiveToolStatus::Error
                };
                existing.result = Some(result.clone());
            } else {
                snap.tool_calls.push(ActiveToolCall {
                    id: id.clone(),
                    tool: tool.clone(),
                    arguments: serde_json::json!({}),
                    status: if *ok {
                        ActiveToolStatus::Ok
                    } else {
                        ActiveToolStatus::Error
                    },
                    result: Some(result.clone()),
                });
            }
            if let Some(AgentMessagePart::ToolCall {
                status,
                result: res,
                ..
            }) =
                snap.parts.iter_mut().rev().find(
                    |p| matches!(p, AgentMessagePart::ToolCall { id: pid, .. } if *pid == *id),
                )
            {
                *status = if *ok {
                    ToolPartStatus::Ok
                } else {
                    ToolPartStatus::Error
                };
                *res = Some(result.clone());
            } else {
                snap.parts.push(AgentMessagePart::ToolCall {
                    id: id.clone(),
                    tool: tool.clone(),
                    arguments: serde_json::json!({}),
                    status: if *ok {
                        ToolPartStatus::Ok
                    } else {
                        ToolPartStatus::Error
                    },
                    result: Some(result.clone()),
                });
            }
        }
        _ => {}
    }
}
