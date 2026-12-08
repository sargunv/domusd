use chrono::Utc;
use sqlx::Row;
use uuid::Uuid;

use crate::{Store, StoreError, UserRecord, UserRole, parse_dt, parse_uuid};

impl Store {
    pub async fn list_users(&self) -> Result<Vec<UserRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users ORDER BY created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_user_row).collect()
    }

    pub async fn get_user(&self, user_id: Uuid) -> Result<Option<UserRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users WHERE id = ?",
        )
        .bind(user_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(decode_user_row).transpose()
    }

    pub async fn create_user(
        &self,
        username: &str,
        email: Option<&str>,
        display_name: &str,
        role: UserRole,
        oidc_sub: Option<&str>,
    ) -> Result<UserRecord, StoreError> {
        let uname = username.trim().to_ascii_lowercase();
        if uname.is_empty() {
            return Err(StoreError::InvalidData(
                "username must not be empty".to_string(),
            ));
        }
        let dname = if display_name.trim().is_empty() {
            uname.clone()
        } else {
            display_name.trim().to_string()
        };
        let norm_email = email
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty());
        let id = Uuid::now_v7();
        let now = Utc::now();
        let ts = now.to_rfc3339();
        sqlx::query(
            "INSERT INTO users (id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at)
             VALUES (?, ?, ?, ?, ?, ?, 0, ?, NULL)",
        )
        .bind(id.to_string())
        .bind(&uname)
        .bind(&norm_email)
        .bind(&dname)
        .bind(role.as_str())
        .bind(oidc_sub)
        .bind(&ts)
        .execute(&self.pool)
        .await?;
        Ok(UserRecord {
            id,
            username: uname,
            email: norm_email,
            display_name: dname,
            role,
            oidc_sub: oidc_sub.map(ToString::to_string),
            disabled: false,
            created_at: now,
            last_seen_at: None,
        })
    }

    pub async fn update_user(
        &self,
        user_id: Uuid,
        display_name: Option<&str>,
        email: Option<Option<&str>>,
        role: Option<UserRole>,
        disabled: Option<bool>,
    ) -> Result<Option<UserRecord>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

        let existing = sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users WHERE id = ?",
        )
        .bind(user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = existing else {
            tx.rollback().await?;
            return Ok(None);
        };
        let mut user = decode_user_row(&row)?;

        let demoting_or_disabling_admin = user.role == UserRole::Admin
            && !user.disabled
            && (role.is_some_and(|r| r != UserRole::Admin) || disabled == Some(true));
        if demoting_or_disabling_admin {
            let active_admins: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0",
            )
            .fetch_one(&mut *tx)
            .await?;
            if active_admins <= 1 {
                return Err(StoreError::InvalidData(
                    "cannot demote or disable the last active admin".to_string(),
                ));
            }
        }

        if let Some(dn) = display_name.filter(|s| !s.trim().is_empty()) {
            user.display_name = dn.trim().to_string();
        }
        if let Some(em) = email {
            user.email = em
                .map(|e| e.trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty());
        }
        if let Some(r) = role {
            user.role = r;
        }
        if let Some(d) = disabled {
            user.disabled = d;
        }

        sqlx::query(
            "UPDATE users SET display_name = ?, email = ?, role = ?, disabled = ? WHERE id = ?",
        )
        .bind(&user.display_name)
        .bind(&user.email)
        .bind(user.role.as_str())
        .bind(i64::from(user.disabled))
        .bind(user_id.to_string())
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(Some(user))
    }

    pub async fn delete_user(&self, user_id: Uuid) -> Result<bool, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

        let existing = sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users WHERE id = ?",
        )
        .bind(user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = existing else {
            tx.rollback().await?;
            return Ok(false);
        };
        let user = decode_user_row(&row)?;
        if user.role == UserRole::Admin && !user.disabled {
            let active_admins: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0",
            )
            .fetch_one(&mut *tx)
            .await?;
            if active_admins <= 1 {
                return Err(StoreError::InvalidData(
                    "cannot delete the last active admin".to_string(),
                ));
            }
        }
        let r = sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(user_id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(r.rows_affected() > 0)
    }

    /// Resolves an externally authenticated identity (OIDC or trusted reverse
    /// proxy header) against the `users` table.
    pub async fn resolve_or_bootstrap_user(
        &self,
        username: &str,
        email: Option<&str>,
        display_name: Option<&str>,
        oidc_sub: Option<&str>,
        bootstrap_admins: &[String],
    ) -> Result<Option<UserRecord>, StoreError> {
        const LAST_SEEN_REFRESH: chrono::Duration = chrono::Duration::minutes(5);

        let uname = username.trim().to_ascii_lowercase();
        let norm_email = email
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty());

        let fast_found = {
            let mut conn = self.pool.acquire().await?;
            find_user_row(&mut conn, &uname, norm_email.as_deref(), oidc_sub).await?
        };
        if let Some(row) = fast_found {
            let mut user = decode_user_row(&row)?;
            if user.disabled {
                return Ok(None);
            }
            let needs_oidc_link = user.oidc_sub.is_none() && oidc_sub.is_some();
            if !needs_oidc_link {
                let now = Utc::now();
                let stale = user
                    .last_seen_at
                    .is_none_or(|prev| now.signed_duration_since(prev) >= LAST_SEEN_REFRESH);
                if stale {
                    let ts = now.to_rfc3339();
                    if sqlx::query("UPDATE users SET last_seen_at = ? WHERE id = ?")
                        .bind(&ts)
                        .bind(user.id.to_string())
                        .execute(&self.pool)
                        .await
                        .is_ok()
                    {
                        user.last_seen_at = Some(now);
                    }
                }
                return Ok(Some(user));
            }
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let found = find_user_row(&mut tx, &uname, norm_email.as_deref(), oidc_sub).await?;

        let now = Utc::now();
        let ts = now.to_rfc3339();
        if let Some(row) = found {
            let mut user = decode_user_row(&row)?;
            if user.disabled {
                tx.rollback().await?;
                return Ok(None);
            }
            if user.oidc_sub.is_none() && oidc_sub.is_some() {
                user.oidc_sub = oidc_sub.map(ToString::to_string);
                sqlx::query("UPDATE users SET oidc_sub = ?, last_seen_at = ? WHERE id = ?")
                    .bind(&user.oidc_sub)
                    .bind(&ts)
                    .bind(user.id.to_string())
                    .execute(&mut *tx)
                    .await?;
                user.last_seen_at = Some(now);
            }
            tx.commit().await?;
            return Ok(Some(user));
        }

        let total_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&mut *tx)
            .await?;
        let is_bootstrap_admin = total_users == 0
            || bootstrap_admins.iter().any(|a| {
                a.eq_ignore_ascii_case(&uname)
                    || norm_email
                        .as_deref()
                        .is_some_and(|e| a.eq_ignore_ascii_case(e))
            });
        if is_bootstrap_admin {
            let dname = display_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&uname)
                .to_string();
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO users (id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at)
                 VALUES (?, ?, ?, ?, 'admin', ?, 0, ?, ?)",
            )
            .bind(id.to_string())
            .bind(&uname)
            .bind(&norm_email)
            .bind(&dname)
            .bind(oidc_sub)
            .bind(&ts)
            .bind(&ts)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(Some(UserRecord {
                id,
                username: uname,
                email: norm_email,
                display_name: dname,
                role: UserRole::Admin,
                oidc_sub: oidc_sub.map(ToString::to_string),
                disabled: false,
                created_at: now,
                last_seen_at: Some(now),
            }));
        }

        tx.rollback().await?;
        Ok(None)
    }
}

