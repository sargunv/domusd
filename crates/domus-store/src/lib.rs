use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, EventPayload, KernelEvent, Lease, LeasePriority,
    TraceSpan, TraitKind, TraitValue,
};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("invalid stored data: {0}")]
    InvalidData(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricPoint {
    pub entity_id: String,
    pub metric_name: String,
    pub timestamp: DateTime<Utc>,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentToolCallRecord {
    pub tool: String,
    pub arguments: serde_json::Value,
    pub result: String,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentMessageRecord {
    pub id: Uuid,
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub thinking: String,
    pub tool_calls: Vec<AgentToolCallRecord>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionSummary {
    pub id: Uuid,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub message_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionDetail {
    pub id: Uuid,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub messages: Vec<AgentMessageRecord>,
}

#[derive(Debug, Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    pub async fn open(path: &Path) -> Result<Self, StoreError> {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(std::time::Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(opts)
            .await?;
        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    pub async fn open_in_memory() -> Result<Self, StoreError> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?;
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await?;
        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> Result<(), StoreError> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    pub async fn append_event(&self, event: &KernelEvent) -> Result<(), StoreError> {
        let payload_json = serde_json::to_string(&event.payload)?;
        let (event_type, entity_id) = event_meta(&event.payload);
        sqlx::query(
            "INSERT OR REPLACE INTO events
             (id, trace_id, timestamp, event_type, entity_id, payload_json)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(event.id.to_string())
        .bind(event.trace_id.to_string())
        .bind(event.timestamp.to_rfc3339())
        .bind(event_type)
        .bind(entity_id)
        .bind(payload_json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_events(
        &self,
        entity_id: Option<&str>,
        since: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<Vec<KernelEvent>, StoreError> {
        let rows = match (entity_id, since) {
            (Some(eid), Some(ts)) => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     WHERE entity_id = ? AND timestamp >= ?
                     ORDER BY timestamp DESC LIMIT ?",
                )
                .bind(eid)
                .bind(ts.to_rfc3339())
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            (Some(eid), None) => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     WHERE entity_id = ?
                     ORDER BY timestamp DESC LIMIT ?",
                )
                .bind(eid)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            (None, Some(ts)) => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     WHERE timestamp >= ?
                     ORDER BY timestamp DESC LIMIT ?",
                )
                .bind(ts.to_rfc3339())
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            (None, None) => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     ORDER BY timestamp DESC LIMIT ?",
                )
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };

        let mut events = Vec::with_capacity(rows.len());
        for row in rows {
            events.push(parse_event_row(&row)?);
        }
        Ok(events)
    }

    /// Return events in chronological ascending order for deterministic replay.
    pub async fn replay_events(
        &self,
        since: Option<DateTime<Utc>>,
        until: Option<DateTime<Utc>>,
    ) -> Result<Vec<KernelEvent>, StoreError> {
        let rows = match (since, until) {
            (Some(s), Some(u)) => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     WHERE timestamp >= ? AND timestamp <= ?
                     ORDER BY timestamp ASC",
                )
                .bind(s.to_rfc3339())
                .bind(u.to_rfc3339())
                .fetch_all(&self.pool)
                .await?
            }
            (Some(s), None) => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     WHERE timestamp >= ?
                     ORDER BY timestamp ASC",
                )
                .bind(s.to_rfc3339())
                .fetch_all(&self.pool)
                .await?
            }
            _ => {
                sqlx::query(
                    "SELECT id, trace_id, timestamp, payload_json
                     FROM events
                     ORDER BY timestamp ASC",
                )
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter().map(parse_event_row).collect()
    }

    pub async fn sync_leases(&self, leases: &[Lease]) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM leases").execute(&mut *tx).await?;
        for lease in leases {
            sqlx::query(
                "INSERT INTO leases
                 (id, entity_id, trait_kind, owner, priority, desired_json,
                  reason, acquired_at, expires_at, trace_id)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(lease.id.to_string())
            .bind(&lease.entity_id)
            .bind(serde_json::to_string(&lease.trait_kind)?)
            .bind(&lease.owner)
            .bind(serde_json::to_string(&lease.priority)?)
            .bind(serde_json::to_string(&lease.desired)?)
            .bind(&lease.reason)
            .bind(lease.acquired_at.to_rfc3339())
            .bind(lease.expires_at.map(|d| d.to_rfc3339()))
            .bind(lease.trace_id.map(|u| u.to_string()))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn load_leases(&self) -> Result<Vec<Lease>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, entity_id, trait_kind, owner, priority, desired_json,
                    reason, acquired_at, expires_at, trace_id
             FROM leases",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.get("id");
            let tk_s: String = row.get("trait_kind");
            let prio_s: String = row.get("priority");
            let desired_s: String = row.get("desired_json");
            let acq_s: String = row.get("acquired_at");
            let exp_s: Option<String> = row.get("expires_at");
            let trace_s: Option<String> = row.get("trace_id");
            out.push(Lease {
                id: parse_uuid(&id_s)?,
                entity_id: row.get("entity_id"),
                trait_kind: serde_json::from_str::<TraitKind>(&tk_s)?,
                owner: row.get("owner"),
                priority: serde_json::from_str::<LeasePriority>(&prio_s)?,
                desired: serde_json::from_str::<TraitValue>(&desired_s)?,
                reason: row.get("reason"),
                acquired_at: parse_dt(&acq_s)?,
                expires_at: exp_s.as_deref().map(parse_dt).transpose()?,
                trace_id: trace_s.as_deref().map(parse_uuid).transpose()?,
            });
        }
        Ok(out)
    }

    pub async fn record_span(&self, span: &TraceSpan) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT OR REPLACE INTO traces
             (span_id, trace_id, parent_span_id, name, entity_id, started_at,
              duration_us, status, attributes_json)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(span.span_id.to_string())
        .bind(span.trace_id.to_string())
        .bind(span.parent_span_id.map(|u| u.to_string()))
        .bind(&span.name)
        .bind(&span.entity_id)
        .bind(span.started_at.to_rfc3339())
        .bind(span.duration_us)
        .bind(&span.status)
        .bind(serde_json::to_string(&span.attributes)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_traces(
        &self,
        entity_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<TraceSpan>, StoreError> {
        let rows = if let Some(eid) = entity_id {
            sqlx::query(
                "SELECT span_id, trace_id, parent_span_id, name, entity_id,
                        started_at, duration_us, status, attributes_json
                 FROM traces
                 WHERE entity_id = ?
                 ORDER BY started_at DESC LIMIT ?",
            )
            .bind(eid)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT span_id, trace_id, parent_span_id, name, entity_id,
                        started_at, duration_us, status, attributes_json
                 FROM traces
                 ORDER BY started_at DESC LIMIT ?",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };

        let mut spans = Vec::with_capacity(rows.len());
        for row in rows {
            let sid: String = row.get("span_id");
            let tid: String = row.get("trace_id");
            let pid: Option<String> = row.get("parent_span_id");
            let started: String = row.get("started_at");
            let attrs: String = row.get("attributes_json");
            spans.push(TraceSpan {
                span_id: parse_uuid(&sid)?,
                trace_id: parse_uuid(&tid)?,
                parent_span_id: pid.as_deref().map(parse_uuid).transpose()?,
                name: row.get("name"),
                entity_id: row.get("entity_id"),
                started_at: parse_dt(&started)?,
                duration_us: row.get("duration_us"),
                status: row.get("status"),
                attributes: serde_json::from_str(&attrs)?,
            });
        }
        Ok(spans)
    }

    pub async fn record_metric(
        &self,
        entity_id: &str,
        metric_name: &str,
        timestamp: DateTime<Utc>,
        value: f64,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO metrics (entity_id, metric_name, timestamp, value)
             VALUES (?, ?, ?, ?)",
        )
        .bind(entity_id)
        .bind(metric_name)
        .bind(timestamp.to_rfc3339())
        .bind(value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn query_metrics(
        &self,
        entity_id: &str,
        metric_name: &str,
        limit: i64,
    ) -> Result<Vec<MetricPoint>, StoreError> {
        let rows = sqlx::query(
            "SELECT entity_id, metric_name, timestamp, value
             FROM metrics
             WHERE entity_id = ? AND metric_name = ?
             ORDER BY timestamp DESC LIMIT ?",
        )
        .bind(entity_id)
        .bind(metric_name)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut pts = Vec::with_capacity(rows.len());
        for row in rows {
            let ts: String = row.get("timestamp");
            pts.push(MetricPoint {
                entity_id: row.get("entity_id"),
                metric_name: row.get("metric_name"),
                timestamp: parse_dt(&ts)?,
                value: row.get("value"),
            });
        }
        pts.reverse();
        Ok(pts)
    }

    pub async fn upsert_driver_health(&self, health: &DriverHealth) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT OR REPLACE INTO driver_health
             (driver, status, message, last_seen)
             VALUES (?, ?, ?, ?)",
        )
        .bind(&health.driver)
        .bind(serde_json::to_string(&health.status)?)
        .bind(&health.message)
        .bind(health.last_seen.to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn load_driver_health(&self) -> Result<Vec<DriverHealth>, StoreError> {
        let rows = sqlx::query("SELECT driver, status, message, last_seen FROM driver_health")
            .fetch_all(&self.pool)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let st: String = row.get("status");
            let ls: String = row.get("last_seen");
            out.push(DriverHealth {
                driver: row.get("driver"),
                status: serde_json::from_str::<DriverStatus>(&st)?,
                message: row.get("message"),
                last_seen: parse_dt(&ls)?,
            });
        }
        Ok(out)
    }

    pub async fn upsert_discovery(&self, dev: &DiscoveredDevice) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO discovery_inbox
             (driver, external_id, name, manufacturer, model,
              suggested_traits_json, first_seen, last_seen)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(driver, external_id) DO UPDATE SET
               name = excluded.name,
               manufacturer = COALESCE(excluded.manufacturer, discovery_inbox.manufacturer),
               model = COALESCE(excluded.model, discovery_inbox.model),
               suggested_traits_json = excluded.suggested_traits_json,
               last_seen = excluded.last_seen",
        )
        .bind(&dev.driver)
        .bind(&dev.external_id)
        .bind(&dev.name)
        .bind(&dev.manufacturer)
        .bind(&dev.model)
        .bind(serde_json::to_string(&dev.suggested_traits)?)
        .bind(dev.first_seen.to_rfc3339())
        .bind(dev.last_seen.to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn create_agent_session(
        &self,
        title: &str,
    ) -> Result<AgentSessionDetail, StoreError> {
        let id = Uuid::now_v7();
        let now = Utc::now();
        let ts = now.to_rfc3339();
        sqlx::query(
            "INSERT INTO agent_sessions (id, title, created_at, updated_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(title)
        .bind(&ts)
        .bind(&ts)
        .execute(&self.pool)
        .await?;
        Ok(AgentSessionDetail {
            id,
            title: title.to_string(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        })
    }

    pub async fn list_agent_sessions(
        &self,
        limit: i64,
    ) -> Result<Vec<AgentSessionSummary>, StoreError> {
        let rows = sqlx::query(
            "SELECT s.id, s.title, s.created_at, s.updated_at,
                    COUNT(m.id) AS message_count
             FROM agent_sessions s
             LEFT JOIN agent_messages m ON m.session_id = s.id
             GROUP BY s.id
             ORDER BY s.updated_at DESC
             LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.get("id");
            let c_s: String = row.get("created_at");
            let u_s: String = row.get("updated_at");
            out.push(AgentSessionSummary {
                id: parse_uuid(&id_s)?,
                title: row.get("title"),
                created_at: parse_dt(&c_s)?,
                updated_at: parse_dt(&u_s)?,
                message_count: row.get("message_count"),
            });
        }
        Ok(out)
    }

    pub async fn get_agent_session(
        &self,
        session_id: Uuid,
    ) -> Result<Option<AgentSessionDetail>, StoreError> {
        let row = sqlx::query(
            "SELECT id, title, created_at, updated_at
             FROM agent_sessions WHERE id = ?",
        )
        .bind(session_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let c_s: String = row.get("created_at");
        let u_s: String = row.get("updated_at");
        let msg_rows = sqlx::query(
            "SELECT id, role, content, thinking, tool_calls_json, created_at
             FROM agent_messages
             WHERE session_id = ?
             ORDER BY created_at ASC",
        )
        .bind(session_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        let mut messages = Vec::with_capacity(msg_rows.len());
        for mr in msg_rows {
            let mid: String = mr.get("id");
            let tc_s: String = mr.get("tool_calls_json");
            let mc_s: String = mr.get("created_at");
            messages.push(AgentMessageRecord {
                id: parse_uuid(&mid)?,
                role: mr.get("role"),
                content: mr.get("content"),
                thinking: mr.get("thinking"),
                tool_calls: serde_json::from_str(&tc_s)?,
                created_at: parse_dt(&mc_s)?,
            });
        }
        Ok(Some(AgentSessionDetail {
            id: session_id,
            title: row.get("title"),
            created_at: parse_dt(&c_s)?,
            updated_at: parse_dt(&u_s)?,
            messages,
        }))
    }

    pub async fn append_agent_message(
        &self,
        session_id: Uuid,
        role: &str,
        content: &str,
        thinking: &str,
        tool_calls: &[AgentToolCallRecord],
    ) -> Result<AgentMessageRecord, StoreError> {
        let id = Uuid::now_v7();
        let now = Utc::now();
        let ts = now.to_rfc3339();
        let tc_json = serde_json::to_string(tool_calls)?;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO agent_messages
             (id, session_id, role, content, thinking, tool_calls_json, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(session_id.to_string())
        .bind(role)
        .bind(content)
        .bind(thinking)
        .bind(tc_json)
        .bind(&ts)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE agent_sessions SET updated_at = ? WHERE id = ?")
            .bind(&ts)
            .bind(session_id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(AgentMessageRecord {
            id,
            role: role.to_string(),
            content: content.to_string(),
            thinking: thinking.to_string(),
            tool_calls: tool_calls.to_vec(),
            created_at: now,
        })
    }
}

fn event_meta(payload: &EventPayload) -> (&'static str, Option<&str>) {
    match payload {
        EventPayload::TraitObserved { entity_id, .. } => {
            ("trait_observed", Some(entity_id.as_str()))
        }
        EventPayload::ButtonPressed { entity_id, .. } => {
            ("button_pressed", Some(entity_id.as_str()))
        }
        EventPayload::DriverHealthChanged { .. } => ("driver_health_changed", None),
        EventPayload::LeaseAcquired { entity_id, .. } => {
            ("lease_acquired", Some(entity_id.as_str()))
        }
        EventPayload::LeaseReleased { entity_id, .. } => {
            ("lease_released", Some(entity_id.as_str()))
        }
        EventPayload::LeaseExpired { entity_id, .. } => ("lease_expired", Some(entity_id.as_str())),
        EventPayload::CommandEmitted { entity_id, .. } => {
            ("command_emitted", Some(entity_id.as_str()))
        }
        EventPayload::ShadowIntent { entity_id, .. } => ("shadow_intent", Some(entity_id.as_str())),
        EventPayload::GuardrailDenied { entity_id, .. } => {
            ("guardrail_denied", Some(entity_id.as_str()))
        }
        EventPayload::AlertEmitted { .. } => ("alert_emitted", None),
    }
}

fn parse_event_row(row: &sqlx::sqlite::SqliteRow) -> Result<KernelEvent, StoreError> {
    let id_s: String = row.get("id");
    let trace_s: String = row.get("trace_id");
    let ts_s: String = row.get("timestamp");
    let payload_s: String = row.get("payload_json");
    Ok(KernelEvent {
        id: parse_uuid(&id_s)?,
        trace_id: parse_uuid(&trace_s)?,
        timestamp: parse_dt(&ts_s)?,
        payload: serde_json::from_str(&payload_s)?,
    })
}

fn parse_uuid(s: &str) -> Result<Uuid, StoreError> {
    Uuid::parse_str(s).map_err(|e| StoreError::InvalidData(format!("uuid '{s}': {e}")))
}

fn parse_dt(s: &str) -> Result<DateTime<Utc>, StoreError> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| StoreError::InvalidData(format!("timestamp '{s}': {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use domus_core::ValueQuality;

    #[tokio::test]
    async fn roundtrip_events_leases_and_metrics() {
        let store = Store::open_in_memory().await.unwrap();
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let event = KernelEvent {
            id: Uuid::now_v7(),
            trace_id,
            timestamp: now,
            payload: EventPayload::TraitObserved {
                entity_id: "living_room.lamp".into(),
                driver: "lifx".into(),
                value: TraitValue::Switchable { on: true },
                quality: ValueQuality::Ok,
            },
        };
        store.append_event(&event).await.unwrap();
        let events = store
            .list_events(Some("living_room.lamp"), None, 10)
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, event.id);

        let lease = Lease {
            id: Uuid::now_v7(),
            entity_id: "living_room.lamp".into(),
            trait_kind: TraitKind::Switchable,
            owner: "auto:grow".into(),
            priority: LeasePriority::Automation,
            desired: TraitValue::Switchable { on: true },
            reason: "solar noon".into(),
            acquired_at: now,
            expires_at: None,
            trace_id: Some(trace_id),
        };
        store
            .sync_leases(std::slice::from_ref(&lease))
            .await
            .unwrap();
        let loaded = store.load_leases().await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].owner, "auto:grow");

        store
            .record_metric("living_room.air", "co2_ppm", now, 642.0)
            .await
            .unwrap();
        let pts = store
            .query_metrics("living_room.air", "co2_ppm", 10)
            .await
            .unwrap();
        assert_eq!(pts.len(), 1);
        assert!((pts[0].value - 642.0).abs() < 1e-6);
    }
}
