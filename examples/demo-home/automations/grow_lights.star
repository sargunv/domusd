# Level-triggered solar-noon centered grow light reconciler.
def reconcile(world, clock):
    hours = param(world, "grow_light_daily_hours", 5.0)
    half = duration(hours=hours / 2.0)
    noon = clock["solar_noon"]
    should_be_on = (noon - half) <= clock["now"] and clock["now"] <= (
        noon + half
    )
    return [
        intent(
            "living_room.grow_light_shelf_2",
            power=should_be_on,
            reason="solar noon window",
        ),
        intent(
            "living_room.grow_light_shelf_3",
            power=should_be_on,
            reason="solar noon window",
        ),
    ]
