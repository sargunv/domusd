import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { agentModelsQuery } from "../../lib/queries";
import { readString, writeString } from "../../lib/storage";
import { Select } from "../../ui/select";

const MODEL_KEY = "domusd:steward:model";
const EFFORT_KEY = "domusd:steward:effort";

export const AUTO_EFFORT = "auto";

const EFFORT_LABELS: Record<string, string> = {
  auto: "Auto",
  low: "Low",
  medium: "Medium",
  high: "High",
};

function effortLabel(level: string): string {
  return EFFORT_LABELS[level] ?? level.charAt(0).toUpperCase() + level.slice(1);
}

/**
 * The model and reasoning effort the steward should use, remembered in this
 * browser. `model` is null until the kernel lists its models, or when it has
 * none to offer; the kernel then uses its default. `effort` is "auto" unless
 * the person picked a level.
 */
export function useStewardModel() {
  const models = useQuery(agentModelsQuery);
  const [stored, setStored] = useState(() => readString(MODEL_KEY));
  const [effort, setEffortState] = useState(
    () => readString(EFFORT_KEY) ?? AUTO_EFFORT,
  );

  const list = models.data?.models ?? [];
  const fallback = models.data?.default_model ?? list[0] ?? null;
  const model = stored !== null && list.includes(stored) ? stored : fallback;
  const levels = [AUTO_EFFORT, ...(models.data?.effort_levels ?? [])];
  const level = levels.includes(effort) ? effort : AUTO_EFFORT;

  useEffect(() => writeString(MODEL_KEY, stored), [stored]);
  useEffect(() => writeString(EFFORT_KEY, effort), [effort]);

  return {
    model,
    models: list,
    effort: level,
    levels,
    setModel: setStored,
    setEffort: setEffortState,
    /** The effort to send: null leaves it to the model. */
    reasoningEffort: level === AUTO_EFFORT ? null : level,
  };
}

export type StewardModel = ReturnType<typeof useStewardModel>;

/** Compact model and effort selectors for the composer's footer. */
export function ModelPicker({
  value,
  disabled = false,
}: {
  value: StewardModel;
  disabled?: boolean;
}) {
  return (
    <>
      {value.model !== null && value.models.length > 0 && (
        <Select
          label="Model"
          showLabel={false}
          variant="quiet"
          value={value.model}
          onValueChange={value.setModel}
          options={value.models.map((model) => ({
            value: model,
            label: model,
          }))}
          disabled={disabled}
          className="max-w-40 sm:max-w-56"
        />
      )}
      {value.levels.length > 1 && (
        <Select
          label="Effort"
          variant="quiet"
          value={value.effort}
          onValueChange={value.setEffort}
          options={value.levels.map((level) => ({
            value: level,
            label: effortLabel(level),
          }))}
          disabled={disabled}
          className="shrink-0"
        />
      )}
    </>
  );
}
