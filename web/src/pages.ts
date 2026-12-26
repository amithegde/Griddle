// The page is named by the URL fragment, so that reload and Back work. A login
// link's `#code=` fragment is taken by `signIn` before any page is read.
import { useSyncExternalStore } from "react";

/** In the order the navigation lists them. */
export const PAGES = {
  positions: "Positions",
  orders: "Orders",
  builder: "Builder",
  strategies: "Strategies",
  analytics: "Analytics",
  jobs: "Jobs",
  settings: "Settings",
} as const;
export type Page = keyof typeof PAGES;

export const pageHref = (page: Page): string => `#/${page}`;
export const SCHWAB_SETTINGS = "#/settings/schwab";
export const builderHref = (positionId: string): string =>
  `${pageHref("builder")}?${new URLSearchParams({ positionId })}`;
export const positionHref = (positionId: string): string =>
  `${pageHref("positions")}?${new URLSearchParams({ positionId })}`;

const fragmentPath = (): string => window.location.hash.split("?", 1)[0] ?? "";

/** The pages that can be the default one. */
export const HOME_PAGES = ["positions", "orders", "builder", "strategies", "analytics", "jobs"] as const;
export type HomePage = (typeof HOME_PAGES)[number];

const KEY = "griddle.home";
const listeners = new Set<() => void>();

const home = (): HomePage =>
  HOME_PAGES.find((page) => page === window.localStorage.getItem(KEY)) ?? "positions";

export function setHome(page: HomePage): void {
  window.localStorage.setItem(KEY, page);
  for (const listener of listeners) listener();
}

const named = (): Page | undefined =>
  fragmentPath() === SCHWAB_SETTINGS ? "settings" :
    (Object.keys(PAGES) as Page[]).find((page) => pageHref(page) === fragmentPath());

const positionFromRoute = (): string | null => {
  if (fragmentPath() !== pageHref("builder")) return null;
  const hash = window.location.hash;
  const query = hash.includes("?") ? hash.slice(hash.indexOf("?") + 1) : window.location.search;
  return new URLSearchParams(query).get("positionId") || null;
};

export function openSettings(tab: "general" | "schwab"): void {
  window.location.hash = tab === "schwab" ? SCHWAB_SETTINGS : pageHref("settings");
  for (const listener of listeners) listener();
}

/** Keep the current Builder route in sync without adding a history entry. */
export function replaceBuilderPosition(positionId: string | null): void {
  if (fragmentPath() !== pageHref("builder")) return;
  const url = new URL(window.location.href);
  url.searchParams.delete("positionId");
  url.hash = positionId ? builderHref(positionId) : pageHref("builder");
  window.history.replaceState(null, "", url);
  for (const listener of listeners) listener();
}

export const useSettingsTab = () =>
  useSyncExternalStore(subscribe, () => fragmentPath() === SCHWAB_SETTINGS ? "schwab" : "general");

/**
 * Names the default page in an address that names none, so that a later change
 * of the default, here or in another tab, does not switch the page in view.
 */
export function openHome(): void {
  if (!named()) window.history.replaceState(null, "", pageHref(home()));
}

/** The default page, for any fragment that names no page. */
const current = (): Page => named() ?? home();

function subscribe(listener: () => void): () => void {
  window.addEventListener("hashchange", listener);
  listeners.add(listener);
  return () => {
    window.removeEventListener("hashchange", listener);
    listeners.delete(listener);
  };
}

export const useHome = (): HomePage => useSyncExternalStore(subscribe, home);

export const usePage = (): Page => useSyncExternalStore(subscribe, current);
export const useBuilderPosition = () => useSyncExternalStore(subscribe, positionFromRoute);
export const usePositionFocus = () => useSyncExternalStore(subscribe, () => {
  const hash = window.location.hash;
  return fragmentPath() === pageHref("positions") && hash.includes("?")
    ? new URLSearchParams(hash.slice(hash.indexOf("?") + 1)).get("positionId") : null;
});
