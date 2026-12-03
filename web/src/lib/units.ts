import { useQuery } from "@tanstack/react-query";

import type { TemperatureUnit } from "./api";
import { entitiesQuery } from "./queries";

/** The household's temperature unit, from the topology; Celsius until known. */
export function useTemperatureUnit(): TemperatureUnit {
  return (
    useQuery({
      ...entitiesQuery,
      select: (data) => data.temperature_unit,
    }).data ?? "C"
  );
}
