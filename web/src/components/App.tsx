import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";

import { accessDown, tokenSummary } from "../connection";
import type { Desk } from "../desk";
import { openSettings, PAGES, replaceBuilderPosition, useBuilderPosition, usePage } from "../pages";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Page } from "../ui/Page";
import { Toast } from "../ui/Toast";
import { Builder } from "./Builder";
import { Analytics } from "./Analytics";
import { PositionBuilder } from "./PositionBuilder";
import { Dialog } from "./Dialog";
import { Jobs } from "./Jobs";
import { Settings } from "./Settings";
import { Sidebar } from "./Sidebar";
import { StrategyModal } from "./StrategyModal";
import { SymbolBar } from "./SymbolBar";
import { StrategiesPage, TradeLedger } from "./TradePages";

export function App({ desk }: { desk: Desk }) {
  useSyncExternalStore(desk.subscribe, desk.getVersion);
  const page = usePage();
  const positionId = useBuilderPosition();
  const building = page === "builder";
  const positionTicketId = desk.positionTicketId;
  const [strategies, setStrategies] = useState(false);
  const symbol = useRef<HTMLInputElement>(null);
  // Each symbol's strike scroll, kept while the chain view hides the line.
  const [places] = useState(() => new Map<string, number>());
  const openAccount = useCallback(() => openSettings("schwab"), []);
  const closeStrategies = useCallback(() => setStrategies(false), []);
  // The strategy dialog belongs to the builder and does not wait for its return.
  if (strategies && !building) setStrategies(false);

  // Navigation preserves the visible draft, including a position it was opened from.
  useEffect(() => {
    if (building && !positionId && positionTicketId) replaceBuilderPosition(positionTicketId);
  }, [building, positionId, positionTicketId]);

  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (strategies) setStrategies(false);
        else if (desk.confirmation) desk.dismissConfirmation();
        else if (!building) return;
        else if (desk.ticket.kind === "review" || desk.ticket.kind === "previewing") {
          desk.invalidateReview("Review closed.");
        } else if (desk.selectedLeg !== null) desk.selectLeg(null);
        return;
      }
      if (!building || strategies || desk.confirmation) return;
      if (event.altKey || event.ctrlKey || event.metaKey || isTyping(event.target)) return;
      if (event.key === "/") {
        symbol.current?.focus();
      } else if (event.key.toLowerCase() === "c") {
        desk.setView(desk.view === "chain" ? "builder" : "chain");
      } else if (event.key === "Delete" && desk.selectedLeg !== null) {
        desk.removeLeg(desk.selectedLeg);
      } else if (event.key === "[" || event.key === "]") {
        desk.stepExpiry(event.key === "[" ? -1 : 1);
      } else {
        return;
      }
      event.preventDefault();
    };
    window.addEventListener("keydown", keydown);
    return () => window.removeEventListener("keydown", keydown);
  }, [desk, strategies, building]);

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (desk.ticket.kind === "sending") event.preventDefault();
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [desk]);

  return (
    <>
      <div
        className="flex h-full"
        inert={strategies || desk.confirmation !== null}
      >
        <Sidebar desk={desk} page={page} openAccount={openAccount} />
        <Page
          key={page}
          title={PAGES[page]}
          toolbar={
            building && (
              <SymbolBar
                desk={desk}
                symbolInput={symbol}
                openStrategies={() => setStrategies(true)}
              />
            )
          }
          aside={
            <AccessAlert desk={desk} open={openAccount} />
          }
          banner={
            desk.token &&
            !desk.token.connected && (
              <Callout tone="warn" role="status" className="mx-gutter mb-gutter">
                <span className="flex items-center justify-between gap-3">
                  Not connected to Schwab. Sign in or import a token.
                  <Button onClick={openAccount}>Connect</Button>
                </span>
              </Callout>
            )
          }
        >
          {building ? (
            positionId
              ? <PositionBuilder key={positionId} desk={desk} positionId={positionId} places={places} />
              : <Builder desk={desk} places={places} />
          ) : page === "jobs" ? (
            <Jobs desk={desk} />
          ) : page === "settings" ? (
            <Settings desk={desk} />
          ) : page === "positions" || page === "orders" ? (
            <TradeLedger desk={desk} page={page} />
          ) : page === "strategies" ? (
            <StrategiesPage desk={desk} />
          ) : (
            <Analytics desk={desk} />
          )}
        </Page>
      </div>
      {desk.notice && (
        <Toast tone={desk.notice.tone} onDismiss={() => desk.dismissNotice()}>
          {desk.notice.text}
        </Toast>
      )}
      {desk.confirmation && <Dialog desk={desk} />}
      {strategies && <StrategyModal key={desk.symbol} desk={desk} close={closeStrategies} />}
    </>
  );
}

/** On every page while the connected token gives no access. Opens the way to fix it. */
function AccessAlert({ desk, open }: { desk: Desk; open: () => void }) {
  const token = desk.tokenUnknown ? null : desk.token;
  const down = token && accessDown(token, desk.now());
  return (
    <span role="status">
      {down && (
        <Button
          variant="alert"
          icon="alert"
          title={tokenSummary(token, desk.now())[0]}
          onClick={open}
        >
          {down}
        </Button>
      )}
    </span>
  );
}

/** Single-key shortcuts must not take text typed into a field. */
function isTyping(target: EventTarget | null): boolean {
  if (target instanceof HTMLInputElement) return target.type !== "range";
  return target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement;
}
