# Bedside remote button toggles a kernel-owned 2-hour sleep rain audio lease.
def on_event(event, world, clock):
    if event.get("type") != "button_pressed":
        return []
    if event.get("entity_id") != "bedroom.sound_remote":
        return []
    if event.get("button_id") != "button_1" or event.get("press") != "short":
        return []

    if has_lease(world, "bedroom.speaker", "sleep_rain"):
        return [
            release_lease("bedroom.speaker", "sleep_rain"),
        ]

    return [
        acquire_lease(
            entity_id = "bedroom.speaker",
            owner = "sleep_rain",
            priority = "manual",
            ttl_seconds = duration(hours = 2),
            reason = "bedside button sleep rain",
            media_state = "playing",
            volume = 0.07,
            content_id = "rain_sleep",
            repeat = "one",
        ),
    ]
