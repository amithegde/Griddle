// The page is named by the URL fragment, so that reload and Back work. A login
// link's `#code=` fragment is taken by `signIn` before any page is read.
import { useSyncExternalStore } from "react";

/** In the order the navigation lists them. */
export const PAGES = {
  positions: "Positions",
  builder: "Builder",
  analytics: "Analytics",
  jobs: "Jobs",
} as const;
export type Page = keyof typeof PAGES;

export const pageHref = (page: Page): string => `#/${page}`;

/** The builder, for any fragment that names no other page. */
const current = (): Page =>
  (Object.keys(PAGES) as Page[]).find((page) => pageHref(page) === window.location.hash) ??
  "builder";

function subscribe(listener: () => void): () => void {
  window.addEventListener("hashchange", listener);
  return () => window.removeEventListener("hashchange", listener);
}

export const usePage = (): Page => useSyncExternalStore(subscribe, current);
