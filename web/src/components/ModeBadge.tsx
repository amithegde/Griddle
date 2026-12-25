import { Badge } from "../ui/Badge";

/** Whether orders reach Schwab. LIVE is the only solid badge. */
export function ModeBadge({ live }: { live: boolean | null }) {
  if (live === null) return <Badge>ORDER MODE –</Badge>;
  return live ? <Badge solid>LIVE</Badge> : <Badge tone="info">DRY RUN</Badge>;
}
