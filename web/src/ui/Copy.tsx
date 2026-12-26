import { useEffect, useState } from "react";

import { IconButton } from "./Button";

/** How long it says so. */
const COPIED_MS = 1_500;

/** An identifier in small type, with a button that copies it. */
export function Copy({ name, value }: { name: string; value: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), COPIED_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <span className="inline-flex max-w-full min-w-0 items-center gap-1 align-bottom">
      <code className="truncate font-sans" title={value}>
        {value}
      </code>
      <IconButton
        type="button"
        icon={copied ? "check" : "copy"}
        label={copied ? "Copied" : `Copy ${name}`}
        className="size-5!"
        onClick={() => {
          navigator.clipboard.writeText(value).then(
            () => setCopied(true),
            () => {},
          );
        }}
      />
    </span>
  );
}
