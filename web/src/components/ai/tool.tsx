import {
  Activity,
  Boxes,
  ChevronRight,
  Cpu,
  FilePen,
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
import { CopyButton } from "../../ui/copy";
import { cx } from "../../ui/cx";
import { Key } from "../../ui/key";
import { Lamp } from "../../ui/lamp";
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
  list_drivers: {
    running: "Checking drivers",
    done: "Checked drivers",
    icon: Cpu,
  },
  list_discovery: {
    running: "Checking the discovery inbox",
    done: "Checked the discovery inbox",
    icon: Radar,
  },
  list_events_and_traces: {
    running: "Reading events and traces",
    done: "Read events and traces",
    icon: Activity,
  },
  list_config_files: {
    running: "Listing config files",
    done: "Listed config files",
    icon: FolderTree,
  },
  read_config_file: {
    running: "Reading a config file",
    done: "Read a config file",
    icon: FileText,
  },
  write_config_file: {
    running: "Writing a config file",
    done: "Wrote a config file",
    icon: FilePen,
  },
  acquire_lease: {
    running: "Overriding a device",
    done: "Overrode a device",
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

/** A one-line gist of a call's arguments, e.g. `light.desk` or `path=…`. */
function argumentGist(args: Record<string, unknown>): string {
  const entries = Object.entries(args).filter(
    ([, value]) => value !== null && value !== undefined && value !== "",
  );
  const show = (value: unknown) =>
    typeof value === "string" ? value : JSON.stringify(value);
  const text =
    entries.length === 1
      ? show(entries[0]?.[1])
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
  { label: string; lamp: "lit" | "ok" | "fault" }
> = {
  running: { label: "Running", lamp: "lit" },
  ok: { label: "Done", lamp: "ok" },
  error: { label: "Error", lamp: "fault" },
};

export function ToolStatusBadge({ status }: { status: ActiveToolStatus }) {
  const { label, lamp } = STATUS[status];
  return (
    <span
      className={cx(
        "well inline-flex h-5 shrink-0 items-center gap-1.5 rounded-full px-2 text-[11px] font-semibold tracking-wide uppercase",
        status === "error" ? "text-fault" : "text-ink-2",
      )}
    >
      <Lamp tone={lamp} size="sm" pulse={status === "running"} />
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
      <header className="flex min-h-8 items-center justify-between gap-2">
        <h4 className="text-[11px] font-semibold tracking-wider text-ink-3 uppercase">
          {title}
        </h4>
        {copy && <CopyButton text={text} />}
      </header>
      <pre
        className={cx(
          "max-h-96 overflow-auto rounded-[8px] bg-cap/60 p-2.5 font-mono text-xs leading-relaxed break-words whitespace-pre-wrap",
          tone === "fault" ? "text-fault" : "text-ink-2",
        )}
      >
        <code>{shown}</code>
      </pre>
      {long && (
        <Key
          tone="quiet"
          size="sm"
          className="justify-self-start"
          onClick={() => setFull((value) => !value)}
        >
          {full ? "Show less" : `Show all ${lines.length} lines`}
        </Key>
      )}
    </section>
  );
}

/**
 * One tool call: what it did, whether it worked, and, on demand, its exact
 * arguments and result.
 */
export function Tool({ call }: { call: ToolCallView }) {
  const info = toolInfo(call.tool);
  const Icon = info.icon;
  const running = call.status === "running";
  const gist = argumentGist(call.arguments);
  return (
    <Collapsible.Root className="group/tool">
      <Collapsible.Trigger className="flex min-h-10 w-full items-center gap-2.5 px-3 py-2 text-left text-sm hover:bg-cap/40 group-data-[state=open]/tool:bg-cap/40">
        <ChevronRight className="size-3.5 shrink-0 text-ink-3 transition-transform group-data-[state=open]/tool:rotate-90" />
        <Icon
          className={cx(
            "size-4 shrink-0",
            call.status === "error" ? "text-fault" : "text-ink-2",
          )}
          strokeWidth={1.75}
        />
        <span className="shrink-0 font-medium text-ink">
          {running ? <Shimmer>{info.running}</Shimmer> : info.done}
        </span>
        <span
          className="min-w-0 flex-1 truncate font-mono text-xs text-ink-3"
          title={call.tool}
        >
          {gist}
        </span>
        <ToolStatusBadge status={call.status} />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <div className="grid gap-3 border-t border-rule/60 px-3 pt-2 pb-3 pl-9">
          <p className="font-mono text-xs text-ink-3">{call.tool}</p>
          <ToolSection
            title="Arguments"
            text={JSON.stringify(call.arguments, null, 2)}
          />
          {call.result === null ? (
            <p className="text-sm text-ink-3">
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
      className="group/tools well overflow-hidden rounded-[12px]"
    >
      <Collapsible.Trigger className="flex min-h-9 w-full items-center gap-2 px-3 py-1.5 text-left text-xs font-medium text-ink-2 hover:text-ink">
        <Wrench className="size-3.5 shrink-0 text-ink-3" />
        <span className="min-w-0 truncate">
          {working ? (
            <Shimmer>{groupSummary(calls, live)}…</Shimmer>
          ) : (
            groupSummary(calls, live)
          )}
        </span>
        {failed > 0 && (
          <span className="shrink-0 text-fault">· {failed} failed</span>
        )}
        <span aria-hidden className="ml-auto flex shrink-0 items-center gap-1">
          {calls.slice(-12).map((call) => (
            <Lamp
              key={call.id}
              tone={STATUS[call.status].lamp}
              size="sm"
              pulse={call.status === "running"}
            />
          ))}
        </span>
        <ChevronRight className="size-3.5 shrink-0 text-ink-3 transition-transform group-data-[state=open]/tools:rotate-90" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <ol className="divide-y divide-rule/60 border-t border-rule/60">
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
