use std::net::SocketAddr;

use axum::Json;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{Extension, FromRequestParts, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use domus_store::{API_KEY_PREFIX, UserRole, ct_eq};
use serde::{Deserialize, Serialize};

use super::error::{ApiError, ApiResult};
use crate::runtime::KernelRuntime;

#[derive(Debug, Clone, Serialize)]
pub struct AuthPrincipal {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: UserRole,
    pub auth_method: &'static str,
}

/// Extractor enforcing that the authenticated principal has the `admin` role.
/// Used for endpoints whose HTTP method splits RBAC (e.g. `PUT /config/file`).
pub struct RequireAdmin(#[allow(dead_code)] pub AuthPrincipal);

impl<S: Send + Sync> FromRequestParts<S> for RequireAdmin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let principal = parts
            .extensions
            .get::<AuthPrincipal>()
            .cloned()
            .ok_or_else(|| ApiError::unauthorized("unauthorized"))?;
        if principal.role != UserRole::Admin {
            return Err(ApiError::forbidden("admin role required"));
        }
        Ok(Self(principal))
    }
}

pub async fn auth_middleware(
    State(rt): State<KernelRuntime>,
    mut request: Request,
    next: Next,
) -> Response {
    let headers = request.headers().clone();
    let peer_ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    match resolve_principal(&rt, &headers, peer_ip).await {
        Ok(principal) => {
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(err) => err.into_response(),
    }
}

async fn resolve_principal(
    rt: &KernelRuntime,
    headers: &HeaderMap,
    peer_ip: Option<std::net::IpAddr>,
) -> ApiResult<AuthPrincipal> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // 1. Static bootstrap/CLI bearer token (constant-time equality).
    if let (Some(tok), Some(expected)) = (bearer, rt.api_token.as_deref())
        && ct_eq(tok.as_bytes(), expected.as_bytes())
    {
        return Ok(AuthPrincipal {
            username: "api-token".to_string(),
            display_name: "API Token".to_string(),
            email: None,
            role: UserRole::Admin,
            auth_method: "bearer",
        });
    }

    // 2. Database-backed revocable API keys (`domus_...`).
    if let Some(tok) = bearer
        && tok.starts_with(API_KEY_PREFIX)
    {
        return match rt.store.verify_api_key(tok).await? {
            Some(key) => Ok(AuthPrincipal {
                username: format!("key:{}", key.key_prefix),
                display_name: key.name,
                email: None,
                role: key.role,
                auth_method: "api_key",
            }),
            None => Err(ApiError::unauthorized("invalid or revoked API key")),
        };
    }

    let auth_required =
        rt.api_token.is_some() || rt.oidc.is_some() || !rt.trusted_proxies.is_empty();

    // 3. Open local mode when no auth mechanism is configured.
    if !auth_required {
        return Ok(AuthPrincipal {
            username: "local".to_string(),
            display_name: "Local Admin".to_string(),
            email: None,
            role: UserRole::Admin,
            auth_method: "local",
        });
    }

    // 4. Trusted reverse proxy headers (e.g. Caddy + Authelia).
    if peer_ip.is_some_and(|ip| rt.trusted_proxies.contains(&ip))
        && let Some(remote_user) = headers
            .get("remote-user")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|u| !u.is_empty())
    {
        let remote_email = headers
            .get("remote-email")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let remote_name = headers
            .get("remote-name")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        return match rt
            .store
            .resolve_or_bootstrap_user(
                remote_user,
                remote_email,
                remote_name,
                None,
                &rt.admin_users,
            )
            .await?
        {
            Some(user) => Ok(AuthPrincipal {
                username: user.username,
                display_name: user.display_name,
                email: user.email,
                role: user.role,
                auth_method: "proxy",
            }),
            None => Err(ApiError::forbidden(
                "account is not enabled in domusd; ask a household admin to add your username",
            )),
        };
    }

    // 5. Native OIDC session cookie.
    if let Some(oidc_user) = rt
        .oidc
        .as_ref()
        .and_then(|o| o.verify_session_headers(headers))
    {
        let canonical_username = oidc_user.email.as_deref().unwrap_or(&oidc_user.sub);
        return match rt
            .store
            .resolve_or_bootstrap_user(
                canonical_username,
                oidc_user.email.as_deref(),
                oidc_user.name.as_deref(),
                Some(&oidc_user.sub),
                &rt.admin_users,
            )
            .await?
        {
            Some(user) => Ok(AuthPrincipal {
                username: user.username,
                display_name: user.display_name,
                email: user.email,
                role: user.role,
                auth_method: "oidc",
            }),
            None => Err(ApiError::forbidden(
                "account is not enabled in domusd; ask a household admin to add your email or username",
            )),
        };
    }

    Err(ApiError::unauthorized("unauthorized"))
}

