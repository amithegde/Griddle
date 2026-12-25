import type { ReactNode } from "react";

/**
 * A page: a fixed header over an area that scrolls. Inside it, `100cqh` is the
 * height in view and `@5xl:` and the like respond to the width left by the
 * navigation.
 */
export function Page({
  title,
  toolbar,
  aside,
  banner,
  children,
}: {
  title: string;
  /** Controls that scope the whole page, after its title. */
  toolbar?: ReactNode;
  /** At the header's far end, on every page. */
  aside?: ReactNode;
  /** Above the scrolling area, so it stays in view. */
  banner?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex min-w-0 flex-1 flex-col">
      <header className="flex min-h-11 shrink-0 flex-wrap items-center gap-x-3 gap-y-1 px-3 py-1.5">
        <h1 className="text-xl font-semibold">{title}</h1>
        {toolbar}
        <div className="ml-auto flex items-center gap-2">{aside}</div>
      </header>
      {banner}
      <main aria-label={title} className="min-h-0 flex-1 scrollport">
        <div className="flex min-h-full flex-col gap-gutter pb-gutter pl-gutter">{children}</div>
      </main>
    </div>
  );
}
