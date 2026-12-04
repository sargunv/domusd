# Google Nest SDM Driver (`nest_sdm`)

`domusd` includes a direct Google Smart Device Management (SDM) REST driver for
Nest thermostats (`sdm.devices.types.THERMOSTAT`). It polls the SDM REST API on
a configurable interval (default `60s`) with proactive OAuth 2.0 token refresh —
avoiding GCP Pub/Sub topic/subscription setup drift.

## Making OAuth Durable (Avoiding 7-Day Expiry)

On a personal `@gmail.com` Google account, SDM OAuth refresh tokens only expire
every 7 days when the Google Cloud OAuth consent screen is left in **Testing**
mode:

1. Open Google Cloud Console → **Google Auth Platform → Audience** (formerly
   _OAuth consent screen_).
2. Click **Publish App** so Publishing status reads **In Production**.
3. You do **not** need to submit the app for Google verification for personal
   use — during consent, click _Advanced → Go to <app>_ once.
4. Refresh tokens minted while **In Production** persist indefinitely until
   manually revoked or your Google password changes.

## 1. Mint a Production Refresh Token

```bash
domusctl nest-auth \
  --project-id "<device-access-project-uuid>" \
  --client-id "<oauth-client-id>" \
  --client-secret "<oauth-client-secret>" \
  --redirect-uri "https://www.google.com"
```

Open the printed Partner Connections URL, approve access, and paste either the
full redirected URL or the `code=` parameter. `domusctl nest-auth` exchanges the
code, lists your discovered SDM thermostat device IDs, and prints the
`DOMUSD_NEST_*` environment variables.

## 2. Configure `domusd.toml`

```toml
[bridges.nest_sdm]
project_id = "00000000-0000-0000-0000-000000000000"
client_id_env = "DOMUSD_NEST_CLIENT_ID"
client_secret_env = "DOMUSD_NEST_CLIENT_SECRET"
refresh_token_env = "DOMUSD_NEST_REFRESH_TOKEN"
poll_interval_secs = 60
read_only = false
```

## 3. Bind Entities in `topology/*.toml`

```toml
[entities."bedroom.thermostat"]
name = "Thermostat"
room = "bedroom"
tags = ["climate", "nest"]
[entities."bedroom.thermostat".traits.climate]
driver = "nest_sdm"
device = "<short-sdm-device-id>"
```

Supported climate modes: `off`, `heat`, `cool`, and `heat_cool` (`auto` maps to
`heat_cool`). When Eco mode (`MANUAL_ECO`) is active, changing to a non-off mode
or setpoint automatically disables Eco first.
