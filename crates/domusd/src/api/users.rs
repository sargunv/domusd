use axum::Json;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, Utc};
use domus_store::UserRole;
use serde::Deserialize;

use super::auth::AuthPrincipal;
use super::error::{ApiError, ApiResult, parse_uuid_param};
use crate::runtime::KernelRuntime;

fn deserialize_optional_nullable<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

#[derive(Deserialize)]
pub struct CreateUserRequest {
    username: String,
    email: Option<String>,
    display_name: Option<String>,
    role: UserRole,
}

#[derive(Deserialize)]
pub struct UpdateUserRequest {
    display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    email: Option<Option<String>>,
    role: Option<UserRole>,
    disabled: Option<bool>,
}

pub async fn list_users(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let users = rt.store.list_users().await?;
    Ok(Json(serde_json::json!({ "users": users })))
}

pub async fn create_user(
    State(rt): State<KernelRuntime>,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<impl IntoResponse> {
    let dname = req
        .display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&req.username);
    let user = rt
        .store
        .create_user(&req.username, req.email.as_deref(), dname, req.role, None)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok((StatusCode::CREATED, Json(user)))
}

pub async fn update_user(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserRequest>,
) -> ApiResult<impl IntoResponse> {
    let uid = parse_uuid_param(&id, "user id")?;
    let email_opt = req.email.as_ref().map(|inner| inner.as_deref());
    let user = rt
        .store
        .update_user(
            uid,
            req.display_name.as_deref(),
            email_opt,
            req.role,
            req.disabled,
        )
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?
        .ok_or_else(|| ApiError::not_found("user not found"))?;
    Ok(Json(user))
}

pub async fn delete_user(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let uid = parse_uuid_param(&id, "user id")?;
    let deleted = rt
        .store
        .delete_user(uid)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    if !deleted {
        return Err(ApiError::not_found("user not found"));
    }
    Ok(Json(serde_json::json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Revocable API keys
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct CreateApiKeyRequest {
    name: String,
    role: UserRole,
    /// Optional lifetime in days (1..=3650). Omit for a non-expiring key.
    expires_in_days: Option<i64>,
}

pub async fn list_api_keys(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let api_keys = rt.store.list_api_keys().await?;
    Ok(Json(serde_json::json!({ "api_keys": api_keys })))
}

pub async fn create_api_key(
    State(rt): State<KernelRuntime>,
    Extension(principal): Extension<AuthPrincipal>,
    Json(req): Json<CreateApiKeyRequest>,
) -> ApiResult<impl IntoResponse> {
    let expires_at: Option<DateTime<Utc>> = match req.expires_in_days {
        Some(days) if !(1..=3650).contains(&days) => {
            return Err(ApiError::bad_request(
                "expires_in_days must be between 1 and 3650",
            ));
        }
        Some(days) => Some(Utc::now() + Duration::days(days)),
        None => None,
    };
    let created = rt
        .store
        .create_api_key(&req.name, req.role, &principal.username, expires_at)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn revoke_api_key(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let kid = parse_uuid_param(&id, "API key id")?;
    if !rt.store.revoke_api_key(kid).await? {
        return Err(ApiError::not_found("API key not found"));
    }
    Ok(Json(serde_json::json!({ "revoked": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_user_request_distinguishes_omitted_vs_null_email() {
        let omitted: UpdateUserRequest = serde_json::from_str(r#"{"role":"member"}"#).unwrap();
        assert_eq!(omitted.email, None);

        let cleared: UpdateUserRequest = serde_json::from_str(r#"{"email":null}"#).unwrap();
        assert_eq!(cleared.email, Some(None));

        let set: UpdateUserRequest =
            serde_json::from_str(r#"{"email":"user@example.com"}"#).unwrap();
        assert_eq!(set.email, Some(Some("user@example.com".to_string())));
    }
}
