use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::http::HeaderMap;
use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

pub const SESSION_COOKIE: &str = "domusd_session";
pub const TX_COOKIE: &str = "domusd_oidc_tx";
const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;
const TX_TTL_SECS: i64 = 10 * 60;
const MOBILE_CODE_TTL_SECS: i64 = 120;

/// The only redirect URI native apps may use for the mobile OIDC handoff.
pub const MOBILE_REDIRECT_URI: &str = "domusd://auth/callback";

#[derive(Debug, Clone)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub public_url: String,
    pub secure_cookies: bool,
    pub session_secret: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionUser {
    pub sub: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub exp: i64,
}

/// A native app's sign-in request, carried through the browser OIDC flow so
/// the callback can hand a one-time code back to the app instead of setting a
/// session cookie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileHandoff {
    pub redirect_uri: String,
    /// The app's PKCE S256 challenge, checked again at code exchange.
    pub code_challenge: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OidcTxPayload {
    state: String,
    nonce: String,
    pkce_verifier: String,
    exp: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mobile: Option<MobileHandoff>,
}

/// A one-time mobile code waiting for its exchange.
#[derive(Debug, Clone)]
pub struct PendingMobileCode {
    pub user_id: Uuid,
    pub code_challenge: String,
    expires_at: i64,
}

#[derive(Clone)]
pub struct OidcAuth {
    cfg: OidcConfig,
    http_client: openidconnect::reqwest::Client,
    metadata: Arc<OnceCell<CoreProviderMetadata>>,
    /// Pending mobile codes keyed by the SHA-256 of the code.
    mobile_codes: Arc<Mutex<HashMap<String, PendingMobileCode>>>,
}

