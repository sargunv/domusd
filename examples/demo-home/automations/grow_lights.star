# Deterministic solar-noon centered grow light schedule.
GROW_LIGHTS = (
    "living_room.grow_light_shelf_2",
    "living_room.grow_light_shelf_3",
)


def run(ctx):
    hours = number(ctx, "living_room.grow_light_daily_hours")
    half = duration(hours=hours / 2.0)
    noon = ctx["clock"]["solar_noon"]
    now = ctx["clock"]["now"]
    on = hours > 0 and now >= (noon - half) and now < (noon + half)
    return [
        intent(eid, power=on, reason="solar noon window") for eid in GROW_LIGHTS
    ]


automation(
    reads=["living_room.grow_light_daily_hours"],
    writes=GROW_LIGHTS,
    clock=True,
    run=run,
)
