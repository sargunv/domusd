pub(super) struct BuiltinDoc {
    pub(super) name: &'static str,
    pub(super) signature: &'static str,
    pub(super) summary: &'static str,
    pub(super) example: &'static str,
    pub(super) is_dashboard: bool,
}

pub(super) const STARLARK_BUILTINS: &[BuiltinDoc] = &[
    BuiltinDoc {
        name: "intent",
        signature: "intent(entity_id, power=None, brightness_pct=None, kelvin=None, action=None, reason=\"automation\", delay_ms=None, after_secs=None)",
        summary: "Declare desired state (or a delayed command) for an entity.",
        example: "intent(\"living_room.lamp\", power=True, reason=\"evening schedule\")",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "trigger",
        signature: "trigger(entity_id, action=None, reason=\"trigger\", delay_ms=None, after_secs=None)",
        summary: "Fire a momentary `trigger_only` command on an entity, optionally after a delay.",
        example: "trigger(\"living_room.tv\", \"hdmi_4\", after_secs=8)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "acquire_lease",
        signature: "acquire_lease(entity_id, owner, priority=\"automation\", ttl_seconds=None, reason=\"\", power=None, brightness_pct=None, kelvin=None, media_state=None, volume=None)",
        summary: "Acquire a timed or owned override on an entity (e.g., from `on_event`).",
        example: "acquire_lease(\"bedroom.speaker\", \"sleep\", ttl_seconds=3600, media_state=\"playing\", volume=0.2)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "release_lease",
        signature: "release_lease(entity_id, owner)",
        summary: "Release a previously acquired override by owner.",
        example: "release_lease(\"bedroom.speaker\", \"sleep\")",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "is_on",
        signature: "is_on(world, entity_id) -> bool",
        summary: "Return whether an entity's reported `switchable` trait is currently on.",
        example: "if is_on(world, \"living_room.lamp\"):",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "media_state",
        signature: "media_state(world, entity_id) -> str | None",
        summary: "Return an entity's reported `media_player` playback state (`\"playing\"`, `\"off\"`, `\"idle\"`, etc.).",
        example: "if media_state(world, \"living_room.tv\") == \"off\":",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "has_lease",
        signature: "has_lease(world, entity_id, owner) -> bool",
        summary: "Check whether `owner` currently holds an active override on `entity_id`.",
        example: "if has_lease(world, \"kitchen.lights\", \"web:user\"):",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "room_entities",
        signature: "room_entities(world, room_id) -> list[str]",
        summary: "Return the sorted list of entity IDs declared in `room_id`.",
        example: "for eid in room_entities(world, \"living_room\"):",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "input",
        signature: "input(world, key, default)",
        summary: "Read a mutable input declared under `[inputs.<key>]` in `domusd.toml` (returns runtime override or default).",
        example: "hours = input(world, \"grow_light_daily_hours\", 5.0)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "duration",
        signature: "duration(seconds=0, minutes=0, hours=0) -> int",
        summary: "Convert seconds/minutes/hours into integer seconds (for `clock[\"now\"]` arithmetic).",
        example: "half = duration(hours=hours / 2.0)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "alert",
        signature: "alert(title, message, severity=\"warning\")",
        summary: "Emit an alert event into the kernel event log.",
        example: "alert(\"Door open\", \"Front door open for 15 minutes\", severity=\"info\")",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "page",
        signature: "page(title, sections)",
        summary: "Root return value of `def dashboard(world):` containing ordered sections/cards.",
        example: "page(\"Home\", [card(\"Living Room\", [dimmer(\"living_room.ceiling\")])])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "card",
        signature: "card(title, widgets)",
        summary: "Render a titled card panel of device rows on the dashboard grid.",
        example: "card(\"Living Room\", [dimmer(\"living_room.lamp\"), toggle(\"living_room.fan\")])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "section",
        signature: "section(title, widgets, layout=None, columns=None)",
        summary: "Group widgets into a section (`layout=\"card\"`, `\"strip\"`, or `\"grid\"` with `columns=1..6`).",
        example: "section(\"Inputs\", [action_button(\"PS5\", \"select_input\", {\"input\": \"ps5\"})], layout=\"grid\", columns=5)",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "toggle",
        signature: "toggle(entity_id, label=None)",
        summary: "Render a switchable device row with live reported state and toggle control.",
        example: "toggle(\"kitchen.under_cabinet\", label=\"Under-cabinet\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "dimmer",
        signature: "dimmer(entity_id, label=None)",
        summary: "Render a dimmable light row with brightness slider and power toggle.",
        example: "dimmer(\"living_room.ceiling\", label=\"Ceiling lights\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "scene_button",
        signature: "scene_button(label, scene)",
        summary: "Render a one-tap scene pill in the Home header bar.",
        example: "scene_button(\"Evening\", \"evening\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "action_button",
        signature: "action_button(label, action, args=None)",
        summary: "Render a button that invokes a Starlark `on_action(action, args, world, clock)` handler.",
        example: "action_button(\"PS5\", \"select_input\", {\"input\": \"ps5\"})",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "trigger_button",
        signature: "trigger_button(label, entity_id, action=None)",
        summary: "Render a button that fires a `trigger_only` command on an entity.",
        example: "trigger_button(\"HDMI 1\", \"living_room.tv\", \"hdmi_1\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "metric_card",
        signature: "metric_card(entity_id, metrics, label=None)",
        summary: "Render live sensor readings (e.g. `[\"co2_ppm\", \"temp_c\", \"humidity_pct\"]`).",
        example: "metric_card(\"living_room.air\", [\"co2_ppm\", \"temp_c\"])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "media_card",
        signature: "media_card(entity_id, label=None)",
        summary: "Render a speaker / TV media player row with playback control.",
        example: "media_card(\"living_room.speaker\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "climate_card",
        signature: "climate_card(entity_id, label=None)",
        summary: "Render a thermostat / AC row showing current and target temperature.",
        example: "climate_card(\"bedroom.thermostat\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "room_card",
        signature: "room_card(room_id, title, entity_ids)",
        summary: "Render a room card containing the listed entity IDs.",
        example: "room_card(\"office\", \"Office\", room_entities(world, \"office\"))",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "status_badge",
        signature: "status_badge(label, entity_id)",
        summary: "Render a compact read-only sensor/contact status row.",
        example: "status_badge(\"Front Door\", \"entry.front_door\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "input_slider",
        signature: "input_slider(key, label=None)",
        summary: "Render a mutable numeric slider backed by `[inputs.<key>]` in `domusd.toml`.",
        example: "input_slider(\"grow_light_daily_hours\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "input_toggle",
        signature: "input_toggle(key, label=None)",
        summary: "Render a mutable boolean toggle backed by `[inputs.<key>]` in `domusd.toml`.",
        example: "input_toggle(\"vacation_mode\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "input_select",
        signature: "input_select(key, label=None)",
        summary: "Render a mutable option selector backed by `[inputs.<key>]` with `options` in `domusd.toml`.",
        example: "input_select(\"house_mode\")",
        is_dashboard: true,
    },
];

