use chrono::Utc;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    AgentAttachment, AgentMessagePart, AgentMessageRecord, AgentSessionDetail, AgentSessionSummary,
    AgentToolCallRecord, Store, StoreError, parse_dt, parse_uuid,
};

impl Store {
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
            "SELECT id, role, content, thinking, tool_calls_json, parts_json, attachments_json, created_at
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
            let role: String = mr.get("role");
            let content: String = mr.get("content");
            let thinking: String = mr.get("thinking");
            let tc_s: String = mr.get("tool_calls_json");
            let parts_s: String = mr.get("parts_json");
            let att_s: String = mr.get("attachments_json");
            let mc_s: String = mr.get("created_at");
            let tool_calls: Vec<AgentToolCallRecord> = serde_json::from_str(&tc_s)?;
            let parts: Vec<AgentMessagePart> = serde_json::from_str(&parts_s).unwrap_or_default();
            let attachments: Vec<AgentAttachment> =
                serde_json::from_str(&att_s).unwrap_or_default();
            messages.push(AgentMessageRecord {
                id: parse_uuid(&mid)?,
                role,
                content,
                thinking,
                tool_calls,
                parts,
                attachments,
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

    pub async fn rename_agent_session(
        &self,
        session_id: Uuid,
        title: &str,
    ) -> Result<bool, StoreError> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(StoreError::InvalidData(
                "session title must not be empty".to_string(),
            ));
        }
        let r = sqlx::query("UPDATE agent_sessions SET title = ? WHERE id = ?")
            .bind(trimmed)
            .bind(session_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Conditionally renames a session only if its current title still matches
    /// `expected_title` (prevents background auto-titling from clobbering a
    /// concurrent manual rename).
    pub async fn rename_agent_session_if_title(
        &self,
        session_id: Uuid,
        expected_title: &str,
        new_title: &str,
    ) -> Result<bool, StoreError> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let r = sqlx::query("UPDATE agent_sessions SET title = ? WHERE id = ? AND title = ?")
            .bind(trimmed)
            .bind(session_id.to_string())
            .bind(expected_title)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_agent_session(&self, session_id: Uuid) -> Result<bool, StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM agent_messages WHERE session_id = ?")
            .bind(session_id.to_string())
            .execute(&mut *tx)
            .await?;
        let r = sqlx::query("DELETE FROM agent_sessions WHERE id = ?")
            .bind(session_id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn append_agent_message(
        &self,
        session_id: Uuid,
        role: &str,
        content: &str,
        thinking: &str,
        tool_calls: &[AgentToolCallRecord],
        parts: &[AgentMessagePart],
    ) -> Result<AgentMessageRecord, StoreError> {
        self.append_agent_message_with_attachments(
            session_id,
            role,
            content,
            thinking,
            tool_calls,
            parts,
            &[],
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn append_agent_message_with_attachments(
        &self,
        session_id: Uuid,
        role: &str,
        content: &str,
        thinking: &str,
        tool_calls: &[AgentToolCallRecord],
        parts: &[AgentMessagePart],
        attachments: &[AgentAttachment],
    ) -> Result<AgentMessageRecord, StoreError> {
        let id = Uuid::now_v7();
        let now = Utc::now();
        let ts = now.to_rfc3339();
        let tc_json = serde_json::to_string(tool_calls)?;
        let parts_json = serde_json::to_string(parts)?;
        let att_json = serde_json::to_string(attachments)?;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO agent_messages
             (id, session_id, role, content, thinking, tool_calls_json, parts_json, attachments_json, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(session_id.to_string())
        .bind(role)
        .bind(content)
        .bind(thinking)
        .bind(tc_json)
        .bind(parts_json)
        .bind(att_json)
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
            parts: parts.to_vec(),
            attachments: attachments.to_vec(),
            created_at: now,
        })
    }
}
