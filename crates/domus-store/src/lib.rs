mod agent;
mod api_keys;
mod models;
mod secrets;
mod telemetry;
mod users;

use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use thiserror::Error;
use uuid::Uuid;

pub use api_keys::{API_KEY_PREFIX, ct_eq};
pub use models::{
    AgentAttachment, AgentMessagePart, AgentMessageRecord, AgentSessionDetail, AgentSessionSummary,
    AgentToolCallRecord, ApiKeyRecord, ConfigProposalRecord, ConfigProposalStatus, CreatedApiKey,
    MetricPoint, SecretRecord, ToolPartStatus, UserRecord, UserRole,
};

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
}

pub(crate) fn parse_uuid(s: &str) -> Result<Uuid, StoreError> {
    Uuid::parse_str(s).map_err(|e| StoreError::InvalidData(format!("uuid '{s}': {e}")))
}

pub(crate) fn parse_dt(s: &str) -> Result<DateTime<Utc>, StoreError> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| StoreError::InvalidData(format!("timestamp '{s}': {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use domus_core::{
        EventPayload, KernelEvent, Lease, LeasePriority, TraitKind, TraitValue, ValueQuality,
    };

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

    #[tokio::test]
    async fn preserves_chronological_agent_parts_and_user_rbac() {
        let store = Store::open_in_memory().await.unwrap();

        let session = store.create_agent_session("Interleaved").await.unwrap();
        let parts = vec![
            AgentMessagePart::Reasoning {
                text: "Checking drivers first.".into(),
            },
            AgentMessagePart::ToolCall {
                id: "call_1".into(),
                tool: "list_drivers".into(),
                arguments: serde_json::json!({}),
                status: ToolPartStatus::Ok,
                result: Some("[]".into()),
            },
            AgentMessagePart::Reasoning {
                text: "All healthy, writing answer.".into(),
            },
            AgentMessagePart::Text {
                text: "Everything looks healthy.".into(),
            },
        ];
        store
            .append_agent_message(
                session.id,
                "assistant",
                "Everything looks healthy.",
                "",
                &[],
                &parts,
            )
            .await
            .unwrap();
        let loaded = store.get_agent_session(session.id).await.unwrap().unwrap();
        assert_eq!(loaded.messages[0].parts, parts);

        let admin = store
            .resolve_or_bootstrap_user("alice", Some("alice@example.com"), Some("Alice"), None, &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(admin.role, UserRole::Admin);

        assert!(
            store
                .resolve_or_bootstrap_user("bob", Some("bob@example.com"), Some("Bob"), None, &[])
                .await
                .unwrap()
                .is_none()
        );

        assert!(store.delete_user(admin.id).await.is_err());
        assert!(
            store
                .update_user(admin.id, None, None, Some(UserRole::Member), None)
                .await
                .is_err()
        );

        let bob = store
            .create_user(
                "bob",
                Some("bob@example.com"),
                "Bob",
                UserRole::Member,
                None,
            )
            .await
            .unwrap();
        let bob_login = store
            .resolve_or_bootstrap_user(
                "bob",
                Some("bob@example.com"),
                Some("Bob"),
                Some("sub-bob"),
                &[],
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bob_login.id, bob.id);
        assert_eq!(bob_login.role, UserRole::Member);
        assert_eq!(bob_login.oidc_sub.as_deref(), Some("sub-bob"));

        assert!(
            store
                .resolve_or_bootstrap_user(
                    "bob",
                    Some("bob@example.com"),
                    Some("Impostor"),
                    Some("sub-other"),
                    &[],
                )
                .await
                .unwrap()
                .is_none()
        );

        let _carol = store
            .create_user(
                "carol",
                Some("carol@example.com"),
                "Carol",
                UserRole::Member,
                None,
            )
            .await
            .unwrap();
        assert!(
            store
                .resolve_or_bootstrap_user("carol", None, Some("Carol"), Some("sub-carol"), &[])
                .await
                .unwrap()
                .is_none()
        );

        let cleared = store
            .update_user(bob.id, None, Some(None), None, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cleared.email, None);

        let first_seen = admin.last_seen_at;
        let second = store
            .resolve_or_bootstrap_user("alice", Some("alice@example.com"), Some("Alice"), None, &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second.last_seen_at, first_seen);

        let mut futs = Vec::new();
        for _ in 0..16 {
            let s = store.clone();
            futs.push(tokio::spawn(async move {
                s.resolve_or_bootstrap_user(
                    "alice",
                    Some("alice@example.com"),
                    Some("Alice"),
                    None,
                    &[],
                )
                .await
            }));
        }
        for f in futs {
            let u = f.await.unwrap().unwrap().unwrap();
            assert_eq!(u.id, admin.id);
        }
    }

    #[tokio::test]
    async fn api_keys_create_verify_expire_and_revoke() {
        let store = Store::open_in_memory().await.unwrap();

        let created = store
            .create_api_key("External Agent", UserRole::Member, "alice", None)
            .await
            .unwrap();
        assert!(created.token.starts_with(API_KEY_PREFIX));
        assert!(created.token.starts_with(&created.key.key_prefix));
        assert_eq!(created.key.role, UserRole::Member);

        let listed = store.list_api_keys().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, created.key.id);

        // Wrong token rejected
        assert!(store.verify_api_key("domus_wrong").await.unwrap().is_none());
        assert!(
            store
                .verify_api_key("not-a-domus-key")
                .await
                .unwrap()
                .is_none()
        );

        // Valid token verified + last_used_at stamped
        let verified = store.verify_api_key(&created.token).await.unwrap().unwrap();
        assert_eq!(verified.id, created.key.id);
        assert!(verified.last_used_at.is_some());

        // Revoked token rejected and hidden from active list
        assert!(store.revoke_api_key(created.key.id).await.unwrap());
        assert!(!store.revoke_api_key(created.key.id).await.unwrap());
        assert!(
            store
                .verify_api_key(&created.token)
                .await
                .unwrap()
                .is_none()
        );
        assert!(store.list_api_keys().await.unwrap().is_empty());

        // Past expiration rejected on creation
        let past = Utc::now() - chrono::Duration::seconds(10);
        assert!(
            store
                .create_api_key("Expired", UserRole::Guest, "alice", Some(past))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn user_api_keys_follow_their_owner() {
        let store = Store::open_in_memory().await.unwrap();
        let user = store
            .create_user("pat", None, "Pat", UserRole::Member, None)
            .await
            .unwrap();
        let created = store.create_user_api_key("Phone", &user).await.unwrap();
        assert_eq!(created.key.user_id, Some(user.id));
        assert_eq!(created.key.role, UserRole::Member);
        assert_eq!(created.key.expires_at, None);

        let verified = store.verify_api_key(&created.token).await.unwrap().unwrap();
        assert_eq!(verified.user_id, Some(user.id));
        assert_eq!(store.get_user(user.id).await.unwrap().unwrap().id, user.id);

        // Deleting the owner deletes their keys.
        assert!(store.delete_user(user.id).await.unwrap());
        assert!(store.get_user(user.id).await.unwrap().is_none());
        assert!(
            store
                .verify_api_key(&created.token)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn secrets_store_crud_and_validation() {
        let store = Store::open_in_memory().await.unwrap();
        assert!(store.list_secrets().await.unwrap().is_empty());

        let rec = store
            .set_secret("DOMUSD_SMARTHQ_REFRESH_TOKEN", "rt_abc", "SmartHQ token")
            .await
            .unwrap();
        assert_eq!(rec.name, "DOMUSD_SMARTHQ_REFRESH_TOKEN");
        assert_eq!(rec.description, "SmartHQ token");
        assert_eq!(
            store
                .get_secret("DOMUSD_SMARTHQ_REFRESH_TOKEN")
                .await
                .unwrap()
                .as_deref(),
            Some("rt_abc")
        );

        // Rotating value preserves existing description when new description is empty.
        let rec2 = store
            .set_secret("DOMUSD_SMARTHQ_REFRESH_TOKEN", "rt_rotated", "")
            .await
            .unwrap();
        assert_eq!(rec2.description, "SmartHQ token");
        assert_eq!(
            store
                .load_all_secrets()
                .await
                .unwrap()
                .get("DOMUSD_SMARTHQ_REFRESH_TOKEN")
                .map(String::as_str),
            Some("rt_rotated")
        );

        // Rejects invalid secret names.
        assert!(store.set_secret("bad name!", "val", "").await.is_err());

        assert!(
            store
                .delete_secret("DOMUSD_SMARTHQ_REFRESH_TOKEN")
                .await
                .unwrap()
        );
        assert!(store.list_secrets().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn config_proposal_lifecycle() {
        let store = Store::open_in_memory().await.unwrap();
        let created = store
            .create_config_proposal(
                "topology/home.toml",
                "feat(topology): add oven light",
                "old",
                "new",
                "abc123",
                12,
            )
            .await
            .unwrap();
        assert_eq!(created.status, ConfigProposalStatus::Pending);
        assert_eq!(created.commit_hash, None);

        let fetched = store
            .get_config_proposal(created.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fetched.new_content, "new");
        assert_eq!(fetched.simulation_actions, 12);

        let (applied, changed) = store
            .mark_config_proposal_applied(created.id, Some("deadbee"))
            .await
            .unwrap()
            .unwrap();
        assert!(changed);
        assert_eq!(applied.status, ConfigProposalStatus::Applied);
        assert_eq!(applied.commit_hash.as_deref(), Some("deadbee"));
        assert!(applied.resolved_at.is_some());

        // Dismissing an already-applied proposal is a no-op with changed=false.
        let (still_applied, changed_dismiss) = store
            .mark_config_proposal_dismissed(created.id)
            .await
            .unwrap()
            .unwrap();
        assert!(!changed_dismiss);
        assert_eq!(still_applied.status, ConfigProposalStatus::Applied);

        let created2 = store
            .create_config_proposal("topology/home.toml", "test", "a", "b", "sha", 0)
            .await
            .unwrap();
        let (dismissed, changed2) = store
            .mark_config_proposal_dismissed(created2.id)
            .await
            .unwrap()
            .unwrap();
        assert!(changed2);
        assert_eq!(dismissed.status, ConfigProposalStatus::Dismissed);
    }

    #[tokio::test]
    async fn prune_driver_health_drops_unconfigured_drivers() {
        let store = Store::open_in_memory().await.unwrap();
        let now = Utc::now();
        for driver in ["lifx", "home_assistant", "ha:nest"] {
            store
                .upsert_driver_health(&domus_core::DriverHealth {
                    driver: driver.to_string(),
                    status: domus_core::DriverStatus::Healthy,
                    message: None,
                    last_seen: now,
                })
                .await
                .unwrap();
        }
        let keep = std::collections::BTreeSet::from(["lifx".to_string()]);
        let pruned = store.prune_driver_health(&keep).await.unwrap();
        assert_eq!(pruned, 2);
        let remaining = store.load_driver_health().await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].driver, "lifx");
    }
}
