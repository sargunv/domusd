import { Check, Copy } from "lucide-react";
import { useEffect, useState } from "react";

import { toast } from "../lib/toast";
import { Button } from "./button";

export function CopyButton({
  text,
  label = "Copy",
  className,
}: {
  text: string;
  label?: string;
  className?: string;
}) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) {
      return;
    }
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      toast({
        tone: "fault",
        title: "Couldn't copy to the clipboard",
        body: "Select the text and copy it manually.",
      });
    }
  };

  return (
    <Button
      size="xs"
      onClick={() => void copy()}
      aria-live="polite"
      className={className}
    >
      {copied ? (
        <Check className="size-3 text-ok" />
      ) : (
        <Copy className="size-3" />
      )}
      {copied ? "Copied" : label}
    </Button>
  );
}