impl OidcAuth {
    pub fn new(mut cfg: OidcConfig) -> Result<Self> {
        if cfg.session_secret.len() < 32 {
            let mut key = vec![0u8; 32];
            rand::rng().fill_bytes(&mut key);
            cfg.session_secret = key;
        }
        let http_client = openidconnect::reqwest::ClientBuilder::new()
            .redirect(openidconnect::reqwest::redirect::Policy::none())
            .build()
            .context("building OIDC HTTP client")?;
        Ok(Self {
            cfg,
            http_client,
            metadata: Arc::new(OnceCell::new()),
            mobile_codes: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn secure_cookies(&self) -> bool {
        self.cfg.secure_cookies
    }

    async fn discover(&self) -> Result<&CoreProviderMetadata> {
        self.metadata
            .get_or_try_init(|| async {
                let issuer = IssuerUrl::new(self.cfg.issuer.clone())
                    .context("invalid DOMUSD_OIDC_ISSUER URL")?;
                CoreProviderMetadata::discover_async(issuer, &self.http_client)
                    .await
                    .context("discovering OIDC provider metadata")
            })
            .await
    }

    fn redirect_url(&self) -> Result<RedirectUrl> {
        let base = self.cfg.public_url.trim_end_matches('/');
        RedirectUrl::new(format!("{base}/api/v1/auth/oidc/callback"))
            .context("invalid DOMUSD_PUBLIC_URL for OIDC callback")
    }

    pub async fn begin_login(&self, mobile: Option<MobileHandoff>) -> Result<(String, String)> {
        let meta = self.discover().await?;
        let redirect = self.redirect_url()?;
        let client = CoreClient::from_provider_metadata(
            meta.clone(),
            ClientId::new(self.cfg.client_id.clone()),
            Some(ClientSecret::new(self.cfg.client_secret.clone())),
        )
        .set_redirect_uri(redirect);

        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let (auth_url, csrf_state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("openid".to_string()))
            .add_scope(Scope::new("email".to_string()))
            .add_scope(Scope::new("profile".to_string()))
            .set_pkce_challenge(pkce_challenge)
            .url();

        let tx = OidcTxPayload {
            state: csrf_state.secret().clone(),
            nonce: nonce.secret().clone(),
            pkce_verifier: pkce_verifier.secret().clone(),
            exp: Utc::now().timestamp() + TX_TTL_SECS,
            mobile,
        };
        let signed_tx = sign_payload(&self.cfg.session_secret, &tx)?;
        let tx_cookie = format_cookie(TX_COOKIE, &signed_tx, TX_TTL_SECS, self.cfg.secure_cookies);
        Ok((auth_url.to_string(), tx_cookie))
    }

    /// Completes the browser flow, returning the verified user and the mobile
    /// handoff if a native app started it.
    pub async fn finish_login(
        &self,
        code: &str,
        state: &str,
        headers: &HeaderMap,
    ) -> Result<(SessionUser, Option<MobileHandoff>)> {
        let raw_tx = extract_cookie(headers, TX_COOKIE)
            .ok_or_else(|| anyhow::anyhow!("missing OIDC transaction cookie"))?;
        let tx: OidcTxPayload = verify_payload(&self.cfg.session_secret, &raw_tx)?;
        if tx.exp < Utc::now().timestamp() {
            anyhow::bail!("OIDC login transaction expired");
        }
        if tx.state != state {
            anyhow::bail!("OIDC state mismatch");
        }

        let meta = self.discover().await?;
        let redirect = self.redirect_url()?;
        let client = CoreClient::from_provider_metadata(
            meta.clone(),
            ClientId::new(self.cfg.client_id.clone()),
            Some(ClientSecret::new(self.cfg.client_secret.clone())),
        )
        .set_redirect_uri(redirect);

        let token_res = client
            .exchange_code(AuthorizationCode::new(code.to_string()))?
            .set_pkce_verifier(PkceCodeVerifier::new(tx.pkce_verifier))
            .request_async(&self.http_client)
            .await
            .context("exchanging OIDC authorization code")?;

        let id_token = token_res
            .id_token()
            .ok_or_else(|| anyhow::anyhow!("OIDC provider did not return an ID token"))?;
        let claims = id_token
            .claims(&client.id_token_verifier(), &Nonce::new(tx.nonce))
            .context("verifying OIDC ID token")?;

        let verified_email = if claims.email_verified().unwrap_or(false) {
            claims.email().map(|e| e.to_string())
        } else {
            None
        };
        let user = SessionUser {
            sub: claims.subject().to_string(),
            email: verified_email,
            name: claims
                .name()
                .and_then(|n| n.get(None))
                .map(|n| n.to_string()),
            exp: Utc::now().timestamp() + SESSION_TTL_SECS,
        };
        Ok((user, tx.mobile))
    }

    /// The signed browser session cookie for `user`.
    pub fn session_cookie(&self, user: &SessionUser) -> Result<String> {
        let signed = sign_payload(&self.cfg.session_secret, user)?;
        Ok(format_cookie(
            SESSION_COOKIE,
            &signed,
            SESSION_TTL_SECS,
            self.cfg.secure_cookies,
        ))
    }

    /// Mints a short-lived, single-use code for the app to exchange, bound to
    /// its PKCE challenge.
    pub fn issue_mobile_code(&self, user_id: Uuid, code_challenge: String) -> String {
        let mut raw = [0u8; 32];
        rand::rng().fill_bytes(&mut raw);
        let code = URL_SAFE_NO_PAD.encode(raw);
        let now = Utc::now().timestamp();
        let mut codes = self
            .mobile_codes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        codes.retain(|_, pending| pending.expires_at > now);
        codes.insert(
            sha256_hex(&code),
            PendingMobileCode {
                user_id,
                code_challenge,
                expires_at: now + MOBILE_CODE_TTL_SECS,
            },
        );
        code
    }

    /// Consumes a mobile code. Whatever happens next, it can't be used again.
    pub fn take_mobile_code(&self, code: &str) -> Option<PendingMobileCode> {
        let now = Utc::now().timestamp();
        let mut codes = self
            .mobile_codes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        codes.retain(|_, pending| pending.expires_at > now);
        codes.remove(&sha256_hex(code))
    }

    pub fn verify_session_headers(&self, headers: &HeaderMap) -> Option<SessionUser> {
        let raw = extract_cookie(headers, SESSION_COOKIE)?;
        let user: SessionUser = verify_payload(&self.cfg.session_secret, &raw).ok()?;
        if user.exp < Utc::now().timestamp() {
            return None;
        }
        Some(user)
    }

    pub fn clear_cookie(&self, name: &str) -> String {
        format_cookie(name, "", 0, self.cfg.secure_cookies)
    }
}

/// Whether `raw` is a well-formed PKCE code verifier or S256 challenge
/// (RFC 7636: 43–128 unreserved characters).
pub fn is_valid_pkce_param(raw: &str) -> bool {
    (43..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
}

/// Checks a PKCE verifier against an S256 challenge in constant time.
pub fn verify_pkce_s256(verifier: &str, challenge: &str) -> bool {
    let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    domus_store::ct_eq(expected.as_bytes(), challenge.as_bytes())
}

fn sha256_hex(value: &str) -> String {
    use std::fmt::Write;
    Sha256::digest(value.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

pub fn format_cookie(name: &str, value: &str, max_age_secs: i64, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}{secure_attr}")
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn sign_payload<T: Serialize>(secret: &[u8], payload: &T) -> Result<String> {
    let json = serde_json::to_vec(payload)?;
    let encoded = URL_SAFE_NO_PAD.encode(&json);
    let mut mac =
        HmacSha256::new_from_slice(secret).map_err(|e| anyhow::anyhow!("HMAC init: {e}"))?;
    mac.update(encoded.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(format!("{encoded}.{sig}"))
}

fn verify_payload<T: for<'de> Deserialize<'de>>(secret: &[u8], token: &str) -> Result<T> {
    let (encoded, sig_b64) = token
        .split_once('.')
        .ok_or_else(|| anyhow::anyhow!("malformed signed cookie"))?;
    let sig = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .context("invalid signature encoding")?;
    let mut mac =
        HmacSha256::new_from_slice(secret).map_err(|e| anyhow::anyhow!("HMAC init: {e}"))?;
    mac.update(encoded.as_bytes());
    mac.verify_slice(&sig)
        .map_err(|_| anyhow::anyhow!("invalid cookie signature"))?;
    let json = URL_SAFE_NO_PAD
        .decode(encoded)
        .context("invalid payload encoding")?;
    Ok(serde_json::from_slice(&json)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_verifies_and_rejects_tampered_session_cookies() {
        let secret = b"0123456789abcdef0123456789abcdef";
        let user = SessionUser {
            sub: "user-123".to_string(),
            email: Some("home@example.com".to_string()),
            name: Some("Home Admin".to_string()),
            exp: Utc::now().timestamp() + 3600,
        };
        let signed = sign_payload(secret, &user).unwrap();
        let parsed: SessionUser = verify_payload(secret, &signed).unwrap();
        assert_eq!(parsed.sub, "user-123");
        assert_eq!(parsed.email.as_deref(), Some("home@example.com"));

        // Tampering fails verification.
        let tampered = format!("{signed}x");
        assert!(verify_payload::<SessionUser>(secret, &tampered).is_err());

        // Wrong secret fails verification.
        assert!(
            verify_payload::<SessionUser>(b"wrong-secret-0123456789abcdef01", &signed).is_err()
        );
    }

    #[test]
    fn verifies_pkce_s256_rfc7636_vector() {
        // RFC 7636 appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(is_valid_pkce_param(verifier));
        assert!(is_valid_pkce_param(challenge));
        assert!(verify_pkce_s256(verifier, challenge));
        assert!(!verify_pkce_s256(verifier, &challenge.replace('E', "F")));
        assert!(!is_valid_pkce_param("too-short"));
        assert!(!is_valid_pkce_param(&"a".repeat(129)));
        assert!(!is_valid_pkce_param(&format!("{verifier}+")));
    }

    #[test]
    fn mobile_codes_are_single_use() {
        let auth = OidcAuth::new(OidcConfig {
            issuer: "https://idp.example.com".to_string(),
            client_id: "domusd".to_string(),
            client_secret: "secret".to_string(),
            public_url: "https://domusd.example.com".to_string(),
            secure_cookies: true,
            session_secret: Vec::new(),
        })
        .unwrap();
        let user_id = Uuid::now_v7();
        let code = auth.issue_mobile_code(user_id, "challenge".to_string());
        assert!(auth.take_mobile_code("not-a-code").is_none());
        let pending = auth.take_mobile_code(&code).unwrap();
        assert_eq!(pending.user_id, user_id);
        assert_eq!(pending.code_challenge, "challenge");
        assert!(auth.take_mobile_code(&code).is_none());
    }
}
