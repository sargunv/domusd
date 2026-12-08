use std::net::SocketAddr;

use axum::Json;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{Extension, FromRequestParts, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use domus_store::{API_KEY_PREFIX, ApiKeyRecord, UserRecord, UserRole, ct_eq};
use serde::{Deserialize, Serialize};

use super::error::{ApiError, ApiResult};
use crate::oidc::{MOBILE_REDIRECT_URI, MobileHandoff, is_valid_pkce_param, verify_pkce_s256};
use crate::runtime::KernelRuntime;

/// Longest API key name a device can ask for.
const MAX_DEVICE_NAME_CHARS: usize = 64;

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

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

async fn resolve_principal(
    rt: &KernelRuntime,
    headers: &HeaderMap,
    peer_ip: Option<std::net::IpAddr>,
) -> ApiResult<AuthPrincipal> {
    let bearer = bearer_token(headers);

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
            Some(key) => api_key_principal(rt, key).await,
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
        let user = resolve_oidc_user(rt, &oidc_user).await?;
        return Ok(AuthPrincipal {
            username: user.username,
            display_name: user.display_name,
            email: user.email,
            role: user.role,
            auth_method: "oidc",
        });
    }

    Err(ApiError::unauthorized("unauthorized"))
}

/// A user-owned key acts as its owner with their current role; an admin-made
/// key acts as itself with the role it was given.
async fn api_key_principal(rt: &KernelRuntime, key: ApiKeyRecord) -> ApiResult<AuthPrincipal> {
    let Some(user_id) = key.user_id else {
        return Ok(AuthPrincipal {
            username: format!("key:{}", key.key_prefix),
            display_name: key.name,
            email: None,
            role: key.role,
            auth_method: "api_key",
        });
    };
    match rt.store.get_user(user_id).await? {
        Some(user) if !user.disabled => Ok(AuthPrincipal {
            username: user.username,
            display_name: user.display_name,
            email: user.email,
            role: user.role,
            auth_method: "api_key",
        }),
        _ => Err(ApiError::unauthorized(
            "API key owner is disabled or deleted",
        )),
    }
}

/// Resolves an OIDC identity to a domusd user, provisioning it if allowed.
async fn resolve_oidc_user(
    rt: &KernelRuntime,
    oidc_user: &crate::oidc::SessionUser,
) -> ApiResult<UserRecord> {
    let canonical_username = oidc_user.email.as_deref().unwrap_or(&oidc_user.sub);
    rt.store
        .resolve_or_bootstrap_user(
            canonical_username,
            oidc_user.email.as_deref(),
            oidc_user.name.as_deref(),
            Some(&oidc_user.sub),
            &rt.admin_users,
        )
        .await?
        .ok_or_else(|| {
            ApiError::forbidden(
                "account is not enabled in domusd; ask a household admin to add your email or username",
            )
        })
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
        "login_url": rt.oidc.as_ref().map(|o| o.login_url()),
        "logout_url": if oidc_enabled { Some("/api/v1/auth/logout") } else { None },
    }))
}

#[derive(Deserialize)]
pub struct OidcLoginQuery {
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
}

/// Reads the optional native-app handoff from `/auth/oidc/login`.
fn mobile_handoff(q: OidcLoginQuery) -> ApiResult<Option<MobileHandoff>> {
    let (redirect_uri, code_challenge) = match (q.redirect_uri, q.code_challenge) {
        (None, None) if q.code_challenge_method.is_none() => return Ok(None),
        (Some(redirect_uri), Some(code_challenge)) => (redirect_uri, code_challenge),
        _ => {
            return Err(ApiError::bad_request(
                "mobile OIDC login needs both redirect_uri and code_challenge",
            ));
        }
    };
    if redirect_uri != MOBILE_REDIRECT_URI {
        return Err(ApiError::bad_request(format!(
            "unsupported redirect_uri (expected {MOBILE_REDIRECT_URI})"
        )));
    }
    if q.code_challenge_method
        .as_deref()
        .is_some_and(|m| m != "S256")
    {
        return Err(ApiError::bad_request("code_challenge_method must be S256"));
    }
    if !is_valid_pkce_param(&code_challenge) {
        return Err(ApiError::bad_request("invalid PKCE code_challenge"));
    }
    Ok(Some(MobileHandoff {
        redirect_uri,
        code_challenge,
    }))
}

