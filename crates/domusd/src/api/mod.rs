mod agent;
mod auth;
mod config;
mod entities;
mod error;
mod integrations;
mod stream;
mod users;

use std::path::PathBuf;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::runtime::KernelRuntime;

/// Unauthenticated media and stream routes that LAN speakers fetch.
fn public_media_routes() -> Router<KernelRuntime> {
    Router::new()
        .route("/media/{name}", get(config::serve_media))
        .route("/stream/{name}", get(stream::serve_spotify_stream))
}

/// Router for the optional speaker-facing listener: only the public media and
/// stream routes, so the LAN can reach speaker audio without reaching the API.
pub fn build_media_router(runtime: KernelRuntime) -> Router {
    public_media_routes()
        .layer(TraceLayer::new_for_http())
        .with_state(runtime)
}

/// Optional header native and web clients send to identify themselves, e.g.
/// `domusd-android/1.2.3 (Android 16)`. Scaffolding for version skew handling
/// after v1.0; for now it is only recorded on the request span.
pub const CLIENT_HEADER: &str = "x-domusd-client";

fn request_span(request: &axum::http::Request<axum::body::Body>) -> tracing::Span {
    let client = request
        .headers()
        .get(CLIENT_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    tracing::debug_span!(
        "request",
        method = %request.method(),
        uri = %request.uri(),
        version = ?request.version(),
        client,
    )
}

pub fn build_router(runtime: KernelRuntime, web_dir: Option<PathBuf>) -> Router {
    // Accessible by any authenticated role (guest, member, admin).
    let guest_routes = Router::new()
        .route("/auth/me", get(auth::get_auth_me))
        .route("/entities", get(entities::list_entities))
        .route("/entities/{id}", get(entities::get_entity))
        .route("/entities/{id}/explain", get(entities::explain_entity))
        .route("/entities/{id}/leases", post(entities::acquire_lease))
        .route(
            "/entities/{id}/leases/{owner}",
            delete(entities::release_lease),
        )
        .route("/scenes/{id}/activate", post(entities::activate_scene))
        .route("/actions/{action}", post(entities::invoke_action))
        .route("/dashboards", get(entities::list_dashboards))
        .route("/ws", get(entities::ws_handler));

    // Accessible by member and admin roles (`PUT /config/file` additionally requires admin).
    let member_routes = Router::new()
        .route("/automations", get(entities::list_automations))
        .route("/automations/{name}", put(entities::set_automation_enabled))
        .route("/discovery", get(config::list_discovery))
        .route("/discovery/draft", post(config::draft_discovery_entity))
        .route("/drivers", get(entities::list_drivers))
        .route("/events", get(entities::list_events))
        .route("/traces", get(entities::list_traces))
        .route(
            "/metrics/{entity_id}/{metric_name}",
            get(entities::query_metrics),
        )
        .route("/config/files", get(config::list_config_files))
        .route(
            "/config/file",
            get(config::read_config_file).put(config::write_config_file),
        )
        .route(
            "/config/commit-message",
            post(config::suggest_commit_message),
        )
        .route("/config/diff", get(config::get_config_diff))
        .route("/config/history", get(config::config_history))
        .route("/lsp", get(entities::lsp_ws_handler))
        .route("/agent/status", get(agent::get_agent_status))
        .route("/agent/models", get(agent::list_agent_models))
        .route(
            "/agent/sessions",
            get(agent::list_agent_sessions).post(agent::create_agent_session),
        )
        .route(
            "/agent/sessions/{id}",
            get(agent::get_agent_session)
                .patch(agent::rename_agent_session)
                .delete(agent::delete_agent_session),
        )
        .route(
            "/agent/sessions/{id}/messages",
            post(agent::send_agent_message).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/agent/sessions/{id}/cancel", post(agent::cancel_agent_run))
        .route(
            "/agent/sessions/{id}/stream",
            get(agent::stream_agent_session),
        )
        .route("/agent/proposals/{id}", get(agent::get_agent_proposal))
        .route("/matter/status", get(entities::get_matter_status))
        .layer(middleware::from_fn(auth::require_member_middleware));

    // Accessible by admin role only.
    let admin_routes = Router::new()
        .route("/config/reload", post(config::reload_config))
        .route("/config/rollback", post(config::rollback_config))
        .route(
            "/agent/proposals/{id}/apply",
            post(agent::apply_agent_proposal),
        )
        .route(
            "/agent/proposals/{id}/dismiss",
            post(agent::dismiss_agent_proposal),
        )
        .route(
            "/matter/commissioning-window",
            post(entities::open_matter_commissioning_window),
        )
        .route("/users", get(users::list_users).post(users::create_user))
        .route(
            "/users/{id}",
            patch(users::update_user).delete(users::delete_user),
        )
        .route(
            "/api-keys",
            get(users::list_api_keys).post(users::create_api_key),
        )
        .route("/api-keys/{id}", delete(users::revoke_api_key))
        .route("/secrets", get(integrations::list_secrets))
        .route(
            "/integrations/status",
            get(integrations::integrations_status),
        )
        .route(
            "/secrets/{name}",
            axum::routing::put(integrations::upsert_secret).delete(integrations::delete_secret),
        )
        .route(
            "/integrations/apple-tv/discover",
            get(integrations::discover_apple_tvs),
        )
        .route(
            "/integrations/apple-tv/pair/start",
            post(integrations::apple_tv_pair_start),
        )
        .route(
            "/integrations/apple-tv/pair/finish",
            post(integrations::apple_tv_pair_finish),
        )
        .route(
            "/integrations/smarthq/login",
            post(integrations::smarthq_login),
        )
        .route(
            "/integrations/smarthq/mfa",
            post(integrations::smarthq_mfa_submit),
        )
        .route(
            "/integrations/nest/authorize",
            post(integrations::nest_authorize),
        )
        .route(
            "/integrations/nest/exchange",
            post(integrations::nest_exchange),
        )
        .layer(middleware::from_fn(auth::require_admin_middleware));

    let protected_api = Router::new()
        .merge(guest_routes)
        .merge(member_routes)
        .merge(admin_routes)
        .layer(middleware::from_fn_with_state(
            runtime.clone(),
            auth::auth_middleware,
        ));

    // Health and OIDC auth routes live outside auth middleware.
    let api = Router::new()
        .route("/health", get(entities::get_health))
        .route("/auth/status", get(auth::get_auth_status))
        .route("/auth/oidc/login", get(auth::oidc_login))
        .route("/auth/oidc/callback", get(auth::oidc_callback))
        .route(
            "/auth/oidc/mobile/exchange",
            post(auth::oidc_mobile_exchange),
        )
        .route(
            "/auth/logout",
            get(auth::auth_logout).post(auth::auth_logout_post),
        )
        .merge(protected_api);

    let mut app = Router::new()
        .nest("/api/v1", api)
        .merge(public_media_routes())
        .route("/metrics", get(entities::prometheus_metrics))
        .layer(TraceLayer::new_for_http().make_span_with(request_span))
        .with_state(runtime);

    if let Some(dir) = web_dir
        && dir.is_dir()
    {
        let index = dir.join("index.html");
        let service = ServeDir::new(&dir).not_found_service(ServeFile::new(index));
        app = app.fallback_service(service);
    }

    app
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode, header};
    use domus_matter::MatterBridgeConfig;
    use domus_store::{Store, UserRole};
    use metrics_exporter_prometheus::PrometheusBuilder;
    use tower::ServiceExt;

    use super::*;

    async fn test_app() -> (Router, Store, PathBuf) {
        let (app, _rt, store, dir) = test_app_with_git_mode("readonly").await;
        (app, store, dir)
    }

    async fn test_app_with_git_mode(git_mode: &str) -> (Router, KernelRuntime, Store, PathBuf) {
        boot_test_app(git_mode, None).await
    }

    fn test_oidc() -> crate::oidc::OidcAuth {
        crate::oidc::OidcAuth::new(crate::oidc::OidcConfig {
            issuer: "https://idp.invalid".to_string(),
            client_id: "domusd".to_string(),
            client_secret: "secret".to_string(),
            public_url: "https://domusd.invalid".to_string(),
            secure_cookies: true,
            session_secret: Vec::new(),
        })
        .unwrap()
    }

    async fn boot_test_app(
        git_mode: &str,
        oidc: Option<crate::oidc::OidcAuth>,
    ) -> (Router, KernelRuntime, Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("domusd-api-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("domusd.toml"),
            format!("name = \"Test Home\"\ngit_mode = \"{git_mode}\"\n"),
        )
        .unwrap();
        let store = Store::open_in_memory().await.unwrap();
        let prom = PrometheusBuilder::new().build_recorder().handle();
        let rt = KernelRuntime::boot(
            dir.clone(),
            dir.clone(),
            store.clone(),
            prom,
            Some("bootstrap-secret".to_string()),
            HashSet::new(),
            Vec::new(),
            None,
            oidc,
            MatterBridgeConfig {
                enabled: false,
                ..MatterBridgeConfig::default()
            },
        )
        .await
        .unwrap();
        let app = build_router(rt.clone(), None);
        (app, rt, store, dir)
    }

    async fn status(app: &Router, method: Method, uri: &str, token: Option<&str>) -> StatusCode {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let body = if uri == "/api/v1/config/file" {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(r#"{"path":"domusd.toml","content":"name = \"x\"\n"}"#)
        } else {
            Body::empty()
        };
        app.clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn route_group_rbac_and_api_key_lifecycle() {
        let (app, store, dir) = test_app().await;

        let guest = store
            .create_api_key("Guest Tablet", UserRole::Guest, "admin", None)
            .await
            .unwrap();
        let member = store
            .create_api_key("External Agent", UserRole::Member, "admin", None)
            .await
            .unwrap();
        let admin = store
            .create_api_key("Ops CLI", UserRole::Admin, "admin", None)
            .await
            .unwrap();

        // Public health works without auth; protected routes reject unauth or invalid keys.
        assert_eq!(
            status(&app, Method::GET, "/api/v1/health", None).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/entities", None).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/entities", Some("domus_bogus")).await,
            StatusCode::UNAUTHORIZED
        );

        // Guest: entities ok, drivers & admin routes forbidden.
        assert_eq!(
            status(&app, Method::GET, "/api/v1/auth/me", Some(&guest.token)).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/entities", Some(&guest.token)).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/drivers", Some(&guest.token)).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/users", Some(&guest.token)).await,
            StatusCode::FORBIDDEN
        );

        // Member: drivers & config read ok, config write & api-keys forbidden.
        assert_eq!(
            status(&app, Method::GET, "/api/v1/drivers", Some(&member.token)).await,
            StatusCode::OK
        );
        assert_eq!(
            status(
                &app,
                Method::GET,
                "/api/v1/config/files",
                Some(&member.token)
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            status(
                &app,
                Method::PUT,
                "/api/v1/config/file",
                Some(&member.token)
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/api-keys", Some(&member.token)).await,
            StatusCode::FORBIDDEN
        );

        // Admin API key & bootstrap token: admin routes ok.
        assert_eq!(
            status(&app, Method::GET, "/api/v1/api-keys", Some(&admin.token)).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/users", Some("bootstrap-secret")).await,
            StatusCode::OK
        );

        // Revoking member key immediately invalidates it.
        assert_eq!(
            status(
                &app,
                Method::DELETE,
                &format!("/api/v1/api-keys/{}", member.key.id),
                Some(&admin.token)
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/drivers", Some(&member.token)).await,
            StatusCode::UNAUTHORIZED
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn send_json(
        app: &Router,
        method: Method,
        uri: &str,
        body: Option<serde_json::Value>,
        token: Option<&str>,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let body = match body {
            Some(json) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        let resp = app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    // RFC 7636 appendix B.
    const PKCE_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const PKCE_CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    const EXCHANGE: &str = "/api/v1/auth/oidc/mobile/exchange";

    #[tokio::test]
    async fn mobile_oidc_exchange_issues_a_one_time_user_key() {
        let (app, rt, store, dir) = boot_test_app("readonly", Some(test_oidc())).await;
        let oidc = rt.oidc.as_ref().unwrap();
        let user = store
            .create_user("pat", None, "Pat", UserRole::Member, Some("sub-pat"))
            .await
            .unwrap();

        let code = oidc.issue_mobile_code(user.id, PKCE_CHALLENGE.to_string());
        let body = serde_json::json!({
            "code": code,
            "code_verifier": PKCE_VERIFIER,
            "device_name": "Test Phone",
        });
        let (st, json) = send_json(&app, Method::POST, EXCHANGE, Some(body.clone()), None).await;
        assert_eq!(st, StatusCode::OK, "{json}");
        let token = json["token"].as_str().unwrap().to_string();
        assert!(token.starts_with(domus_store::API_KEY_PREFIX));
        assert_eq!(json["key"]["name"], "Test Phone");
        assert_eq!(json["key"]["user_id"], user.id.to_string());
        assert_eq!(json["key"]["role"], "member");
        assert_eq!(json["user"]["username"], "pat");

        // Replaying the same code fails.
        let (st, _) = send_json(&app, Method::POST, EXCHANGE, Some(body), None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // The key acts as the user on JSON routes and the SSE stream.
        let (st, me) = send_json(&app, Method::GET, "/api/v1/auth/me", None, Some(&token)).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(me["username"], "pat");
        assert_eq!(me["role"], "member");
        assert_eq!(me["auth_method"], "api_key");
        let stream_uri = format!("/api/v1/agent/sessions/{}/stream", uuid::Uuid::now_v7());
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&stream_uri)
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
        let frames = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let frames = String::from_utf8(frames.to_vec()).unwrap();
        assert!(
            frames.starts_with("event: snapshot\ndata: {\"type\":\"snapshot\""),
            "{frames}"
        );

        // Signing out revokes it.
        let other = store.create_user_api_key("Tablet", &user).await.unwrap();
        assert_eq!(
            status(
                &app,
                Method::POST,
                "/api/v1/auth/logout",
                Some(&other.token)
            )
            .await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            status(&app, Method::GET, "/api/v1/auth/me", Some(&other.token)).await,
            StatusCode::UNAUTHORIZED
        );

        // It follows the owner's role and stops working once they're disabled.
        store
            .update_user(user.id, None, None, Some(UserRole::Guest), None)
            .await
            .unwrap();
        assert_eq!(
            status(&app, Method::GET, &stream_uri, Some(&token)).await,
            StatusCode::FORBIDDEN
        );
        store
            .update_user(user.id, None, None, None, Some(true))
            .await
            .unwrap();
        assert_eq!(
            status(&app, Method::GET, "/api/v1/auth/me", Some(&token)).await,
            StatusCode::UNAUTHORIZED
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mobile_oidc_exchange_rejects_a_wrong_verifier_and_burns_the_code() {
        let (app, rt, store, dir) = boot_test_app("readonly", Some(test_oidc())).await;
        let oidc = rt.oidc.as_ref().unwrap();
        let user = store
            .create_user("pat", None, "Pat", UserRole::Member, None)
            .await
            .unwrap();
        let code = oidc.issue_mobile_code(user.id, PKCE_CHALLENGE.to_string());

        let wrong = serde_json::json!({ "code": code, "code_verifier": "x".repeat(43) });
        let (status, _) = send_json(&app, Method::POST, EXCHANGE, Some(wrong), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let right = serde_json::json!({ "code": code, "code_verifier": PKCE_VERIFIER });
        let (status, _) = send_json(&app, Method::POST, EXCHANGE, Some(right), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let malformed = serde_json::json!({ "code": "abc", "code_verifier": "short" });
        let (status, _) = send_json(&app, Method::POST, EXCHANGE, Some(malformed), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(store.list_api_keys().await.unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mobile_oidc_login_accepts_only_the_app_redirect_uri() {
        let (app, _rt, _store, dir) = boot_test_app("readonly", Some(test_oidc())).await;
        let login = |query: String| format!("/api/v1/auth/oidc/login?{query}");
        for query in [
            format!("redirect_uri=https%3A%2F%2Fevil.invalid%2Fcb&code_challenge={PKCE_CHALLENGE}"),
            format!(
                "redirect_uri=domusd%3A%2F%2Fauth%2Fcallback%2Fx&code_challenge={PKCE_CHALLENGE}"
            ),
            format!(
                "redirect_uri=domusd%3A%2F%2Fauth%2Fcallback%3Fx%3D1&code_challenge={PKCE_CHALLENGE}"
            ),
            "redirect_uri=domusd%3A%2F%2Fauth%2Fcallback".to_string(),
            format!("code_challenge={PKCE_CHALLENGE}"),
            "redirect_uri=domusd%3A%2F%2Fauth%2Fcallback&code_challenge=short".to_string(),
            format!(
                "redirect_uri=domusd%3A%2F%2Fauth%2Fcallback&code_challenge={PKCE_CHALLENGE}&code_challenge_method=plain"
            ),
        ] {
            assert_eq!(
                status(&app, Method::GET, &login(query.clone()), None).await,
                StatusCode::BAD_REQUEST,
                "{query}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mobile_oidc_exchange_needs_oidc() {
        let (app, _store, dir) = test_app().await;
        let body = serde_json::json!({ "code": "abc", "code_verifier": PKCE_VERIFIER });
        let (status, _) = send_json(&app, Method::POST, EXCHANGE, Some(body), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn serve_media_only_serves_audio_files() {
        let (app, _store, dir) = test_app().await;
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::write(dir.join("media/rain.mp3"), b"ID3-fake-mp3").unwrap();
        std::fs::write(dir.join("media/secret.txt"), b"nope").unwrap();

        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/media/rain.mp3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(
            ok.headers().get(header::CONTENT_TYPE).unwrap(),
            "audio/mpeg"
        );

        let rejected_ext = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/media/secret.txt")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rejected_ext.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unknown_stream_tokens_are_not_found_without_auth() {
        let (app, _store, dir) = test_app().await;
        for uri in [
            "/stream/0123456789abcdef0123456789abcdef.mp3",
            "/stream/0123456789abcdef0123456789abcdef",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn media_router_serves_only_public_media_routes() {
        let (_app, rt, _store, dir) = test_app_with_git_mode("readonly").await;
        let app = build_media_router(rt);
        for (uri, status) in [
            (
                "/stream/0123456789abcdef0123456789abcdef.mp3",
                StatusCode::NOT_FOUND,
            ),
            ("/media/missing.mp3", StatusCode::NOT_FOUND),
            ("/api/v1/health", StatusCode::NOT_FOUND),
            ("/metrics", StatusCode::NOT_FOUND),
        ] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), status, "{uri}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn autonomy_resolution_defaults_to_propose_and_clamps_non_admins() {
        use domus_agent::AgentAutonomy;

        assert_eq!(
            agent::resolve_effective_autonomy(None, AgentAutonomy::Direct, UserRole::Admin),
            AgentAutonomy::Propose
        );
        assert_eq!(
            agent::resolve_effective_autonomy(
                Some(AgentAutonomy::Direct),
                AgentAutonomy::Direct,
                UserRole::Member
            ),
            AgentAutonomy::Propose
        );
        assert_eq!(
            agent::resolve_effective_autonomy(
                Some(AgentAutonomy::Direct),
                AgentAutonomy::Propose,
                UserRole::Admin
            ),
            AgentAutonomy::Propose
        );
        assert_eq!(
            agent::resolve_effective_autonomy(
                Some(AgentAutonomy::Direct),
                AgentAutonomy::Direct,
                UserRole::Admin
            ),
            AgentAutonomy::Direct
        );
    }

    #[tokio::test]
    async fn agent_proposals_enforce_rbac_stale_check_and_readonly() {
        use domus_agent::{AgentAutonomy, KernelBackend};
        use domus_store::ConfigProposalStatus;

        let (app, rt, store, dir) = test_app_with_git_mode("embedded").await;
        let guest = store
            .create_api_key("Guest", UserRole::Guest, "admin", None)
            .await
            .unwrap();
        let member = store
            .create_api_key("Member", UserRole::Member, "admin", None)
            .await
            .unwrap();
        let admin = store
            .create_api_key("Admin", UserRole::Admin, "admin", None)
            .await
            .unwrap();

        let proposed = KernelBackend::edit_config_file(
            &rt,
            "domusd.toml".to_string(),
            "name = \"Test Home\"".to_string(),
            "name = \"Updated Home\"".to_string(),
            "chore(config): rename home".to_string(),
            AgentAutonomy::Propose,
        )
        .await
        .unwrap();
        assert!(!proposed.applied);
        let pid = proposed.proposal_id.expect("proposal_id");

        // RBAC: Guest 403 on read; Member 200 on read, 403 on apply/dismiss.
        assert_eq!(
            status(
                &app,
                Method::GET,
                &format!("/api/v1/agent/proposals/{pid}"),
                Some(&guest.token)
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(
                &app,
                Method::GET,
                &format!("/api/v1/agent/proposals/{pid}"),
                Some(&member.token)
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid}/apply"),
                Some(&member.token)
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid}/dismiss"),
                Some(&member.token)
            )
            .await,
            StatusCode::FORBIDDEN
        );

        // Create a second proposal against the same base before applying the first.
        let proposed2 = KernelBackend::edit_config_file(
            &rt,
            "domusd.toml".to_string(),
            "name = \"Test Home\"".to_string(),
            "name = \"Competing Home\"".to_string(),
            "chore(config): competing rename".to_string(),
            AgentAutonomy::Propose,
        )
        .await
        .unwrap();
        let pid2 = proposed2.proposal_id.expect("proposal_id 2");

        // Admin applies first proposal -> 200 OK with commit hash.
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid}/apply"),
                Some(&admin.token)
            )
            .await,
            StatusCode::OK
        );
        let rec = store.get_config_proposal(pid).await.unwrap().unwrap();
        assert_eq!(rec.status, ConfigProposalStatus::Applied);
        assert!(rec.commit_hash.is_some());

        // Re-applying or dismissing an applied proposal -> 409 Conflict.
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid}/apply"),
                Some(&admin.token)
            )
            .await,
            StatusCode::CONFLICT
        );
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid}/dismiss"),
                Some(&admin.token)
            )
            .await,
            StatusCode::CONFLICT
        );

        // Second proposal is now stale (base_sha256 mismatch) -> 409 Conflict; dismiss succeeds -> 200.
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid2}/apply"),
                Some(&admin.token)
            )
            .await,
            StatusCode::CONFLICT
        );
        assert_eq!(
            status(
                &app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{pid2}/dismiss"),
                Some(&admin.token)
            )
            .await,
            StatusCode::OK
        );

        let _ = std::fs::remove_dir_all(&dir);

        // Readonly mode rejects apply with 409 and direct writes do not create orphan proposals.
        let (ro_app, ro_rt, _ro_store, ro_dir) = test_app_with_git_mode("readonly").await;
        let ro_direct = KernelBackend::write_config_file(
            &ro_rt,
            "domusd.toml".to_string(),
            "name = \"Dry Run\"\ngit_mode = \"readonly\"\n".to_string(),
            "chore: dry run".to_string(),
            AgentAutonomy::Direct,
        )
        .await
        .unwrap();
        assert!(!ro_direct.applied);
        assert!(ro_direct.proposal_id.is_none());

        let ro_prop = KernelBackend::write_config_file(
            &ro_rt,
            "domusd.toml".to_string(),
            "name = \"Proposed RO\"\ngit_mode = \"readonly\"\n".to_string(),
            "chore: propose ro".to_string(),
            AgentAutonomy::Propose,
        )
        .await
        .unwrap();
        let ro_pid = ro_prop.proposal_id.expect("ro proposal_id");
        assert_eq!(
            status(
                &ro_app,
                Method::POST,
                &format!("/api/v1/agent/proposals/{ro_pid}/apply"),
                Some("bootstrap-secret")
            )
            .await,
            StatusCode::CONFLICT
        );
        let _ = std::fs::remove_dir_all(&ro_dir);
    }

    #[tokio::test]
    async fn apply_proposal_validates_session_id_and_starts_continuation() {
        use axum::body::to_bytes;
        use domus_agent::{AgentAutonomy, AgentConfig, KernelBackend};
        use domus_store::ConfigProposalStatus;

        let (_app, mut rt, store, dir) = test_app_with_git_mode("embedded").await;
        rt.agent_config = Some(AgentConfig {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            api_key: "test-key".to_string(),
            model: "test-model".to_string(),
            title_model: None,
            autonomy: AgentAutonomy::Direct,
            max_turns: 4,
        });
        let app = build_router(rt.clone(), None);
        let session = store.create_agent_session("Apply Feedback").await.unwrap();

        let proposed = KernelBackend::edit_config_file(
            &rt,
            "domusd.toml".to_string(),
            "name = \"Test Home\"".to_string(),
            "name = \"Continued Home\"".to_string(),
            "chore(config): rename home".to_string(),
            AgentAutonomy::Propose,
        )
        .await
        .unwrap();
        let pid = proposed.proposal_id.expect("proposal_id");

        // Bogus session_id returns 400 before applying the proposal.
        let bad_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/v1/agent/proposals/{pid}/apply"))
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"session_id":"not-a-uuid"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            store
                .get_config_proposal(pid)
                .await
                .unwrap()
                .unwrap()
                .status,
            ConfigProposalStatus::Pending
        );

        // Valid session_id applies the proposal, appends an event message, and starts continuation.
        let ok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/v1/agent/proposals/{pid}/apply"))
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "session_id": session.id.to_string(),
                            "autonomy": "propose",
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);
        let body_bytes = to_bytes(ok_resp.into_body(), 64 * 1024).await.unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
        assert_eq!(payload["proposal"]["status"], "applied");
        assert_eq!(
            payload["continuation"]["session_id"],
            session.id.to_string()
        );
        assert_eq!(payload["continuation"]["running"], true);
        assert_eq!(payload["continuation"]["user_message"]["role"], "event");
        let event_text = payload["continuation"]["user_message"]["content"]
            .as_str()
            .unwrap_or("");
        assert!(event_text.contains("Applied domusd.toml"));
        assert!(event_text.contains("hot-reloaded"));

        // Clean up the background run so it does not linger past the test.
        let _ = rt.agent_runs.cancel_run(&rt, session.id).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn virtual_entities_and_runtime_automation_toggle_work_end_to_end() {
        use axum::body::to_bytes;

        let dir =
            std::env::temp_dir().join(format!("domusd-virtual-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(dir.join("automations")).unwrap();
        std::fs::write(
            dir.join("domusd.toml"),
            r#"
name = "Test Home"
git_mode = "readonly"

[rooms.living_room]
name = "Living Room"

[entities."living_room.grow_light_daily_hours"]
name = "Grow Light Hours"
room = "living_room"
[entities."living_room.grow_light_daily_hours".traits.number]
driver = "virtual"
default = 5.0
min = 0.0
max = 16.0
step = 0.5
unit = "h"

[entities."living_room.grow_light"]
name = "Grow Light"
room = "living_room"
[entities."living_room.grow_light".traits.switchable]
driver = "mock"
device = "grow1"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("automations/grow_lights.star"),
            r#"
def run(ctx):
    hours = number(ctx, "living_room.grow_light_daily_hours")
    return [intent("living_room.grow_light", power = hours >= 8.0, reason = "threshold")]

automation(
    reads = ["living_room.grow_light_daily_hours"],
    writes = ["living_room.grow_light"],
    run = run,
)
"#,
        )
        .unwrap();

        let store = Store::open_in_memory().await.unwrap();
        let prom = PrometheusBuilder::new().build_recorder().handle();
        let rt = KernelRuntime::boot(
            dir.clone(),
            dir.clone(),
            store,
            prom,
            Some("bootstrap-secret".to_string()),
            HashSet::new(),
            vec![],
            None,
            None,
            MatterBridgeConfig::default(),
        )
        .await
        .unwrap();
        let app = build_router(rt.clone(), None);

        // 1. Virtual entity boots with default 5.0 and trait_meta.number.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/entities/living_room.grow_light_daily_hours")
                    .header("authorization", "Bearer bootstrap-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 64 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["is_virtual"], true);
        assert_eq!(body["observed"]["number"]["value"]["value"], 5.0);
        assert_eq!(body["trait_meta"]["number"]["default"], 5.0);
        assert_eq!(body["trait_meta"]["number"]["unit"], "h");

        // 2. Out-of-bounds write returns 400.
        let bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/entities/living_room.grow_light_daily_hours/leases")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"owner":"web","priority":"manual","desired":{"kind":"number","value":24.0},"reason":"test","ttl_seconds":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

        // 3. Valid write persists virtual state and immediately triggers reactive automation -> power=true.
        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/entities/living_room.grow_light_daily_hours/leases")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"owner":"web","priority":"manual","desired":{"kind":"number","value":10.0},"reason":"test","ttl_seconds":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        {
            let st = rt.state.read().await;
            let leases = st.arbitrator.active_leases(chrono::Utc::now());
            assert!(leases.iter().any(|l| {
                l.entity_id == "living_room.grow_light"
                    && l.owner == "auto:grow_lights"
                    && l.desired == domus_core::TraitValue::Switchable { on: true }
            }));
        }

        // 4. Disabling automation releases its auto:grow_lights lease immediately.
        let disable = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/v1/automations/grow_lights")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(disable.status(), StatusCode::OK);
        {
            let st = rt.state.read().await;
            assert!(!st.is_automation_enabled("grow_lights"));
            assert!(
                st.arbitrator
                    .active_leases(chrono::Utc::now())
                    .iter()
                    .all(|l| l.owner != "auto:grow_lights")
            );
        }

        // 5. Re-enabling automation + setting back to default 5.0 reconciles to power=false.
        let enable = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/v1/automations/grow_lights")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(enable.status(), StatusCode::OK);

        let reset = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/entities/living_room.grow_light_daily_hours/leases")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"owner":"web","priority":"manual","desired":{"kind":"number","value":5.0},"reason":"reset","ttl_seconds":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reset.status(), StatusCode::OK);
        {
            let st = rt.state.read().await;
            let leases = st.arbitrator.active_leases(chrono::Utc::now());
            assert!(leases.iter().any(|l| {
                l.entity_id == "living_room.grow_light"
                    && l.owner == "auto:grow_lights"
                    && l.desired == domus_core::TraitValue::Switchable { on: false }
            }));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn schedule_automation_exposes_upcoming_plan_and_updates_on_virtual_entity_change() {
        use axum::body::to_bytes;

        let dir =
            std::env::temp_dir().join(format!("domusd-schedule-api-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("topology")).unwrap();
        std::fs::create_dir_all(dir.join("automations")).unwrap();
        std::fs::write(
            dir.join("domusd.toml"),
            r#"
name = "Schedule Test"

[location]
latitude = 37.7749
longitude = -122.4194
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("topology/living.toml"),
            r#"
[rooms.living_room]
name = "Living Room"

[entities."living_room.grow_light_daily_hours"]
name = "Daily Hours"
room = "living_room"
[entities."living_room.grow_light_daily_hours".traits.number]
driver = "virtual"
default = 4.0
min = 0.0
max = 12.0
step = 0.5
unit = "h"

[entities."living_room.grow_light"]
name = "Grow Light"
room = "living_room"
[entities."living_room.grow_light".traits.switchable]
driver = "mock"
device = "grow1"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("automations/grow_lights.star"),
            r#"
def run(ctx):
    hours = number(ctx, "living_room.grow_light_daily_hours")
    half = duration(hours = hours / 2.0)
    noon = ctx["clock"]["solar_noon"]
    on = hours > 0 and ctx["clock"]["now"] >= (noon - half) and ctx["clock"]["now"] < (noon + half)
    return [intent("living_room.grow_light", power = on, reason = "solar schedule")]

automation(
    reads = ["living_room.grow_light_daily_hours"],
    writes = ["living_room.grow_light"],
    clock = True,
    run = run,
)
"#,
        )
        .unwrap();

        let store = Store::open_in_memory().await.unwrap();
        let prom = PrometheusBuilder::new().build_recorder().handle();
        let rt = KernelRuntime::boot(
            dir.clone(),
            dir.clone(),
            store,
            prom,
            Some("bootstrap-secret".to_string()),
            HashSet::new(),
            vec![],
            None,
            None,
            MatterBridgeConfig::default(),
        )
        .await
        .unwrap();
        let app = build_router(rt.clone(), None);

        // 1. GET /api/v1/automations marks it scheduled with manifest + upcoming transitions.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/automations")
                    .header("authorization", "Bearer bootstrap-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let autos: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 64 * 1024).await.unwrap()).unwrap();
        let auto = &autos["automations"][0];
        assert_eq!(auto["name"], "grow_lights");
        assert_eq!(auto["scheduled"], true);
        assert_eq!(auto["clock"], true);
        assert_eq!(
            auto["reads"],
            serde_json::json!(["living_room.grow_light_daily_hours"])
        );
        assert_eq!(
            auto["writes"],
            serde_json::json!(["living_room.grow_light"])
        );
        let initial_upcoming = auto["upcoming"].as_array().unwrap();
        assert!(
            !initial_upcoming.is_empty(),
            "expected upcoming transitions on scheduled automation"
        );
        let initial_first_at = initial_upcoming[0]["at"].as_str().unwrap().to_string();

        // 2. GET /api/v1/entities exposes schedule_readers/schedule_upcoming on the virtual entity
        //    and next_scheduled on the controlled grow light.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/entities")
                    .header("authorization", "Bearer bootstrap-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let entities: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 64 * 1024).await.unwrap()).unwrap();
        let list = entities["entities"].as_array().unwrap();
        let grow = list
            .iter()
            .find(|e| e["id"] == "living_room.grow_light")
            .unwrap();
        let hours_ent = list
            .iter()
            .find(|e| e["id"] == "living_room.grow_light_daily_hours")
            .unwrap();
        assert_eq!(grow["next_scheduled"]["automation"], "grow_lights");
        assert_eq!(
            grow["next_scheduled"]["at"].as_str().unwrap(),
            initial_first_at
        );
        assert_eq!(
            hours_ent["schedule_readers"],
            serde_json::json!(["grow_lights"])
        );
        assert_eq!(
            hours_ent["schedule_upcoming"][0]["at"].as_str().unwrap(),
            initial_first_at
        );

        // 3. Updating the virtual entity immediately recalculates upcoming transitions.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/entities/living_room.grow_light_daily_hours/leases")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"owner":"web","priority":"manual","desired":{"kind":"number","value":8.0},"reason":"slider","ttl_seconds":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/entities/living_room.grow_light_daily_hours")
                    .header("authorization", "Bearer bootstrap-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let updated: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 64 * 1024).await.unwrap()).unwrap();
        let updated_first_at = updated["schedule_upcoming"][0]["at"].as_str().unwrap();
        assert_ne!(
            updated_first_at, initial_first_at,
            "changing virtual hours entity must shift the scheduled transition timestamp immediately"
        );

        // 4. Disabling the automation clears next_scheduled and schedule_upcoming.
        let disable = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/v1/automations/grow_lights")
                    .header("authorization", "Bearer bootstrap-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(disable.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/entities/living_room.grow_light")
                    .header("authorization", "Bearer bootstrap-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let grow_after: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 64 * 1024).await.unwrap()).unwrap();
        assert!(grow_after["next_scheduled"].is_null());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
