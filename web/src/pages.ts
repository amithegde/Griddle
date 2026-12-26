// The page is named by the URL fragment, so that reload and Back work. A login
// link's `#code=` fragment is taken by `signIn` before any page is read.
import { useSyncExternalStore } from "react";

/** In the order the navigation lists them. */
export const PAGES = {
  positions: "Positions",
  orders: "Orders",
  builder: "Builder",
  analytics: "Analytics",
  jobs: "Jobs",
  settings: "Settings",
} as const;
export type Page = keyof typeof PAGES;

export const pageHref = (page: Page): string => `#/${page}`;
export const SETTINGS_TABS = { general: "General", schwab: "Schwab", strategies: "Strategies" } as const;
export type SettingsTab = keyof typeof SETTINGS_TABS;
export const settingsHref = (tab: SettingsTab): string => `#/settings/${tab}`;
export const builderHref = (positionId: string): string =>
  `${pageHref("builder")}?${new URLSearchParams({ positionId })}`;
export const positionHref = (positionId: string): string =>
  `${pageHref("positions")}?${new URLSearchParams({ positionId })}`;

const fragmentPath = (): string => window.location.hash.split("?", 1)[0] ?? "";

/** The pages that can be the default one. */
export const HOME_PAGES = ["positions", "orders", "builder", "strategies", "analytics", "jobs"] as const;
export type HomePage = (typeof HOME_PAGES)[number];
export const homeHref = (page: HomePage): string =>
  page === "strategies" ? settingsHref(page) : pageHref(page);
export const homeLabel = (page: HomePage): string =>
  page === "strategies" ? SETTINGS_TABS[page] : PAGES[page];

const KEY = "griddle.home";
const listeners = new Set<() => void>();

const home = (): HomePage =>
  HOME_PAGES.find((page) => page === window.localStorage.getItem(KEY)) ?? "positions";

export function setHome(page: HomePage): void {
  window.localStorage.setItem(KEY, page);
  for (const listener of listeners) listener();
}

const settingsTab = (): SettingsTab | undefined => {
  const path = fragmentPath();
  if (path === "#/settings") return "general";
  if (path === "#/strategies") return "strategies"; // Existing bookmarks.
  return (Object.keys(SETTINGS_TABS) as SettingsTab[]).find((tab) => settingsHref(tab) === path);
};

const named = (): Page | undefined =>
  settingsTab() ? "settings" :
    (Object.keys(PAGES) as Page[]).find((page) => pageHref(page) === fragmentPath());

const positionFromRoute = (): string | null => {
  if (fragmentPath() !== pageHref("builder")) return null;
  const hash = window.location.hash;
  const query = hash.includes("?") ? hash.slice(hash.indexOf("?") + 1) : window.location.search;
  return new URLSearchParams(query).get("positionId") || null;
};

export function openSettings(tab: SettingsTab): void {
  window.location.hash = settingsHref(tab);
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
  useSyncExternalStore(subscribe, () => settingsTab() ?? (!named() && home() === "strategies" ? "strategies" : "general"));

/**
 * Names the default page in an address that names none, so that a later change
 * of the default, here or in another tab, does not switch the page in view.
 */
export function openHome(): void {
  if (!named()) window.history.replaceState(null, "", homeHref(home()));
}

/** The default page, for any fragment that names no page. */
const current = (): Page => {
  const page = named() ?? home();
  return page === "strategies" ? "settings" : page;
};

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
