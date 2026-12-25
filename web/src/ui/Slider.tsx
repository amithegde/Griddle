import type { CSSProperties, InputHTMLAttributes, ReactNode } from "react";

/** A range input with its filled part painted, under its name and value. */
export function Slider({
  head,
  ...rest
}: InputHTMLAttributes<HTMLInputElement> & {
  "aria-label": string;
  min: number;
  max: number;
  value: number;
  head: ReactNode;
}) {
  const { min, max, value } = rest;
  const fill = Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100));
  return (
    <div className="min-w-0">
      <div className="flex h-5 items-center justify-between gap-2 text-sm whitespace-nowrap text-muted">
        {head}
      </div>
      <input
        {...rest}
        type="range"
        className="slider"
        style={{ "--fill": `${fill}%` } as CSSProperties}
      />
    </div>
  );
}
