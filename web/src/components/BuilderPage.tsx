import { useEffect, useState } from "react";

import { HostError } from "../api";
import { routes, type TrackedPosition } from "../api.gen";
import type { Desk } from "../desk";
import { terminalPosition } from "../orders";
import { pageHref, positionHref } from "../pages";
import { Button, ButtonLink } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Builder } from "./Builder";

/**
 * The builder on what the address names: a position with its orders, or an
 * order without one. The address leads, so the navigation always reaches the
 * latter.
 */
export function BuilderPage({ desk, positionId, places }: {
  desk: Desk;
  positionId: string | null;
  places: Map<string, number>;
}) {
  const [failure, setFailure] = useState<string | null>(null);
  const attached = desk.trade.positionId === positionId;
  const held = desk.draftHeld;
  const connected = desk.health !== null;
  const waiting = !attached && !held && failure === null;
  useEffect(() => {
    if (!waiting) return;
    if (positionId === null) {
      desk.openDraft(null);
      return;
    }
    if (!connected) return;
    let active = true;
    desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then(
      (positions) => {
        if (!active) return;
        const position = positions.find((each) => each.positionId === positionId);
        if (position && terminalPosition(position)) setFailure("This position is read-only because it is closed.");
        else if (position) desk.openDraft(position);
        else setFailure("This position could not be found.");
      },
      (error: unknown) => {
        if (!active) return;
        setFailure(error instanceof HostError ? error.message : "The local host did not respond.");
      },
    );
    return () => { active = false; };
  }, [desk, positionId, waiting, connected]);

  if (attached && !held && desk.ticket.kind === "editing" && desk.position && terminalPosition(desk.position)) {
    return <Card><Empty className="flex-col gap-2">This position is read-only because it is closed.
      <ButtonLink href={positionHref(desk.position.positionId)}>View position</ButtonLink>
    </Empty></Card>;
  }
  if (attached) return <Builder desk={desk} places={places} />;
  if (held) {
    return <>
      <Callout tone="warn" role="status">
        {positionId === null
          ? "Resolve the current order before starting another one."
          : "Resolve the current order before opening this position."}
      </Callout>
      <Builder desk={desk} places={places} />
    </>;
  }
  return <Card label="Position" className="max-w-2xl">
    <CardHeader title="Open position" />
    {failure === null
      ? <Empty>{connected ? "Loading position…" : "Waiting for the local host…"}</Empty>
      : <div className="flex flex-col gap-3 px-3 pb-3">
        <Callout tone="warn" role="alert">{failure}</Callout>
        <div className="flex gap-2">
          <Button onClick={() => setFailure(null)}>Retry</Button>
          <ButtonLink href={pageHref("positions")}>All positions</ButtonLink>
          <ButtonLink variant="soft" href={pageHref("builder")}>New trade</ButtonLink>
        </div>
      </div>}
  </Card>;
}
