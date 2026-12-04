use std::collections::HashMap;

use chrono::Utc;
use sqlx::Row;

use crate::{SecretRecord, Store, StoreError, parse_dt};

fn validate_secret_name(name: &str) -> Result<String, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(StoreError::InvalidData(
            "secret name must be 1–128 characters".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(StoreError::InvalidData(
            "secret name may only contain ASCII letters, digits, `_`, and `-`".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

impl Store {
    /// List stored secret metadata (never returns plaintext secret values).
    pub async fn list_secrets(&self) -> Result<Vec<SecretRecord>, StoreError> {
        let rows =
            sqlx::query("SELECT name, description, updated_at FROM secrets ORDER BY name ASC")
                .fetch_all(&self.pool)
                .await?;
        rows.iter()
            .map(|r| {
                let updated_raw: String = r.try_get("updated_at")?;
                Ok(SecretRecord {
                    name: r.try_get("name")?,
                    description: r.try_get("description")?,
                    updated_at: parse_dt(&updated_raw)?,
                })
            })
            .collect()
    }

    /// Fetch a single stored secret value (internal runtime use only).
    pub async fn get_secret(&self, name: &str) -> Result<Option<String>, StoreError> {
        let row = sqlx::query("SELECT value FROM secrets WHERE name = ?")
            .bind(name.trim())
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(r) => Ok(Some(r.try_get("value")?)),
            None => Ok(None),
        }
    }

    /// Load all stored secrets as a `name -> value` map for driver startup.
    pub async fn load_all_secrets(&self) -> Result<HashMap<String, String>, StoreError> {
        let rows = sqlx::query("SELECT name, value FROM secrets")
            .fetch_all(&self.pool)
            .await?;
        let mut out = HashMap::with_capacity(rows.len());
        for r in rows {
            let name: String = r.try_get("name")?;
            let value: String = r.try_get("value")?;
            if !value.trim().is_empty() {
                out.insert(name, value);
            }
        }
        Ok(out)
    }

    /// Insert or update a secret value in SQLite.
    pub async fn set_secret(
        &self,
        name: &str,
        value: &str,
        description: &str,
    ) -> Result<SecretRecord, StoreError> {
        let key = validate_secret_name(name)?;
        let val = value.trim();
        if val.is_empty() {
            return Err(StoreError::InvalidData(
                "secret value must not be empty".to_string(),
            ));
        }
        let desc = description.trim().to_string();
        let now = Utc::now();
        let ts = now.to_rfc3339();
        sqlx::query(
            "INSERT INTO secrets (name, value, description, updated_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(name) DO UPDATE SET
               value = excluded.value,
               description = CASE
                 WHEN excluded.description != '' THEN excluded.description
                 ELSE secrets.description
               END,
               updated_at = excluded.updated_at",
        )
        .bind(&key)
        .bind(val)
        .bind(&desc)
        .bind(&ts)
        .execute(&self.pool)
        .await?;

        let stored_desc: String =
            sqlx::query_scalar("SELECT description FROM secrets WHERE name = ?")
                .bind(&key)
                .fetch_one(&self.pool)
                .await?;

        Ok(SecretRecord {
            name: key,
            description: stored_desc,
            updated_at: now,
        })
    }

    /// Delete a stored secret by name.
    pub async fn delete_secret(&self, name: &str) -> Result<bool, StoreError> {
        let res = sqlx::query("DELETE FROM secrets WHERE name = ?")
            .bind(name.trim())
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }
}
