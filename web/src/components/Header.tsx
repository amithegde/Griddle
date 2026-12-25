import type { RefObject } from "react";

import type { FeedStatus, TokenStatus } from "../api.gen";
import type { Desk } from "../desk";
import { duration, known, price, signed, time } from "../format";
import { pageHref, PAGES, type Page } from "../pages";
import { Icon } from "./Icons";
import { ModeBadge } from "./ModeBadge";

const feeds: Record<FeedStatus, [string, string]> = {
  live: ["Live quotes", "pos"],
  delayed: ["Delayed", "warn"],
  stale: ["Stale", "warn"],
  offline: ["Offline", "neg"],
  unknown: ["Quote feed –", "muted"],
};

export const hasApp = (token: TokenStatus) =>
  token.appCredentials === "entered" || token.appCredentials === "saved";

/**
 * The sign-in time left when Schwab access is down but the 7-day sign-in is not
 * over: the app key and secret, or corrected ones, would bring it back.
 */
export function renewable(token: TokenStatus, now: number): number | null {
  const down = token.validUntil === null || token.validUntil <= now;
  if (!token.connected || !down || token.refreshExpiresAt === null) return null;
  const left = token.refreshExpiresAt - now;
  return left > 0 ? left : null;
}

/**
 * The last renewal got no usable answer or was refused, so access may not
 * outlast the current token although the sign-in is not over.
 */
export const renewalFailed = (token: TokenStatus) =>
  token.refreshAvailable &&
  (token.lastRefresh?.outcome === "failed" || token.lastRefresh?.outcome === "rejected");

const accessOver = (token: TokenStatus, now: number) =>
  token.accessExpiresAt === null || token.accessExpiresAt <= now;

/**
 * How long Schwab access lasts: the sign-in when the host can refresh it, the
 * access token when it cannot.
 */
export function tokenSummary(token: TokenStatus | null, now: number): [string, string] {
  if (!token) return ["Token –", "muted"];
  if (!token.connected) return ["Not connected", "neg"];
  if (token.validUntil !== null && token.validUntil > now) {
    const soon = token.warnAt !== null && now >= token.warnAt;
    const what = token.refreshAvailable ? "Sign-in" : "Token";
    return [`${what} ${duration(token.validUntil - now)}`, soon || renewalFailed(token) ? "warn" : "pos"];
  }
  const signIn = renewable(token, now);
  const access = accessOver(token, now) ? "Access token expired" : "Access token rejected";
  if (signIn !== null) {
    return hasApp(token)
      ? ["Renewal refused · check app key and secret", "neg"]
      : [`${access} · sign-in ${duration(signIn)} · add app key and secret to renew`, "neg"];
  }
  return [token.refreshIssuedAt === null ? access : "Sign-in expired", "neg"];
}

/** When the quotes are from, or why there are none. */
function feedDetail(desk: Desk): string {
  if (!desk.health) return desk.connectionError ?? "Connecting to the local host…";
  const at = desk.underlying?.quoteAt ?? desk.health.stream.lastQuoteAt;
  return `Quotes ${time(at)}`;
}

/** The navigation, order mode and Schwab connection, on every page. */
export function Header({
  desk,
  page,
  openAccount,
}: {
  desk: Desk;
  page: Page;
  openAccount: () => void;
}) {
  const [token, tokenTone] = tokenSummary(desk.tokenUnknown ? null : desk.token, desk.now());
  return (
    <header className="header">
      <h1>Griddle</h1>
      <nav>
        {(Object.keys(PAGES) as Page[]).map((each) => (
          <a key={each} href={pageHref(each)} aria-current={each === page ? "page" : undefined}>
            {PAGES[each]}
          </a>
        ))}
      </nav>
      <span className="spacer" />
      <ModeBadge live={desk.health?.liveOrders ?? null} />
      <button className="button account" aria-label="Schwab connection" onClick={openAccount}>
        <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
          <circle cx="8" cy="5" r="3" />
          <path d="M2 15c0-3.3 2.7-5 6-5s6 1.7 6 5z" />
        </svg>
        <span className={tokenTone}>{token}</span>
      </button>
    </header>
  );
}

/** The builder's symbol and its underlying. */
export function SymbolBar({
  desk,
  symbolInput,
  openStrategies,
}: {
  desk: Desk;
  symbolInput: RefObject<HTMLInputElement | null>;
  openStrategies: () => void;
}) {
  const [feed, feedTone] = feeds[desk.feed];
  const quote = desk.underlying;
  return (
    <div className="symbol-bar">
      <form
        onSubmit={(event) => {
          event.preventDefault();
          desk.loadSymbol();
          symbolInput.current?.blur();
        }}
      >
        <input
          ref={symbolInput}
          className="input symbol"
          aria-label="Symbol"
          autoComplete="off"
          spellCheck={false}
          value={desk.symbolInput}
          disabled={desk.builderLocked}
          onChange={(event) => desk.setSymbolInput(event.target.value)}
        />
        <button className="button" disabled={desk.builderLocked}>
          Load
        </button>
      </form>
      <span className="spot">{known(desk.spot, price)}</span>
      <span className="secondary">
        {known(quote?.change, (change) => signed(change / 10_000, 2))}{" "}
        {known(quote?.changePercent, (percent) => `${signed(percent, 2)}%`)}
      </span>
      <span className={`badge ${feedTone}`} title={feedDetail(desk)}>
        {feed}
      </span>
      <button
        className="button add-strategy"
        disabled={desk.builderLocked || !desk.health || !desk.expirations}
        onClick={openStrategies}
      >
        <Icon name="plus" /> Add strategy
      </button>
    </div>
  );
}
