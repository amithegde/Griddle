// What the Schwab token's state means to the user.
import type { TokenStatus } from "./api.gen";
import { duration } from "./format";

export type TokenTone = "pos" | "warn" | "neg" | "muted";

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

/** In a few words, why a connected token gives no access; null while it does. */
export function accessDown(token: TokenStatus, now: number): string | null {
  if (!token.connected || (token.validUntil !== null && token.validUntil > now)) return null;
  const access = accessOver(token, now) ? "Access token expired" : "Access token rejected";
  if (renewable(token, now) !== null) return hasApp(token) ? "Renewal refused" : access;
  return token.refreshIssuedAt === null ? access : "Sign-in expired";
}

/**
 * How long Schwab access lasts: the sign-in when the host can refresh it, the
 * access token when it cannot.
 */
export function tokenSummary(token: TokenStatus | null, now: number): [string, TokenTone] {
  if (!token) return ["Token –", "muted"];
  if (!token.connected) return ["Not connected", "neg"];
  const down = accessDown(token, now);
  if (down === null) {
    const soon = token.warnAt !== null && now >= token.warnAt;
    const what = token.refreshAvailable ? "Sign-in" : "Token";
    return [`${what} ${duration((token.validUntil ?? now) - now)}`, soon || renewalFailed(token) ? "warn" : "pos"];
  }
  const signIn = renewable(token, now);
  if (signIn === null) return [down, "neg"];
  return hasApp(token)
    ? [`${down} · check app key and secret`, "neg"]
    : [`${down} · sign-in ${duration(signIn)} · add app key and secret to renew`, "neg"];
}