pub(super) const CLOCK_KEYS: &[(&str, &str)] = &[
    ("now", "Current UTC Unix timestamp in seconds (`int`)."),
    ("iso", "Current UTC timestamp in RFC 3339 format (`str`)."),
    ("year", "Current UTC year (`int`)."),
    ("month", "Current UTC month 1..12 (`int`)."),
    ("day", "Current UTC day of month 1..31 (`int`)."),
    ("hour", "Current UTC hour 0..23 (`int`)."),
    ("minute", "Current UTC minute 0..59 (`int`)."),
    ("weekday", "Day of week, 0 = Monday .. 6 = Sunday (`int`)."),
    (
        "solar_noon",
        "Nearest solar noon Unix timestamp in seconds (`int`).",
    ),
    (
        "sunrise",
        "Nearest sunrise Unix timestamp in seconds (`int | None`).",
    ),
    (
        "sunset",
        "Nearest sunset Unix timestamp in seconds (`int | None`).",
    ),
];

pub(super) const TOML_KEY_DOCS: &[(&str, &str)] = &[
    ("name", "Human-readable display name (`string`)."),
    (
        "temperature_unit",
        "Display temperature unit: `\"F\"` or `\"C\"` (default `\"C\"`).",
    ),
    (
        "git_mode",
        "Declarative config Git mode: `\"embedded\"`, `\"remote\"`, or `\"readonly\"`.",
    ),
    (
        "latitude",
        "Home latitude in decimal degrees for solar sunrise/sunset/noon calculations.",
    ),
    (
        "longitude",
        "Home longitude in decimal degrees for solar sunrise/sunset/noon calculations.",
    ),
    (
        "timezone",
        "IANA timezone name (e.g. `\"America/Los_Angeles\"`).",
    ),
    ("room", "Room ID declared under `[rooms.<id>]`."),
    (
        "tags",
        "Optional list of string tags for grouping or Starlark queries.",
    ),
    (
        "matter_expose",
        "When `true`, expose this entity over the local Matter bridge.",
    ),
    (
        "media_presets",
        "Map of friendly `content_id` names to audio stream/file URIs (e.g. `rain_sleep = \"http://.../media/rain.mp3\"`).",
    ),
    (
        "mac",
        "Device MAC address (e.g. `\"aa:bb:cc:dd:ee:ff\"`), used for Wake-on-LAN power-on on webOS TVs.",
    ),
    (
        "api_key_env",
        "Environment variable holding the base64 32-byte ESPHome Noise API encryption key (switches ESPHome to native TCP port 6053).",
    ),
    (
        "api_key_file",
        "File path holding the base64 32-byte ESPHome Noise API encryption key.",
    ),
    (
        "driver",
        "Driver name: `lifx`, `sonos`, `awair`, `zigbee2mqtt`, `esphome`, `lutron_leap`, `webos`, `tuya`, `apple_tv`, `nest_sdm`, or `smarthq`.",
    ),
    (
        "device",
        "Driver-specific external device ID (e.g. LIFX MAC, Lutron zone, Zigbee2MQTT friendly name, Sonos speaker ID).",
    ),
    (
        "actions",
        "Map of named action keys -> external driver device IDs on a `trigger_only` binding.",
    ),
    (
        "poll_interval_secs",
        "Polling interval in seconds for LAN polling drivers (minimum 10s for LIFX).",
    ),
    (
        "hosts",
        "Explicit LAN IPv4 addresses to poll directly via unicast.",
    ),
    (
        "broadcast",
        "Subnet broadcast IPv4 address for LAN discovery (default `255.255.255.255`).",
    ),
    (
        "default",
        "Default value for a mutable `[inputs.<key>]` entry.",
    ),
    ("min", "Minimum allowed numeric value for `[inputs.<key>]`."),
    ("max", "Maximum allowed numeric value for `[inputs.<key>]`."),
    ("step", "Slider increment step for `[inputs.<key>]`."),
    (
        "unit",
        "Display unit suffix (e.g. `\"h\"`, `\"°F\"`) for `[inputs.<key>]`.",
    ),
    (
        "options",
        "Allowed string values for an enum `[inputs.<key>]`.",
    ),
    ("members", "List of entity IDs belonging to this group."),
];

