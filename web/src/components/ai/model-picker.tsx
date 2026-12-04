import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import type { AgentAutonomy } from "../../lib/api";
import {
  agentModelsQuery,
  agentStatusQuery,
  authMeQuery,
} from "../../lib/queries";
import { readString, writeString } from "../../lib/storage";
import { Select } from "../../ui/select";

const MODEL_KEY = "domusd:steward:model";
const EFFORT_KEY = "domusd:steward:effort";
const AUTONOMY_KEY = "domusd:steward:autonomy";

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
 * The model, reasoning effort, and edit mode the steward should use,
 * remembered in this browser. Edit mode defaults to `"propose"` (review before
 * applying) and can be toggled to `"direct"` when both the kernel and the
 * user's role allow direct writes.
 */
export function useStewardModel() {
  const models = useQuery(agentModelsQuery);
  const status = useQuery(agentStatusQuery);
  const me = useQuery(authMeQuery);
  const [stored, setStored] = useState(() => readString(MODEL_KEY));
  const [effort, setEffortState] = useState(
    () => readString(EFFORT_KEY) ?? AUTO_EFFORT,
  );
  const [storedAutonomy, setStoredAutonomy] = useState<AgentAutonomy>(() =>
    readString(AUTONOMY_KEY) === "direct" ? "direct" : "propose",
  );

  const list = models.data?.models ?? [];
  const fallback = models.data?.default_model ?? list[0] ?? null;
  const model = stored !== null && list.includes(stored) ? stored : fallback;
  const levels = [AUTO_EFFORT, ...(models.data?.effort_levels ?? [])];
  const level = levels.includes(effort) ? effort : AUTO_EFFORT;
  const canDirect =
    status.data?.autonomy === "direct" && me.data?.role === "admin";
  const autonomy: AgentAutonomy = canDirect ? storedAutonomy : "propose";

  useEffect(() => writeString(MODEL_KEY, stored), [stored]);
  useEffect(() => writeString(EFFORT_KEY, effort), [effort]);
  useEffect(() => writeString(AUTONOMY_KEY, storedAutonomy), [storedAutonomy]);

  return {
    model,
    models: list,
    effort: level,
    levels,
    autonomy,
    canDirect,
    setModel: setStored,
    setEffort: setEffortState,
    setAutonomy: setStoredAutonomy,
    /** The effort to send: null leaves it to the model. */
    reasoningEffort: level === AUTO_EFFORT ? null : level,
  };
}

export type StewardModel = ReturnType<typeof useStewardModel>;

/** Compact model, effort, and edit-mode selectors for the composer's footer. */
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
          className="max-w-44 sm:max-w-60"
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
      {value.canDirect ? (
        <Select
          label="Edits"
          showLabel={false}
          variant="quiet"
          value={value.autonomy}
          onValueChange={(next) => {
            if (next === "propose" || next === "direct") {
              value.setAutonomy(next);
            }
          }}
          options={[
            { value: "propose", label: "Review edits" },
            { value: "direct", label: "Apply directly" },
          ]}
          disabled={disabled}
          className="shrink-0"
        />
      ) : (
        <span
          className="shrink-0 px-1.5 text-[12px] whitespace-nowrap text-ink-3"
          title="Config edits are proposed for review before applying"
        >
          Review edits
        </span>
      )}
    </>
  );
}