pub async fn require_member_middleware(request: Request, next: Next) -> Response {
    match request.extensions().get::<AuthPrincipal>() {
        Some(p) if p.role != UserRole::Guest => next.run(request).await,
        Some(_) => ApiError::forbidden("member or admin role required").into_response(),
        None => ApiError::unauthorized("unauthorized").into_response(),
    }
}

pub async fn require_admin_middleware(request: Request, next: Next) -> Response {
    match request.extensions().get::<AuthPrincipal>() {
        Some(p) if p.role == UserRole::Admin => next.run(request).await,
        Some(_) => ApiError::forbidden("admin role required").into_response(),
        None => ApiError::unauthorized("unauthorized").into_response(),
    }
}

pub async fn get_auth_me(Extension(principal): Extension<AuthPrincipal>) -> impl IntoResponse {
    Json(principal)
}

#[derive(Deserialize)]
pub struct OidcCallbackQuery {
    code: String,
    state: String,
}

pub async fn get_auth_status(
    State(rt): State<KernelRuntime>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let oidc_enabled = rt.oidc.is_some();
    let user = rt
        .oidc
        .as_ref()
        .and_then(|o| o.verify_session_headers(&headers));
    Json(serde_json::json!({
        "oidc_enabled": oidc_enabled,
        "authenticated": user.is_some(),
        "user": user,
        "login_url": if oidc_enabled { Some("/api/v1/auth/oidc/login") } else { None },
        "logout_url": if oidc_enabled { Some("/api/v1/auth/logout") } else { None },
    }))
}

pub async fn oidc_login(State(rt): State<KernelRuntime>) -> ApiResult<Response> {
    let oidc = rt
        .oidc
        .as_ref()
        .ok_or_else(|| ApiError::not_found("OIDC is not configured"))?;
    let (auth_url, tx_cookie) = oidc
        .begin_login()
        .await
        .map_err(|err| ApiError::bad_gateway(format!("OIDC login failed: {err}")))?;
    let mut resp = Redirect::temporary(&auth_url).into_response();
    if let Ok(val) = HeaderValue::from_str(&tx_cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    Ok(resp)
}

pub async fn oidc_callback(
    State(rt): State<KernelRuntime>,
    headers: HeaderMap,
    Query(q): Query<OidcCallbackQuery>,
) -> ApiResult<Response> {
    let oidc = rt
        .oidc
        .as_ref()
        .ok_or_else(|| ApiError::not_found("OIDC is not configured"))?;
    let (_user, session_cookie) = oidc
        .finish_login(&q.code, &q.state, &headers)
        .await
        .map_err(|err| ApiError::unauthorized(format!("OIDC callback failed: {err}")))?;
    let mut resp = Redirect::temporary("/").into_response();
    if let Ok(val) = HeaderValue::from_str(&session_cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    if let Ok(clear) = HeaderValue::from_str(&oidc.clear_cookie(crate::oidc::TX_COOKIE)) {
        resp.headers_mut().append(header::SET_COOKIE, clear);
    }
    Ok(resp)
}

pub async fn auth_logout(State(rt): State<KernelRuntime>) -> Response {
    let secure = rt.oidc.as_ref().is_none_or(|o| o.secure_cookies());
    let clear = crate::oidc::format_cookie(crate::oidc::SESSION_COOKIE, "", 0, secure);
    let mut resp = Redirect::temporary("/").into_response();
    if let Ok(val) = HeaderValue::from_str(&clear) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}
