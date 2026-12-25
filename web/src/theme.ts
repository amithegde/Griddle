// The color theme. Its tokens are in themes.css; Tailwind names them in styles.css.
import { useSyncExternalStore } from "react";

/** In the order the switcher lists them. */
export const THEMES = {
  midnight: "Midnight",
  dusk: "Dusk",
  ember: "Ember",
  lavender: "Lavender",
  blossom: "Blossom",
  seafoam: "Seafoam",
  butter: "Butter",
} as const;
export type Theme = keyof typeof THEMES;

const KEY = "griddle.theme";
const listeners = new Set<() => void>();

const known = (name: string | null | undefined): Theme | null =>
  name && Object.hasOwn(THEMES, name) ? (name as Theme) : null;

const show = (theme: Theme) => {
  document.documentElement.dataset.theme = theme;
};

/** The stored choice, else one that suits the system's light or dark setting. */
export function restoreTheme(storage: Storage): void {
  const dark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;
  show(known(storage.getItem(KEY)) ?? (dark ? "midnight" : "seafoam"));
}

export function setTheme(theme: Theme, storage: Storage = window.localStorage): void {
  show(theme);
  storage.setItem(KEY, theme);
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export const useTheme = (): Theme =>
  useSyncExternalStore(
    subscribe,
    () => known(document.documentElement.dataset.theme) ?? "midnight",
  );
