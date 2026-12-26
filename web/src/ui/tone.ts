// What a color says. Components take a tone, never a color.

export type Tone = "pos" | "neg" | "warn" | "info" | "accent" | "muted" | "secondary" | "call" | "put";

/** Joins class names, dropping what a condition left out. */
export const cx = (...names: (string | false | null | undefined)[]): string =>
  names.filter(Boolean).join(" ");

export const toneText: Record<Tone, string> = {
  pos: "text-pos",
  neg: "text-neg",
  warn: "text-warn",
  info: "text-info",
  accent: "text-accent",
  muted: "text-muted",
  secondary: "text-secondary",
  call: "text-call",
  put: "text-put",
};

export const toneSoft: Record<Tone, string> = {
  pos: "bg-pos/10 text-pos",
  neg: "bg-neg/10 text-neg",
  warn: "bg-warn/10 text-warn",
  info: "bg-info/10 text-info",
  accent: "bg-accent/10 text-accent",
  muted: "bg-raised text-muted",
  secondary: "bg-raised text-secondary",
  call: "bg-call text-on-chip",
  put: "bg-put text-on-chip",
};
