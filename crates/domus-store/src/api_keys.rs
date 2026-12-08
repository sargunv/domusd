use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    ApiKeyRecord, CreatedApiKey, Store, StoreError, UserRecord, UserRole, parse_dt, parse_uuid,
};

pub const API_KEY_PREFIX: &str = "domus_";
const DISPLAY_PREFIX_LEN: usize = 12;

/// Constant-time byte slice equality for secrets and token digests.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn generate_token() -> String {
    let mut raw = [0u8; 32];
    rand::rng().fill_bytes(&mut raw);
    format!("{API_KEY_PREFIX}{}", URL_SAFE_NO_PAD.encode(raw))
}

impl Store {
    pub async fn list_api_keys(&self) -> Result<Vec<ApiKeyRecord>, StoreError> {
        let rows = sqlx::query(
            // An owned key acts with its owner's current role, so report that.
            "SELECT k.id, k.name, k.key_prefix, COALESCE(u.role, k.role) AS role, k.created_by,
                    k.user_id, k.created_at, k.expires_at, k.last_used_at
             FROM api_keys k
             LEFT JOIN users u ON u.id = k.user_id
             WHERE k.revoked_at IS NULL
             ORDER BY k.created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_api_key_row).collect()
    }

    pub async fn create_api_key(
        &self,
        name: &str,
        role: UserRole,
        created_by: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<CreatedApiKey, StoreError> {
        self.insert_api_key(name, role, created_by, None, expires_at)
            .await
    }

    /// Mints a non-expiring key that acts as `user` (see [`ApiKeyRecord::user_id`]).
    pub async fn create_user_api_key(
        &self,
        name: &str,
        user: &UserRecord,
    ) -> Result<CreatedApiKey, StoreError> {
        self.insert_api_key(name, user.role, &user.username, Some(user.id), None)
            .await
    }

    async fn insert_api_key(
        &self,
        name: &str,
        role: UserRole,
        created_by: &str,
        user_id: Option<Uuid>,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<CreatedApiKey, StoreError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(StoreError::InvalidData(
                "API key name must not be empty".to_string(),
            ));
        }
        let now = Utc::now();
        if let Some(exp) = expires_at
            && exp <= now
        {
            return Err(StoreError::InvalidData(
                "API key expiration must be in the future".to_string(),
            ));
        }

        let id = Uuid::now_v7();
        let token = generate_token();
        let key_prefix: String = token.chars().take(DISPLAY_PREFIX_LEN).collect();
        let key_hash = hash_token(&token);
        let ts = now.to_rfc3339();

        sqlx::query(
            "INSERT INTO api_keys
             (id, name, key_prefix, key_hash, role, created_by, user_id, created_at, expires_at, last_used_at, revoked_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL)",
        )
        .bind(id.to_string())
        .bind(trimmed)
        .bind(&key_prefix)
        .bind(&key_hash)
        .bind(role.as_str())
        .bind(created_by)
        .bind(user_id.map(|u| u.to_string()))
        .bind(&ts)
        .bind(expires_at.map(|d| d.to_rfc3339()))
        .execute(&self.pool)
        .await?;

        Ok(CreatedApiKey {
            key: ApiKeyRecord {
                id,
                name: trimmed.to_string(),
                key_prefix,
                role,
                created_by: created_by.to_string(),
                user_id,
                created_at: now,
                expires_at,
                last_used_at: None,
            },
            token,
        })
    }

    pub async fn revoke_api_key(&self, id: Uuid) -> Result<bool, StoreError> {
        let ts = Utc::now().to_rfc3339();
        let r =
            sqlx::query("UPDATE api_keys SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
                .bind(&ts)
                .bind(id.to_string())
                .execute(&self.pool)
                .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Validates a `domus_...` bearer token against stored SHA-256 hashes.
    /// Throttles `last_used_at` writes to avoid write contention on API bursts.
    pub async fn verify_api_key(
        &self,
        raw_token: &str,
    ) -> Result<Option<ApiKeyRecord>, StoreError> {
        const LAST_USED_REFRESH: chrono::Duration = chrono::Duration::minutes(5);

        if !raw_token.starts_with(API_KEY_PREFIX) {
            return Ok(None);
        }
        let candidate_hash = hash_token(raw_token);
        let row = sqlx::query(
            "SELECT id, name, key_prefix, key_hash, role, created_by, user_id, created_at, expires_at, last_used_at
             FROM api_keys
             WHERE key_hash = ? AND revoked_at IS NULL",
        )
        .bind(&candidate_hash)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let stored_hash: String = row.get("key_hash");
        if !ct_eq(stored_hash.as_bytes(), candidate_hash.as_bytes()) {
            return Ok(None);
        }
        let mut record = decode_api_key_row(&row)?;
        let now = Utc::now();
        if record.expires_at.is_some_and(|exp| exp <= now) {
            return Ok(None);
        }

        let stale = record
            .last_used_at
            .is_none_or(|prev| now.signed_duration_since(prev) >= LAST_USED_REFRESH);
        if stale {
            let ts = now.to_rfc3339();
            if sqlx::query("UPDATE api_keys SET last_used_at = ? WHERE id = ?")
                .bind(&ts)
                .bind(record.id.to_string())
                .execute(&self.pool)
                .await
                .is_ok()
            {
                record.last_used_at = Some(now);
            }
        }
        Ok(Some(record))
    }
}

fn decode_api_key_row(row: &sqlx::sqlite::SqliteRow) -> Result<ApiKeyRecord, StoreError> {
    let id_s: String = row.get("id");
    let role_s: String = row.get("role");
    let created_s: String = row.get("created_at");
    let expires_s: Option<String> = row.get("expires_at");
    let last_used_s: Option<String> = row.get("last_used_at");
    let user_id_s: Option<String> = row.get("user_id");
    Ok(ApiKeyRecord {
        id: parse_uuid(&id_s)?,
        name: row.get("name"),
        key_prefix: row.get("key_prefix"),
        role: UserRole::parse(&role_s)?,
        created_by: row.get("created_by"),
        user_id: user_id_s.as_deref().map(parse_uuid).transpose()?,
        created_at: parse_dt(&created_s)?,
        expires_at: expires_s.as_deref().map(parse_dt).transpose()?,
        last_used_at: last_used_s.as_deref().map(parse_dt).transpose()?,
    })
}