async fn find_user_row(
    conn: &mut sqlx::SqliteConnection,
    uname: &str,
    norm_email: Option<&str>,
    oidc_sub: Option<&str>,
) -> Result<Option<sqlx::sqlite::SqliteRow>, StoreError> {
    if let Some(sub) = oidc_sub {
        let by_sub = sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users WHERE oidc_sub = ?",
        )
        .bind(sub)
        .fetch_optional(&mut *conn)
        .await?;
        match by_sub {
            Some(r) => Ok(Some(r)),
            None if norm_email.is_some() => Ok(sqlx::query(
                "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
                 FROM users WHERE oidc_sub IS NULL AND email = ?",
            )
            .bind(norm_email)
            .fetch_optional(&mut *conn)
            .await?),
            None => Ok(None),
        }
    } else if norm_email.is_some() {
        Ok(sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users WHERE username = ? OR email = ?",
        )
        .bind(uname)
        .bind(norm_email)
        .fetch_optional(&mut *conn)
        .await?)
    } else {
        Ok(sqlx::query(
            "SELECT id, username, email, display_name, role, oidc_sub, disabled, created_at, last_seen_at
             FROM users WHERE username = ?",
        )
        .bind(uname)
        .fetch_optional(&mut *conn)
        .await?)
    }
}

fn decode_user_row(row: &sqlx::sqlite::SqliteRow) -> Result<UserRecord, StoreError> {
    let id_s: String = row.get("id");
    let role_s: String = row.get("role");
    let created_s: String = row.get("created_at");
    let last_seen_s: Option<String> = row.get("last_seen_at");
    let disabled_i: i64 = row.get("disabled");
    Ok(UserRecord {
        id: parse_uuid(&id_s)?,
        username: row.get("username"),
        email: row.get("email"),
        display_name: row.get("display_name"),
        role: UserRole::parse(&role_s)?,
        oidc_sub: row.get("oidc_sub"),
        disabled: disabled_i != 0,
        created_at: parse_dt(&created_s)?,
        last_seen_at: last_seen_s.as_deref().map(parse_dt).transpose()?,
    })
}
