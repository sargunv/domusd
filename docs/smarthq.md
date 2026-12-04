# GE Profile / SmartHQ Driver (`smarthq`)

`domusd` connects natively to GE Appliances' SmartHQ WebSocket (`wss://`) API
using a durable OAuth 2.0 `refresh_token`, streaming real-time ERD register
updates for GE Profile / Café / Monogram ovens and appliances.

## 1. Authenticate Once (`domusctl smarthq-auth`)

```bash
domusctl smarthq-auth --region US
```

Enter your SmartHQ email and password (and the emailed/SMS MFA verification code
if prompted). `domusctl smarthq-auth` prints a
`DOMUSD_SMARTHQ_REFRESH_TOKEN=...` line that `domusd` uses to refresh access
tokens silently without repeating MFA.

## 2. Configure `domusd.toml`

```toml
[bridges.smarthq]
region = "US"
refresh_token_env = "DOMUSD_SMARTHQ_REFRESH_TOKEN"
read_only = false
```

## 3. Bind Entities in `topology/*.toml`

Use the appliance MAC/ID shown in the Discovery inbox (uppercase, e.g.
`D828C9001122`):

```toml
[entities."kitchen.oven"]
name = "GE Profile Oven"
room = "kitchen"
tags = ["appliance", "smarthq"]
[entities."kitchen.oven".traits.climate]
driver = "smarthq"
device = "D828C9001122"
```

### Supported Sub-Selectors

- `<MAC>` (or `<MAC>:lower` for double ovens): `climate` (mode: `off`, `bake`,
  `bake_preheat`, `conv_bake`, `conv_roast`, `broil_high`, `broil_low`,
  `air_fry`, `warm`, `proof`, etc.; display/raw current temp & setpoint).
- `<MAC>:display_temp`, `<MAC>:raw_temp`, `<MAC>:probe_temp`: `sensor` (`°C`).
- `<MAC>:cook_time_remaining`, `<MAC>:kitchen_timer`: `sensor` (`min`).
- `<MAC>:probe_present`, `<MAC>:remote_enabled`, `<MAC>:door_open`:
  `binary_sensor`.
- `<MAC>:light`: `switchable` (oven light on/off).

For lower cavities on double ovens, prefix sensor names with `lower_` (e.g.
`<MAC>:lower_raw_temp`, `<MAC>:lower_cook_time_remaining`).
