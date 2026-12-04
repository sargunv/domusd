# Local Tuya LAN Driver (`tuya`)

`domusd` talks directly to Tuya Wi-Fi smart plugs, switches, and relays over TCP
port `6668` on the local LAN using protocol versions **3.3**, **3.4**, and
**3.5** — with zero cloud polling and zero Home Assistant dependency.

## 1. Obtain the one-time `local_key`

Every Tuya Wi-Fi device encrypts local LAN frames with a 16-character
`local_key` provisioned when the device was paired to the Tuya / Smart Life app.
The key stays valid indefinitely unless you factory-reset and re-pair the
device.

### Option A: Smart Life / Tuya Smart QR login (no Tuya IoT developer account needed)

Using Python's `tuya-device-sharing-sdk` (the same QR flow used by Home
Assistant's Tuya integration):

```bash
uvx --with tuya-device-sharing-sdk --with cryptography python3 - <<'PY'
from tuya_sharing import LoginControl, Manager

CLIENT_ID = "HA_3y9q4ak7g4ephrvke"
# Paste your Smart Life "User Code" from Smart Life app -> Me -> Settings -> Account and Security -> User Code
user_code = input("Smart Life User Code: ").strip()
lc = LoginControl()
ok, qr = lc.qr_code(CLIENT_ID, "smartlife", user_code)
print("Scan this QR payload with Smart Life app:", qr["qrcode"])
input("Press Enter after confirming in the Smart Life app...")
ok, info = lc.login_result(qr["qrcode"], CLIENT_ID, user_code)
mgr = Manager(CLIENT_ID, user_code, info["terminal_id"], info["endpoint"], info)
mgr.update_device_cache()
for dev in mgr.device_map.values():
    print(f"{dev.name}: id={dev.id} local_key={dev.local_key} dps={list(dev.local_strategy.keys())}")
PY
```

### Option B: `tinytuya wizard` (Tuya IoT Platform)

If you already have a Tuya IoT Platform project linked to your Smart Life
account:

```bash
uvx tinytuya wizard
```

`tinytuya` saves `devices.json` containing each device's `id`, `key`
(`local_key`), LAN `ip`, and protocol `version` (`3.3`, `3.4`, or `3.5`).

## 2. Configure `domusd.toml`

Store the 16-character key in an environment variable or secret file, then add a
`[[bridges.tuya]]` entry in `domusd.toml`:

```toml
[[bridges.tuya]]
id = "towel_warmer"
host = "192.0.2.64"
port = 6668
device_id = "eb0123456789abcdef0123"
local_key_env = "DOMUSD_TUYA_TOWEL_WARMER_KEY" # or local_key_file = "/run/secrets/tuya-towel-warmer.key"
version = "auto" # "auto" (tries 3.5 -> 3.4 -> 3.3), "3.3", "3.4", or "3.5"
poll_interval_secs = 15
switch_dp = "1"
# Optional power/energy monitoring DPS (e.g. smart plugs):
# power_dp = "19"
# power_scale = 0.1
# energy_dp = "17"
# energy_scale = 0.01
read_only = false
```

## 3. Bind entities in `topology/`

```toml
[entities."bathroom.towel_warmer"]
name = "Towel Warmer"
room = "bathroom"
tags = ["appliance", "tuya"]
matter_expose = true
traits.switchable = { driver = "tuya", device = "towel_warmer" }
# Optional energy meter trait if power_dp/energy_dp is set:
# traits.energy_meter = { driver = "tuya", device = "towel_warmer" }
```

For multi-gang switches or power strips, target individual boolean DPS IDs with
`device = "<id>:dp<N>"` (for example `device = "power_strip:dp2"`).
