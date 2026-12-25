import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";

import type { Desk } from "../desk";
import { Expirations } from "./Expirations";
import { Chain } from "./Chain";
import { Dialog } from "./Dialog";
import { Header } from "./Header";
import { Payoff } from "./Payoff";
import { Strikes } from "./Strikes";
import { SidePanel } from "./SidePanel";
import { Stats } from "./Stats";
import { StrategyModal } from "./StrategyModal";
import { TokenModal } from "./TokenModal";

export function App({ desk }: { desk: Desk }) {
  useSyncExternalStore(desk.subscribe, desk.getVersion);
  const [account, setAccount] = useState(false);
  const [strategies, setStrategies] = useState(false);
  const symbol = useRef<HTMLInputElement>(null);
  // Each symbol's strike scroll, kept while the chain view hides the line.
  const [places] = useState(() => new Map<string, number>());
  const closeAccount = useCallback(() => setAccount(false), []);
  const closeStrategies = useCallback(() => setStrategies(false), []);

  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (account) setAccount(false);
        else if (strategies) setStrategies(false);
        else if (desk.confirmation) desk.dismissConfirmation();
        else if (desk.pickingExpiry) desk.cancelExpiryPick();
        else if (desk.ticket.kind === "review" || desk.ticket.kind === "previewing") {
          desk.invalidateReview("Review closed.");
        } else if (desk.selectedLeg !== null) desk.selectLeg(null);
        return;
      }
      if (account || strategies || desk.confirmation) return;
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
  }, [desk, account, strategies]);

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (desk.ticket.kind === "sending") event.preventDefault();
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [desk]);

  return (
    <div className="workspace">
      <Header
        desk={desk}
        symbolInput={symbol}
        openAccount={() => setAccount(true)}
        openStrategies={() => setStrategies(true)}
      />
      {desk.token && !desk.token.connected && (
        <div className="first-run" role="status">
          Not connected to Schwab. Sign in or paste your token JSON using the user icon at the top right.
        </div>
      )}
      <div className="middle">
        <main className="builder">
          <div className="market panel">
            <Expirations desk={desk} />
            {desk.view === "builder" && <Strikes desk={desk} places={places} />}
          </div>
          <Stats desk={desk} />
          {desk.view === "chain" ? <Chain desk={desk} /> : <Payoff desk={desk} />}
        </main>
        <SidePanel desk={desk} />
      </div>
      {desk.notice && (
        <div className="notice" role="alert">
          <span>{desk.notice}</span>
          <button className="button" onClick={() => desk.dismissNotice()}>
            Dismiss
          </button>
        </div>
      )}
      {desk.confirmation && <Dialog desk={desk} />}
      {strategies && <StrategyModal key={desk.symbol} desk={desk} close={closeStrategies} />}
      {account && <TokenModal desk={desk} close={closeAccount} />}
    </div>
  );
}

/** Single-key shortcuts must not take text typed into a field. */
function isTyping(target: EventTarget | null): boolean {
  if (target instanceof HTMLInputElement) return target.type !== "range";
  return target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement;
}
