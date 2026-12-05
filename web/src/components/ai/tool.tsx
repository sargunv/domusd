import {
  Activity,
  Boxes,
  ChevronRight,
  Cpu,
  FilePen,
  FileSearch,
  FileText,
  FolderTree,
  Hand,
  History,
  Radar,
  ScanSearch,
  Wrench,
  type LucideIcon,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import { useState } from "react";

import type { ActiveToolStatus } from "../../lib/api";
import { Button } from "../../ui/button";
import { CopyButton } from "../../ui/copy";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/dot";
import { useAutoDisclosure } from "./disclosure";
import { Shimmer } from "./shimmer";

/** A tool call as the thread shows it, live or from history. */
export type ToolCallView = {
  id: string;
  tool: string;
  arguments: Record<string, unknown>;
  status: ActiveToolStatus;
  result: string | null;
};

type ToolInfo = { running: string; done: string; icon: LucideIcon };

const TOOLS: Record<string, ToolInfo> = {
  query_entities: {
    running: "Querying devices",
    done: "Queried devices",
    icon: Boxes,
  },
  list_entities: {
    running: "Listing devices",
    done: "Listed devices",
    icon: Boxes,
  },
  explain_entity: {
    running: "Explaining a device",
    done: "Explained a device",
    icon: ScanSearch,
  },
  list_automations: {
    running: "Listing automations",
    done: "Listed automations",
    icon: Cpu,
  },
  list_drivers: {
    running: "Checking drivers",
    done: "Checked drivers",
    icon: Cpu,
  },
  query_discovery: {
    running: "Searching discovery inbox",
    done: "Searched discovery inbox",
    icon: Radar,
  },
  list_discovery: {
    running: "Checking the discovery inbox",
    done: "Checked the discovery inbox",
    icon: Radar,
  },
  query_events: {
    running: "Reading events and traces",
    done: "Read events and traces",
    icon: Activity,
  },
  list_events_and_traces: {
    running: "Reading events and traces",
    done: "Read events and traces",
    icon: Activity,
  },
  list_files: {
    running: "Listing config files",
    done: "Listed config files",
    icon: FolderTree,
  },
  list_config_files: {
    running: "Listing config files",
    done: "Listed config files",
    icon: FolderTree,
  },
  read_file: {
    running: "Reading config file",
    done: "Read config file",
    icon: FileText,
  },
  read_config_file: {
    running: "Reading a config file",
    done: "Read a config file",
    icon: FileText,
  },
  grep_files: {
    running: "Searching config files",
    done: "Searched config files",
    icon: FileSearch,
  },
  edit_file: {
    running: "Editing config file",
    done: "Edited config file",
    icon: FilePen,
  },
  write_file: {
    running: "Writing config file",
    done: "Wrote config file",
    icon: FilePen,
  },
  write_config_file: {
    running: "Writing a config file",
    done: "Wrote a config file",
    icon: FilePen,
  },
  control_device: {
    running: "Controlling a device",
    done: "Controlled a device",
    icon: Hand,
  },
  acquire_lease: {
    running: "Controlling a device",
    done: "Controlled a device",
    icon: Hand,
  },
  rollback_config: {
    running: "Rolling back config",
    done: "Rolled back config",
    icon: History,
  },
};

function toolInfo(tool: string): ToolInfo {
  const known = TOOLS[tool];
  if (known !== undefined) {
    return known;
  }
  const words = tool.replaceAll(/[_-]+/g, " ").trim();
  const label = words.charAt(0).toUpperCase() + words.slice(1);
  return { running: label, done: label, icon: Wrench };
}

/**
 * A one-line gist of a call's arguments, e.g. `light.desk`, `limit=50` or
 * `path=…  limit=5`. A lone string shows bare; a lone number or flag keeps its
 * name, since `50` alone says nothing.
 */
const HIDDEN_GIST_KEYS = new Set(["old_text", "new_text", "content"]);

export function argumentGist(args: Record<string, unknown>): string {
  const entries = Object.entries(args).filter(
    ([key, value]) =>
      !HIDDEN_GIST_KEYS.has(key) &&
      value !== null &&
      value !== undefined &&
      value !== "",
  );
  const show = (value: unknown) =>
    typeof value === "string" ? value : JSON.stringify(value);
  const only = entries.length === 1 ? entries[0] : undefined;
  const text =
    only !== undefined && typeof only[1] === "string"
      ? only[1]
      : entries.map(([key, value]) => `${key}=${show(value)}`).join("  ");
  return text.length > 80 ? `${text.slice(0, 79)}…` : text;
}

/** Pretty-prints JSON results; leaves anything else as it came. */
function formatResult(result: string): string {
  const trimmed = result.trim();
  if (!trimmed.startsWith("{") && !trimmed.startsWith("[")) {
    return result;
  }
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return JSON.stringify(parsed, null, 2);
  } catch {
    return result;
  }
}

