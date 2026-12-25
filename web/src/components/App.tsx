import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";

import type { Desk, Tab } from "../desk";
import { ExpiryStrip } from "./ExpiryStrip";
import { Chain } from "./Chain";
import { Dialog } from "./Dialog";
import { Header } from "./Header";
import { Payoff } from "./Payoff";
import { Portfolio } from "./Portfolio";
import { Ruler } from "./Ruler";
import { SidePanel } from "./SidePanel";
import { Stats } from "./Stats";
import { StatusBar } from "./StatusBar";
import { TokenModal } from "./TokenModal";

const TABS: Record<string, Tab> = { "1": "positions", "2": "groups", "3": "open", "4": "history" };

export function App({ desk }: { desk: Desk }) {
  useSyncExternalStore(desk.subscribe, desk.getVersion);
  const [account, setAccount] = useState(false);
  const symbol = useRef<HTMLInputElement>(null);
  const closeAccount = useCallback(() => setAccount(false), []);

  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (account) setAccount(false);
        else if (desk.confirmation) desk.dismissConfirmation();
        else desk.invalidateReview("Review closed.");
        return;
      }
      if (account || desk.confirmation || event.altKey) return;
      if (event.ctrlKey || event.metaKey) {
        const tab = TABS[event.key];
        if (tab) desk.setTab(tab);
        else if (event.key.toLowerCase() === "j") desk.togglePanel();
        else return;
      } else if (isTyping(event.target)) {
        return;
      } else if (event.key === "/") {
        symbol.current?.focus();
      } else if (event.key.toLowerCase() === "c") {
        desk.setView(desk.view === "chain" ? "ruler" : "chain");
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
  }, [desk, account]);

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (desk.ticket.kind === "sending") event.preventDefault();
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [desk]);

  return (
    <div className="workspace">
      <Header desk={desk} symbolInput={symbol} openAccount={() => setAccount(true)} />
      {desk.token && !desk.token.connected && (
        <div className="first-run" role="status">
          Not connected to Schwab. Sign in or paste your token JSON using the user icon at the top right.
        </div>
      )}
      <div className="middle">
        <section className={`builder view-${desk.view}`}>
          <ExpiryStrip desk={desk} />
          <div className="views">
            {(["ruler", "chain"] as const).map((view) => (
              <button
                key={view}
                className="button"
                aria-pressed={desk.view === view}
                onClick={() => desk.setView(view)}
              >
                {view === "ruler" ? "Ruler" : "Chain"}
              </button>
            ))}
          </div>
          {desk.view === "ruler" && <Ruler desk={desk} key={desk.marketView} />}
          <Stats desk={desk} />
          {desk.view === "chain" ? <Chain desk={desk} /> : <Payoff desk={desk} />}
        </section>
        <SidePanel desk={desk} />
      </div>
      <Portfolio desk={desk} />
      <StatusBar desk={desk} />
      {desk.notice && (
        <div className="notice" role="alert">
          <span>{desk.notice}</span>
          <button className="button" onClick={() => desk.dismissNotice()}>
            Dismiss
          </button>
        </div>
      )}
      {desk.confirmation && <Dialog desk={desk} />}
      {account && <TokenModal desk={desk} close={closeAccount} />}
    </div>
  );
}

/** Single-key shortcuts must not take text typed into a field. */
function isTyping(target: EventTarget | null): boolean {
  if (target instanceof HTMLInputElement) return target.type !== "range";
  return target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement;
}