pub async fn oidc_login(
    State(rt): State<KernelRuntime>,
    Query(q): Query<OidcLoginQuery>,
) -> ApiResult<Response> {
    let oidc = rt
        .oidc
        .as_ref()
        .ok_or_else(|| ApiError::not_found("OIDC is not configured"))?;
    let mobile = mobile_handoff(q)?;
    let (auth_url, tx_cookie) = oidc
        .begin_login(mobile)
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
    let (oidc_user, mobile) = oidc
        .finish_login(&q.code, &q.state, &headers)
        .await
        .map_err(|err| ApiError::unauthorized(format!("OIDC callback failed: {err}")))?;

    let mut resp = match mobile {
        // A native app started this: hand it a one-time code, not a cookie.
        Some(handoff) => {
            let user = resolve_oidc_user(&rt, &oidc_user).await?;
            let code = oidc.issue_mobile_code(user.id, handoff.code_challenge);
            Redirect::temporary(&format!("{}?code={code}", handoff.redirect_uri)).into_response()
        }
        None => {
            let session_cookie = oidc
                .session_cookie(&oidc_user)
                .map_err(|err| ApiError::internal(format!("signing session: {err}")))?;
            let mut resp = Redirect::temporary("/").into_response();
            if let Ok(val) = HeaderValue::from_str(&session_cookie) {
                resp.headers_mut().append(header::SET_COOKIE, val);
            }
            resp
        }
    };
    if let Ok(clear) = HeaderValue::from_str(&oidc.clear_cookie(crate::oidc::TX_COOKIE)) {
        resp.headers_mut().append(header::SET_COOKIE, clear);
    }
    Ok(resp)
}

#[derive(Deserialize)]
pub struct MobileExchangeRequest {
    code: String,
    code_verifier: String,
    device_name: Option<String>,
}

#[derive(Serialize)]
pub struct MobileExchangeResponse {
    /// Bearer token for `Authorization: Bearer`; shown only once.
    token: String,
    key: ApiKeyRecord,
    user: AuthPrincipal,
}

/// Trades a one-time mobile code plus its PKCE verifier for a long-lived API
/// key that acts as the signed-in user.
pub async fn oidc_mobile_exchange(
    State(rt): State<KernelRuntime>,
    Json(req): Json<MobileExchangeRequest>,
) -> ApiResult<Response> {
    let oidc = rt
        .oidc
        .as_ref()
        .ok_or_else(|| ApiError::not_found("OIDC is not configured"))?;
    let code = req.code.trim();
    if code.is_empty() || !is_valid_pkce_param(&req.code_verifier) {
        return Err(ApiError::bad_request(
            "invalid authorization code or PKCE code_verifier",
        ));
    }
    let pending = oidc
        .take_mobile_code(code)
        .ok_or_else(|| ApiError::unauthorized("authorization code is invalid or expired"))?;
    if !verify_pkce_s256(&req.code_verifier, &pending.code_challenge) {
        return Err(ApiError::unauthorized("PKCE verification failed"));
    }
    let user = match rt.store.get_user(pending.user_id).await? {
        Some(user) if !user.disabled => user,
        _ => return Err(ApiError::forbidden("account is disabled or deleted")),
    };
    let name: String = req
        .device_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mobile app")
        .chars()
        .take(MAX_DEVICE_NAME_CHARS)
        .collect();
    let created = rt.store.create_user_api_key(&name, &user).await?;
    // The body is a long-lived credential.
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(MobileExchangeResponse {
            token: created.token,
            key: created.key,
            user: AuthPrincipal {
                username: user.username,
                display_name: user.display_name,
                email: user.email,
                role: user.role,
                auth_method: "api_key",
            },
        }),
    )
        .into_response())
}

/// `POST /auth/logout`: with `Authorization: Bearer` revokes that user-owned
/// key (how native apps sign out) and answers 204; otherwise ends the browser
/// session like `GET`. Revocation is POST-only so a prefetch or `HEAD` of the
/// logout link can never revoke a key.
pub async fn auth_logout_post(
    State(rt): State<KernelRuntime>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    if let Some(tok) = bearer_token(&headers).filter(|t| t.starts_with(API_KEY_PREFIX)) {
        return match rt.store.verify_api_key(tok).await? {
            Some(key) if key.user_id.is_some() => {
                rt.store.revoke_api_key(key.id).await?;
                Ok(axum::http::StatusCode::NO_CONTENT.into_response())
            }
            Some(_) => Err(ApiError::bad_request(
                "only user-owned API keys can sign out; revoke admin keys under /api-keys",
            )),
            None => Err(ApiError::unauthorized("invalid or revoked API key")),
        };
    }
    auth_logout(State(rt)).await
}

/// `GET /auth/logout`: ends the browser session.
pub async fn auth_logout(State(rt): State<KernelRuntime>) -> ApiResult<Response> {
    let secure = rt.oidc.as_ref().is_none_or(|o| o.secure_cookies());
    let clear = crate::oidc::format_cookie(crate::oidc::SESSION_COOKIE, "", 0, secure);
    let mut resp = Redirect::temporary("/").into_response();
    if let Ok(val) = HeaderValue::from_str(&clear) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    Ok(resp)
}
