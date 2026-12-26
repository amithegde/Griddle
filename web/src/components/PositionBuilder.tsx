import { useEffect, useState, type MouseEvent } from "react";

import { HostError } from "../api";
import { routes, type TrackedPosition } from "../api.gen";
import type { Desk } from "../desk";
import { pageHref, replaceBuilderPosition } from "../pages";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Builder } from "./Builder";

type LinkState = { kind: "attached" } | { kind: "confirm"; position: TrackedPosition } |
  { kind: "failed"; message: string };

/** Resolves a Builder link against the host ledger before offering an order review. */
export function PositionBuilder({ desk, positionId, places }: {
  desk: Desk;
  positionId: string;
  places: Map<string, number>;
}) {
  const [state, setState] = useState<LinkState | null>(() =>
    desk.trade.positionId === positionId ? { kind: "attached" } : null);
  const canOpen = desk.canStartPositionOrder;
  const needsPosition = state === null;
  const currentPosition = desk.trade.positionId;
  const attached = state?.kind === "attached";
  useEffect(() => {
    if (attached && currentPosition !== positionId) replaceBuilderPosition(currentPosition);
  }, [attached, currentPosition, positionId]);
  useEffect(() => {
    if (!canOpen || !needsPosition) return;
    let active = true;
    void desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then((positions) => {
      if (!active) return;
      const position = positions.find((each) => each.positionId === positionId);
      if (!position) {
        setState({ kind: "failed", message: "This position could not be found." });
      } else if (desk.legs.length > 0 || desk.ticket.kind !== "editing") {
        setState({ kind: "confirm", position });
      } else if (desk.startPositionOrder(position, null, [])) {
        setState({ kind: "attached" });
      }
    }, (error: unknown) => {
      if (active) setState({ kind: "failed", message: error instanceof HostError
        ? error.message : "The local host did not respond." });
    });
    return () => { active = false; };
  }, [canOpen, desk, needsPosition, positionId]);

  if (state?.kind === "attached") return <Builder desk={desk} places={places} />;
  if (!canOpen && (desk.ticket.kind === "sending" || desk.ticket.kind === "unknown" || desk.ticket.kind === "result")) {
    return <>
      <Callout tone="warn">Resolve the current order before opening this position.</Callout>
      <Builder desk={desk} places={places} />
    </>;
  }
  const returnUrl = new URL(window.location.href);
  returnUrl.searchParams.delete("positionId");
  returnUrl.hash = pageHref("builder");
  const returnToBuilder = (event: MouseEvent<HTMLAnchorElement>) => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    replaceBuilderPosition(null);
  };
  return <Card className="max-w-2xl">
    <CardHeader title="Position order" />
    {state?.kind === "confirm" ? <div className="space-y-3 px-3 pb-3">
      <p>Replace the current ticket and start an order for <strong>{state.position.name}</strong>?</p>
      <Button variant="primary" disabled={!canOpen} onClick={() => {
        if (desk.startPositionOrder(state.position, null, [])) setState({ kind: "attached" });
      }}>Open position ticket</Button>
    </div> : state?.kind === "failed"
      ? <div className="space-y-3 px-3 pb-3">
        <Callout tone="warn" role="alert">{state.message}</Callout>
        <Button onClick={() => setState(null)}>Retry</Button>
      </div>
      : <Empty>{canOpen ? "Loading position…" : "Waiting for the local host…"}</Empty>}
    <div className="px-3 pb-3"><a href={returnUrl.href} onClick={returnToBuilder} className="text-accent underline">Return to Builder</a></div>
  </Card>;
}
