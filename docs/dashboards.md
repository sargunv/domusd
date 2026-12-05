# Starlark Dashboards (`dashboards/*.star`)

Each `.star` file under `dashboards/` defines one Home dashboard page via a pure
`dashboard(world)` function returning `page(...)`.

## Primitives

- `page(title, sections=[...])` — Top-level page.
- `section(title, widgets, layout=None)` (or `card(title, widgets)`) — Renders a
  card panel in the responsive column grid by default (`layout="card"`). Pass
  `layout="strip"` only when you want a compact single-row bar of quick-access
  chips at the top of the page.
- `room_card(room_id, title, entity_ids)` — Convenience card panel for a room
  (often used with `room_entities(world, room_id)`).
- `scene_button(label, scene)` — Scene pill placed in the sticky Home header.
- `metric_card(entity_id, metrics, label=None)` — Live reading chip placed in
  the sticky Home header.
  - Valid metric keys: `"co2_ppm"`, `"temp_c"`, `"humidity_pct"`, `"voc_ppb"`,
    `"pm25_ugm3"`, `"power_w"`, `"energy_kwh"`, `"battery_pct"`.
  - Never pass `"value"` unless the entity is a generic `sensor` trait; for
    `air_quality` entities always use `"temp_c"`, `"humidity_pct"`, `"co2_ppm"`,
    `"voc_ppb"`, or `"pm25_ugm3"`.
- `dimmer(entity_id, label=None)` — Light row with power toggle and brightness
  slider.
- `toggle(entity_id, label=None)` — Switch row with power toggle and wattage
  readout (when energy-metered).
- `media_card(entity_id, label=None)` — Media player row with playback state,
  title, and play/pause control.
- `climate_card(entity_id, label=None)` — Climate row showing mode, current
  temperature, and target temperature.
- `status_badge(label, entity_id)` — Read-only status row (doors, windows,
  sensors).
- `input_slider(key, label=None)` — Mutable numeric slider backed by
  `[inputs.<key>]` in `domusd.toml` (with reset-to-default when overridden).
- `input_toggle(key, label=None)` — Mutable boolean toggle backed by
  `[inputs.<key>]`.
- `input_select(key, label=None)` — Mutable option selector backed by
  `[inputs.<key>]` with `options`.

## Example

```python
def dashboard(world):
    return page(
        title = "Home",
        sections = [
            section("Header", [
                scene_button("Daytime", "daytime_lights"),
                scene_button("Evening", "evening_lights"),
                metric_card("living_room.air_quality", ["co2_ppm", "temp_c", "humidity_pct"]),
            ]),
            card("Lights — Main", [
                dimmer("living_room.ceiling_lights", label = "Living Room"),
                dimmer("kitchen.ceiling_lights", label = "Kitchen"),
                dimmer("bedroom.ceiling_lights", label = "Bedroom"),
            ]),
            card("Media", [
                media_card("living_room.soundbar", label = "Soundbar"),
                media_card("bedroom.speaker", label = "Bedroom Speaker"),
            ]),
            card("Doors & Climate", [
                climate_card("bedroom.thermostat", label = "Bedroom Thermostat"),
                status_badge("Front Door", "entryway.front_door"),
            ]),
        ],
    )
```