pub(super) const KNOWN_DRIVERS: &[(&str, &str)] = &[
    ("lifx", "Native LIFX LAN UDP bulb driver"),
    ("sonos", "Native Sonos UPnP SOAP speaker driver"),
    ("awair", "Native Awair Element Local API air-quality sensor"),
    ("zigbee2mqtt", "Zigbee2MQTT MQTT bridge driver"),
    (
        "esphome",
        "ESPHome native Noise API (TCP 6053) / local HTTP driver",
    ),
    ("lutron_leap", "Lutron Caséta LEAP TLS driver"),
    ("webos", "LG webOS TV LAN driver"),
    (
        "tuya",
        "Native local Tuya LAN driver (TCP 6668, v3.3 / v3.4 / v3.5)",
    ),
    (
        "apple_tv",
        "Native Apple TV LAN driver (Companion Link / OPACK + AirPlay 2 / tunneled MRP)",
    ),
    (
        "nest_sdm",
        "Google Smart Device Management (SDM) REST driver for Nest thermostats",
    ),
    (
        "smarthq",
        "GE Profile / SmartHQ cloud WebSocket & ERD driver for ovens and appliances",
    ),
];

pub(super) const METRIC_NAMES: &[(&str, &str)] = &[
    ("co2_ppm", "Carbon dioxide concentration (ppm)"),
    (
        "temp_c",
        "Temperature (normalized in °C, rendered in configured unit)",
    ),
    ("humidity_pct", "Relative humidity (%)"),
    ("pm25_ugm3", "Fine particulate matter PM2.5 (µg/m³)"),
    ("voc_ppb", "Volatile organic compounds (ppb)"),
    ("lux", "Ambient illuminance (lx)"),
    ("power_w", "Active electrical power (W)"),
];