const STATUS: Record<
  ActiveToolStatus,
  { label: string; dot: "accent" | "ok" | "fault" }
> = {
  running: { label: "Running", dot: "accent" },
  ok: { label: "Done", dot: "ok" },
  error: { label: "Failed", dot: "fault" },
};

export function ToolStatusBadge({ status }: { status: ActiveToolStatus }) {
  const { label, dot } = STATUS[status];
  return (
    <span
      className={cx(
        "inline-flex shrink-0 items-center gap-1.5 text-[11.5px] font-medium",
        status === "error" ? "text-fault" : "text-ink-3",
      )}
    >
      <Dot tone={dot} size="sm" pulse={status === "running"} />
      {label}
    </span>
  );
}

const PREVIEW_LINES = 14;

function ToolSection({
  title,
  text,
  tone = "normal",
  copy = false,
}: {
  title: string;
  text: string;
  tone?: "normal" | "fault";
  copy?: boolean;
}) {
  const [full, setFull] = useState(false);
  const lines = text.split("\n");
  const long = lines.length > PREVIEW_LINES;
  const shown =
    full || !long ? text : `${lines.slice(0, PREVIEW_LINES).join("\n")}\n…`;
  return (
    <section className="grid min-w-0 gap-1.5">
      <header className="flex min-h-7 items-center justify-between gap-2">
        <h4 className="text-[12px] font-medium text-ink-3">{title}</h4>
        {copy && <CopyButton text={text} />}
      </header>
      <pre
        className={cx(
          "max-h-96 overflow-auto rounded-[4px] bg-bg p-2.5 font-mono text-[12px] leading-relaxed break-words whitespace-pre-wrap",
          tone === "fault" ? "text-fault" : "text-ink-2",
        )}
      >
        <code>{shown}</code>
      </pre>
      {long && (
        <Button
          variant="ghost"
          size="xs"
          className="justify-self-start"
          onClick={() => setFull((value) => !value)}
        >
          {full ? "Show less" : `Show all ${lines.length} lines`}
        </Button>
      )}
    </section>
  );
}

/**
 * One tool call: what it did, whether it worked, and, on demand, its exact
 * arguments and result.
 */
