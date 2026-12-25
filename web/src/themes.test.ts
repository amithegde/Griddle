import { describe, expect, it } from "vitest";

import { THEMES } from "./theme";
import css from "./themes.css?raw";

type Tokens = Record<string, string>;

const themes = new Map<string, Tokens>(
  [...css.matchAll(/\[data-theme="(\w+)"\]\s*\{([^}]*)\}/g)].map(([, name, body]) => [
    name!,
    Object.fromEntries([...body!.matchAll(/--([\w-]+):\s*([^;]+);/g)].map(([, key, value]) => [key, value])),
  ]),
);

function luminance(hex: string): number {
  const [r = 0, g = 0, b = 0] = [1, 3, 5].map((at) => {
    const channel = Number.parseInt(hex.slice(at, at + 2), 16) / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [low = 0, high = 0] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

/** Text of each color must be readable on each of these. */
const TEXT: [inks: string[], grounds: string[]][] = [
  [["ink", "secondary", "muted"], ["canvas", "surface", "raised", "hover"]],
  [["ink", "accent"], ["selected"]],
  [["pos", "neg", "warn", "info", "accent"], ["canvas", "surface", "raised"]],
  [["expiry-1", "expiry-2", "expiry-3", "expiry-4"], ["surface"]],
  [["on-primary"], ["primary", "primary-hover"]],
  [["on-chip"], ["call", "put"]],
  [["on-expiry"], ["expiry-1", "expiry-2", "expiry-3", "expiry-4"]],
  [["sidebar-ink", "sidebar-muted"], ["sidebar", "sidebar-active"]],
];

describe("themes", () => {
  it("are all registered and set the same tokens as hex colors", () => {
    expect([...themes.keys()]).toEqual(Object.keys(THEMES));
    const [first] = themes.values();
    for (const tokens of themes.values()) {
      expect(Object.keys(tokens)).toEqual(Object.keys(first!));
      for (const value of Object.values(tokens)) expect(value).toMatch(/^#[0-9a-f]{6}$/);
    }
  });

  it.each([...themes])("%s has readable text and visible marks", (_, tokens) => {
    const low: string[] = [];
    const need = (ink: string, ground: string, least: number) => {
      const ratio = contrast(tokens[ink]!, tokens[ground]!);
      if (!(ratio >= least)) low.push(`${ink} on ${ground}: ${ratio.toFixed(2)} < ${least}`);
    };
    for (const [inks, grounds] of TEXT) {
      for (const ink of inks) for (const ground of grounds) need(ink, ground, 4.5);
    }
    for (const mark of ["call", "put"]) need(mark, "surface", 3);
    for (const mark of ["beacon-pos", "beacon-neg"]) need(mark, "sidebar", 3);
    expect(low).toEqual([]);
  });
});

describe("color literals", () => {
  it("appear only in themes.css", () => {
    const sources = import.meta.glob(["./**/*.{ts,tsx,css}", "!./themes.css", "!./**/*.test.*"], {
      query: "?raw",
      import: "default",
      eager: true,
    }) as Record<string, string>;
    const found = Object.entries(sources).flatMap(([path, text]) =>
      [...text.matchAll(/#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch)\(/gi)].map(
        ([literal]) => `${path}: ${literal}`,
      ),
    );
    expect(found).toEqual([]);
  });
});
