# Declarative home dashboard evaluated by domusd and rendered by the React SPA.
def dashboard(world):
    return page(
        title="Home",
        sections=[
            section(
                "Quick Controls",
                [
                    scene_button("Evening Lights", "evening_lights"),
                    toggle("bathroom.towel_warmer", label="Towel Warmer"),
                    dimmer("bedroom.lamp", label="Bedroom Lamp"),
                    entity("living_room.grow_light_daily_hours"),
                ],
            ),
            section(
                "Rooms",
                [
                    room_card(rid, name, room_entities(world, rid))
                    for rid, name in world["rooms"].items()
                ],
            ),
            section(
                "Environment & Media",
                [
                    metric_card(
                        "living_room.air_quality",
                        ["co2_ppm", "temp_c", "humidity_pct"],
                        label="Living Room Air",
                    ),
                    media_card("bedroom.speaker", label="Bedroom Speaker"),
                ],
            ),
        ],
    )