export function Tool({
  call,
  standalone = false,
}: {
  call: ToolCallView;
  /** Drawn on its own rather than inside a {@link ToolGroup}. */
  standalone?: boolean;
}) {
  const info = toolInfo(call.tool);
  const Icon = info.icon;
  const running = call.status === "running";
  const gist = argumentGist(call.arguments);
  return (
    <Collapsible.Root
      className={cx(
        "group/tool",
        standalone &&
          "overflow-hidden rounded-[6px] border border-line bg-surface",
      )}
    >
      <Collapsible.Trigger className="flex min-h-9 w-full items-center gap-2.5 px-3 py-1.5 text-left text-[13px] hover:bg-subtle group-data-[state=open]/tool:bg-subtle pointer-coarse:min-h-11">
        <ChevronRight className="size-3 shrink-0 text-ink-3 transition-transform group-data-[state=open]/tool:rotate-90 motion-reduce:transition-none" />
        <Icon
          className={cx(
            "size-3.5 shrink-0",
            call.status === "error" ? "text-fault" : "text-ink-3",
          )}
          strokeWidth={1.75}
        />
        <span className="shrink-0 font-medium text-ink">
          {running ? <Shimmer>{info.running}</Shimmer> : info.done}
        </span>
        <span
          className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-ink-3"
          title={call.tool}
        >
          {gist}
        </span>
        <ToolStatusBadge status={call.status} />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <div className="grid gap-2.5 border-t border-line px-3 pt-2 pb-3 pl-8">
          <p className="font-mono text-[11.5px] text-ink-3">{call.tool}</p>
          <ToolSection
            title="Arguments"
            text={JSON.stringify(call.arguments, null, 2)}
          />
          {call.result === null ? (
            <p className="text-[12.5px] text-ink-3">
              {running ? "Waiting for the result…" : "No result recorded."}
            </p>
          ) : (
            <ToolSection
              title={call.status === "error" ? "Error" : "Result"}
              text={formatResult(call.result)}
              tone={call.status === "error" ? "fault" : "normal"}
              copy
            />
          )}
        </div>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

/** Settled groups longer than this fold into a single summary line. */
const FOLD_AFTER = 3;

function groupSummary(calls: ToolCallView[], live: boolean): string {
  const running = calls.find((call) => call.status === "running");
  if (live && running !== undefined) {
    return toolInfo(running.tool).running;
  }
  return calls.length === 1 ? "Used 1 tool" : `Used ${calls.length} tools`;
}

/**
 * A run's tool calls as one compact list. While the run is live every call
 * is listed as it happens; once settled, long chains fold into a summary.
 */
export function ToolGroup({
  calls,
  live = false,
}: {
  calls: ToolCallView[];
  live?: boolean;
}) {
  const foldable = calls.length > FOLD_AFTER;
  const [open, setOpen] = useAutoDisclosure(live, {
    initialOpen: !foldable,
    closeWhenDone: foldable,
  });
  if (calls.length === 0) {
    return null;
  }
  const failed = calls.filter((call) => call.status === "error").length;
  const working = live && calls.some((call) => call.status === "running");
  return (
    <Collapsible.Root
      open={open}
      onOpenChange={setOpen}
      className="group/tools overflow-hidden rounded-[6px] border border-line bg-surface"
    >
      <Collapsible.Trigger className="flex min-h-8 w-full items-center gap-2 px-3 py-1 text-left text-[12.5px] font-medium text-ink-2 hover:bg-subtle hover:text-ink pointer-coarse:min-h-11">
        <Wrench className="size-3 shrink-0 text-ink-3" />
        <span className="min-w-0 truncate">
          {working ? (
            <Shimmer>{groupSummary(calls, live)}…</Shimmer>
          ) : (
            groupSummary(calls, live)
          )}
        </span>
        {failed > 0 && (
          <span className="shrink-0 text-fault">{failed} failed</span>
        )}
        <span className="ml-auto" />
        <span
          aria-hidden
          className="flex shrink-0 items-center gap-1 group-data-[state=open]/tools:hidden"
        >
          {calls.slice(-12).map((call) => (
            <Dot
              key={call.id}
              tone={STATUS[call.status].dot}
              size="sm"
              pulse={call.status === "running"}
            />
          ))}
        </span>
        <ChevronRight className="size-3 shrink-0 text-ink-3 transition-transform group-data-[state=open]/tools:rotate-90 motion-reduce:transition-none" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <ol className="divide-y divide-line border-t border-line">
          {calls.map((call) => (
            <li key={call.id}>
              <Tool call={call} />
            </li>
          ))}
        </ol>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}
