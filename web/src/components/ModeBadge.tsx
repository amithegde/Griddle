export function ModeBadge({ live }: { live: boolean | null }) {
  if (live === null) return <span className="badge muted">ORDER MODE –</span>;
  return live ? (
    <span className="badge live">LIVE</span>
  ) : (
    <span className="badge info">DRY RUN</span>
  );
}
