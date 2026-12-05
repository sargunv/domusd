use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use domus_core::{
    AutomationState, DiscoveredDevice, DriverHealth, DriverStatus, EventPayload, KernelEvent,
    Lease, LeasePriority, TraceSpan, TraitKind, TraitValue,
};
use sqlx::Row;

use crate::{MetricPoint, Store, StoreError, parse_dt, parse_uuid};

impl Store {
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

        rows.iter().map(parse_event_row).collect()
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

    /// Removes persisted `driver_health` rows whose driver name is no longer in
    /// `keep` (e.g. after a bridge is removed from `domusd.toml`).
    pub async fn prune_driver_health(
        &self,
        keep: &std::collections::BTreeSet<String>,
    ) -> Result<u64, StoreError> {
        let rows = sqlx::query("SELECT driver FROM driver_health")
            .fetch_all(&self.pool)
            .await?;
        let mut deleted = 0u64;
        for row in rows {
            let driver: String = row.get("driver");
            if !keep.contains(&driver) {
                let res = sqlx::query("DELETE FROM driver_health WHERE driver = ?")
                    .bind(&driver)
                    .execute(&self.pool)
                    .await?;
                deleted += res.rows_affected();
            }
        }
        Ok(deleted)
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

    pub async fn load_virtual_states(
        &self,
    ) -> Result<BTreeMap<(String, TraitKind), TraitValue>, StoreError> {
        let rows = sqlx::query(
            "SELECT entity_id, trait_kind, value_json
             FROM virtual_entity_state
             ORDER BY entity_id ASC, trait_kind ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = BTreeMap::new();
        for row in rows {
            let entity_id: String = row.get("entity_id");
            let kind_s: String = row.get("trait_kind");
            let value_s: String = row.get("value_json");
            let kind: TraitKind = serde_json::from_str(&format!("\"{kind_s}\""))?;
            let value: TraitValue = serde_json::from_str(&value_s)?;
            out.insert((entity_id, kind), value);
        }
        Ok(out)
    }

    pub async fn upsert_virtual_state(
        &self,
        entity_id: &str,
        value: &TraitValue,
        updated_at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO virtual_entity_state (entity_id, trait_kind, value_json, updated_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(entity_id, trait_kind) DO UPDATE SET
               value_json = excluded.value_json,
               updated_at = excluded.updated_at",
        )
        .bind(entity_id)
        .bind(value.kind().as_str())
        .bind(serde_json::to_string(value)?)
        .bind(updated_at.to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn load_automation_states(
        &self,
    ) -> Result<BTreeMap<String, AutomationState>, StoreError> {
        let rows = sqlx::query(
            "SELECT name, enabled, updated_at, updated_by
             FROM automation_state
             ORDER BY name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = BTreeMap::new();
        for row in rows {
            let name: String = row.get("name");
            let enabled_i: i64 = row.get("enabled");
            let updated_s: String = row.get("updated_at");
            let updated_by: String = row.get("updated_by");
            out.insert(
                name,
                AutomationState {
                    enabled: enabled_i != 0,
                    updated_at: parse_dt(&updated_s)?,
                    updated_by,
                },
            );
        }
        Ok(out)
    }

    pub async fn upsert_automation_state(
        &self,
        name: &str,
        state: &AutomationState,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO automation_state (name, enabled, updated_at, updated_by)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(name) DO UPDATE SET
               enabled = excluded.enabled,
               updated_at = excluded.updated_at,
               updated_by = excluded.updated_by",
        )
        .bind(name)
        .bind(if state.enabled { 1_i64 } else { 0_i64 })
        .bind(state.updated_at.to_rfc3339())
        .bind(&state.updated_by)
        .execute(&self.pool)
        .await?;
        Ok(())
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
        EventPayload::AutomationToggled { .. } => ("automation_toggled", None),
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
