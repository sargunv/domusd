#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography>=43"]
# ///
"""A throwaway OIDC provider for trying the apps' SSO sign-in locally.

It signs in one demo user after a single tap. Never expose it beyond localhost.

    uv run mobile/dev/mock-oidc.py --port 9400
    domusd ... --oidc-issuer http://localhost:9400 --oidc-client-id domusd \\
      --oidc-client-secret dev --public-url http://localhost:8080
"""

import argparse
import base64
import html
import json
import secrets
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlparse

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa

KEY = rsa.generate_private_key(public_exponent=65537, key_size=2048)
KID = secrets.token_hex(4)
CODES: dict[str, dict] = {}
USER = {
    "sub": "demo-user",
    "name": "Demo User",
    "preferred_username": "demo",
    "email": "demo@example.com",
    "email_verified": True,
}


def b64(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def b64_int(n: int) -> str:
    return b64(n.to_bytes((n.bit_length() + 7) // 8, "big"))


def sign_jwt(claims: dict) -> str:
    header = {"alg": "RS256", "typ": "JWT", "kid": KID}
    signing_input = (
        f"{b64(json.dumps(header).encode())}.{b64(json.dumps(claims).encode())}"
    )
    signature = KEY.sign(
        signing_input.encode(), padding.PKCS1v15(), hashes.SHA256()
    )
    return f"{signing_input}.{b64(signature)}"


class Handler(BaseHTTPRequestHandler):
    issuer = ""

    def send_json(self, body: dict, status: int = 200) -> None:
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self) -> None:
        url = urlparse(self.path)
        query = {k: v[0] for k, v in parse_qs(url.query).items()}
        if url.path == "/.well-known/openid-configuration":
            self.send_json(
                {
                    "issuer": self.issuer,
                    "authorization_endpoint": f"{self.issuer}/authorize",
                    "token_endpoint": f"{self.issuer}/token",
                    "userinfo_endpoint": f"{self.issuer}/userinfo",
                    "jwks_uri": f"{self.issuer}/jwks",
                    "response_types_supported": ["code"],
                    "subject_types_supported": ["public"],
                    "id_token_signing_alg_values_supported": ["RS256"],
                    "scopes_supported": ["openid", "profile", "email"],
                    "code_challenge_methods_supported": ["S256"],
                }
            )
        elif url.path == "/jwks":
            numbers = KEY.public_key().public_numbers()
            self.send_json(
                {
                    "keys": [
                        {
                            "kty": "RSA",
                            "use": "sig",
                            "alg": "RS256",
                            "kid": KID,
                            "n": b64_int(numbers.n),
                            "e": b64_int(numbers.e),
                        }
                    ]
                }
            )
        elif url.path == "/authorize":
            self.authorize_page(query)
        elif url.path == "/approve":
            code = secrets.token_urlsafe(24)
            CODES[code] = {
                "nonce": query.get("nonce"),
                "client_id": query.get("client_id"),
            }
            target = f"{query['redirect_uri']}?{urlencode({'code': code, 'state': query.get('state', '')})}"
            self.send_response(302)
            self.send_header("location", target)
            self.end_headers()
        elif url.path == "/userinfo":
            self.send_json(USER)
        else:
            self.send_json({"error": "not_found"}, 404)

    def authorize_page(self, query: dict) -> None:
        approve = html.escape(f"/approve?{urlencode(query)}", quote=True)
        page = f"""<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Mock SSO</title><style>
body{{font:17px system-ui;margin:0;display:grid;place-items:center;min-height:100vh;background:#f3f4f6;color:#111}}
main{{background:#fff;border-radius:20px;padding:32px 24px;width:min(360px,86vw);box-shadow:0 2px 12px #0001;text-align:center}}
h1{{font-size:22px;margin:0 0 6px}}p{{color:#555;margin:0 0 24px}}
a{{display:block;background:#2b59c3;color:#fff;text-decoration:none;padding:14px;border-radius:999px;font-weight:600}}
</style></head><body><main><h1>Mock SSO</h1><p>Local development identity provider</p>
<a href="{approve}">Continue as {html.escape(USER["name"])}</a></main></body></html>"""
        data = page.encode()
        self.send_response(200)
        self.send_header("content-type", "text/html; charset=utf-8")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self) -> None:
        if urlparse(self.path).path != "/token":
            self.send_json({"error": "not_found"}, 404)
            return
        body = self.rfile.read(
            int(self.headers.get("content-length", 0))
        ).decode()
        form = {k: v[0] for k, v in parse_qs(body).items()}
        grant = CODES.pop(form.get("code", ""), None)
        if grant is None:
            self.send_json({"error": "invalid_grant"}, 400)
            return
        client_id = grant["client_id"] or form.get("client_id", "")
        now = int(time.time())
        claims = {
            **USER,
            "iss": self.issuer,
            "aud": client_id,
            "iat": now,
            "exp": now + 600,
        }
        if grant["nonce"]:
            claims["nonce"] = grant["nonce"]
        self.send_json(
            {
                "access_token": secrets.token_urlsafe(24),
                "token_type": "Bearer",
                "expires_in": 600,
                "id_token": sign_jwt(claims),
            }
        )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=9400)
    parser.add_argument("--issuer", help="defaults to http://localhost:PORT")
    args = parser.parse_args()
    Handler.issuer = (args.issuer or f"http://localhost:{args.port}").rstrip(
        "/"
    )
    print(f"mock OIDC issuer at {Handler.issuer}", flush=True)
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
