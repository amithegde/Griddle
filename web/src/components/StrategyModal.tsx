import { useEffect, useMemo, useState, type KeyboardEvent } from "react";

import type { AnalyzeResponse, ExpirationKey } from "../api.gen";
import { keyId, sameKey, type ChainSnapshot, type Desk } from "../desk";
import {
  clockTime,
  daysBetween,
  dayName,
  easternTime,
  limitPrice,
  marketDate,
  parsePrice,
  shortDate,
  strike,
  symbolName,
  UNKNOWN,
} from "../format";
import { PLAIN } from "../measure";
import {
  CATEGORIES,
  defaultBack,
  defaultWidth,
  findStrategies,
  needsBack,
  OUTLOOKS,
  parseDeltaTarget,
  pickContracts,
  pickDeltaStrike,
  type Outlook,
  type Pick,
  type Strategy,
} from "../strategies";
import { PayoffGraph } from "../charts/PayoffGraph";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Empty } from "../ui/Card";
import { Field, Input, Select } from "../ui/Field";
import { Figures } from "../ui/Figures";
import { Icon } from "../ui/Icon";
import { Modal } from "../ui/Modal";
import { Segmented, type Option } from "../ui/Segmented";
import { cx, toneText, type Tone } from "../ui/tone";
import { summary } from "./Stats";

const DEBOUNCE_MS = 150;
const REFRESH_MS = 3_000;
/** The category name that stays over the top of the list. */
const HEADING_PX = 32;

type StrikeTarget = "price" | "delta";
const TARGETS: Option<StrikeTarget>[] = [
  { value: "price", name: "Center price" },
  { value: "delta", name: "Delta" },
];

const TONES: Record<Outlook, Tone> = {
  Bullish: "pos",
  Bearish: "neg",
  Neutral: "info",
  Volatile: "warn",
};

/** The host's analysis of `picks`, kept current; text says why there is none. */
function useEstimate(desk: Desk, picks: Pick[] | null): AnalyzeResponse | string | null {
  const id = JSON.stringify(picks);
  const [estimate, setEstimate] = useState<{ id: string; result: AnalyzeResponse | string }>();
  useEffect(() => {
    const wanted = JSON.parse(id) as Pick[] | null;
    if (!wanted) return;
    let open = true;
    const run = async () => {
      const result = await desk.estimate(wanted);
      if (!open) return;
      setEstimate({ id, result });
      timer = setTimeout(() => void run(), REFRESH_MS);
    };
    let timer = setTimeout(() => void run(), DEBOUNCE_MS);
    return () => {
      open = false;
      clearTimeout(timer);
    };
  }, [desk, id]);
  return estimate?.id === id ? estimate.result : null;
}

/** A snapshot belongs to one request, even when the user returns to an earlier expiry. */
function useDeltaSnapshot(desk: Desk, key: ExpirationKey | null, enabled: boolean) {
  const [revision, setRevision] = useState(0);
  const symbol = desk.symbol;
  const connection = desk.token?.connectionId;
  const date = marketDate(desk.now());
  const connected = desk.health?.auth.state === "authorized";
  const request = useMemo(
    () => enabled && connected && key ? { key, symbol, connection, date, revision } : null,
    [enabled, connected, key, symbol, connection, date, revision],
  );
  const [read, setRead] = useState<{ request: typeof request; result: ChainSnapshot | string }>();
  useEffect(() => {
    if (!request) return;
    let current = true;
    void desk.readChainSnapshot(request.key).then((result) => {
      if (current) setRead({ request, result });
    });
    return () => {
      current = false;
    };
  }, [desk, request]);
  const result = read?.request === request ? read.result : null;
  return { result, connected, refresh: () => setRevision((value) => value + 1) };
}

export function StrategyModal({ desk, close }: { desk: Desk; close: () => void }) {
  const [query, setQuery] = useState("");
  const [outlook, setOutlook] = useState<Outlook | null>(null);
  const [strategy, setStrategy] = useState(CATEGORIES[0]!.strategies[0]!);
  const [chosenFront, setFront] = useState(desk.activeExpiry);
  const [chosenBack, setBack] = useState<ExpirationKey | null>(null);
  // Following spot would change the strikes under the pointer.
  const [opened, setOpened] = useState(desk.spot);
  if (opened === null && desk.spot !== null) setOpened(desk.spot);
  const [typed, setCenter] = useState<string | null>(null);
  const center = typed ?? (opened === null ? "" : limitPrice(opened));
  const [chosenWidth, setWidth] = useState<string | null>(null);
  const [targetBy, setTargetBy] = useState<StrikeTarget>("price");
  const [deltaText, setDelta] = useState("30");
  const [chosenReference, setReference] = useState<number | null>(null);
  const chooseStrategy = (next: Strategy) => {
    if (next === strategy) return;
    setStrategy(next);
    setReference(null);
  };

  const keys = desk.expirations?.map((item) => item.key) ?? [];
  // A listed choice stands; one that is gone or too early falls back.
  const listed = (key: ExpirationKey | null) => keys.find((each) => sameKey(each, key)) ?? null;
  const front = listed(chosenFront) ?? keys[0] ?? null;
  const later = front ? keys.filter((key) => key.date > front.date) : [];
  const twoDates = needsBack(strategy);
  const back = !front
    ? null
    : (later.find((key) => sameKey(key, chosenBack)) ?? defaultBack(keys, front));

  const deltaMode = targetBy === "delta";
  const { result: deltaRead, connected, refresh: refreshDelta } = useDeltaSnapshot(desk, front, deltaMode);
  const snapshot = typeof deltaRead === "object" ? deltaRead : null;
  const wanted = [deltaMode ? null : front, twoDates ? back : null].filter((key) => key !== null);
  const wantedId = JSON.stringify(wanted);
  useEffect(() => desk.wantChains(JSON.parse(wantedId) as ExpirationKey[]), [desk, wantedId]);
  useEffect(() => () => desk.wantChains([]), [desk]);

  const frontRows = deltaMode ? (snapshot?.rows ?? []) : desk.chainFor(front);
  const backRows = desk.chainFor(twoDates ? back : null);
  const references = strategy.parts
    .map((part, index) => ({ part, index }))
    .filter(({ part }) => !part.back);
  const reference =
    references.find(({ index }) => index === chosenReference) ??
    references.find(({ part }) => part.offset === 0 && part.quantity < 0) ??
    references.find(({ part }) => part.offset === 0) ??
    references.find(({ part }) => part.quantity < 0) ??
    references[0]!;
  const delta = parseDeltaTarget(deltaText);
  const referenceOffset = deltaMode ? reference.part.offset : 0;
  const target = deltaMode
    ? delta === null
      ? null
      : pickDeltaStrike(strategy, frontRows, backRows, reference.part, delta, snapshot?.spot ?? opened)
    : parsePrice(center);
  const automatic = target ? defaultWidth(frontRows, target) : null;
  const spaced = strategy.parts.some((part) => part.offset !== referenceOffset);
  const width = !spaced ? 1 : chosenWidth === null ? automatic : parsePrice(chosenWidth);
  const missing = wanted.find((key) => desk.chainFor(key).length === 0);
  let problem: string | null = null;
  if (!front) problem = "No expirations are listed.";
  else if (twoDates && !back) problem = "No later expiration is listed.";
  else if (deltaMode && !connected) problem = "Connect to Schwab to load deltas.";
  else if (deltaMode && !snapshot) {
    problem = typeof deltaRead === "string" ? deltaRead : "Loading deltas…";
  }
  else if (deltaMode && frontRows.length === 0) problem = "No strikes are listed for that expiration.";
  else if (missing) {
    problem = desk.hasChain(missing)
      ? "No strikes are listed for that expiration."
      : (desk.chainError(missing) ?? "Loading strikes…");
  } else if (deltaMode && delta === null) problem = "Enter a delta from 0 to 100.";
  else if (!target) {
    problem = deltaMode ? "No matching strike has a usable delta." : "Enter a center price.";
  } else if (!width) {
    problem = chosenWidth === null ? "No listed strikes fit that target." : "Enter a strike width.";
  }
  const usable = !problem && target && width
    ? pickContracts(strategy, frontRows, backRows, target, width, referenceOffset)
    : null;
  if (!problem && !usable) {
    problem = deltaMode
      ? "No listed strikes fit. Try another delta or strike width."
      : "No listed strikes fit. Try another center or a larger width.";
  }
  const result = useEstimate(desk, usable);
  const analysis = typeof result === "string" ? null : result;

  const curve = analysis?.curves.find((each) => each.kind === "frontExpiry");
  const drawable = curve?.points.some((point) => point.profitLossCents !== null);
  const today = easternTime(desk.now()).date;
  const matching = findStrategies(query, outlook);
  /** Up and down choose from the list, also while typing in the search. */
  const step = (event: KeyboardEvent<HTMLElement>) => {
    const by = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    const from = event.target;
    // The outlook's own list uses the arrows too.
    if (by === 0 || event.nativeEvent.isComposing || from instanceof HTMLSelectElement) return;
    event.preventDefault();
    const shown = matching.flatMap((category) => category.strategies);
    const at = shown.indexOf(strategy);
    const to = at < 0 ? (by > 0 ? 0 : shown.length - 1) : at + by;
    const next = shown[to];
    if (!next) return;
    chooseStrategy(next);
    const row = event.currentTarget.querySelectorAll<HTMLElement>("[data-strategy]")[to];
    const list = row?.closest("[data-list]");
    if (row && list) {
      // Not scrollIntoView, which can move what is around the list as well.
      const box = list.getBoundingClientRect();
      const { top, bottom } = row.getBoundingClientRect();
      if (top < box.top + HEADING_PX) list.scrollTop += top - box.top - HEADING_PX;
      else if (bottom > box.bottom) list.scrollTop += bottom - box.bottom;
    }
    if (from instanceof HTMLButtonElement) row?.focus();
  };
  const adding = desk.legs.length > 0;
  const locked = !usable || !desk.health || desk.builderLocked;
  const several = desk.orders.length > 1;
  const current = several ? `order ${desk.orderNumber(desk.order)}` : "current legs";
  const refusals = {
    join: usable && adding ? desk.addRefusal(usable) : null,
    order: usable && adding ? desk.orderRefusal(usable) : null,
    replace: usable ? desk.replaceRefusal(usable) : null,
  };
  const refusal = refusals.order ?? refusals.join ?? refusals.replace;
  const described = refusal ? "add-refusal" : undefined;
  const add = (replace: boolean) => {
    if (usable && desk.addStrategy(usable, replace)) close();
  };

  const dates = (
    label: string,
    options: ExpirationKey[],
    value: ExpirationKey | null,
    choose: (key: ExpirationKey | null) => void,
  ) => (
    <Field label={label} className="grow-[2] basis-40">
      <Select
        aria-label={label}
        value={value ? keyId(value) : ""}
        onChange={(event) =>
          choose(options.find((key) => keyId(key) === event.target.value) ?? null)
        }
      >
        {options.map((key) => (
          <option key={keyId(key)} value={keyId(key)}>
            {expiryName(key, today, desk.now())}
          </option>
        ))}
      </Select>
    </Field>
  );

  return (
    <Modal
      title="Add a strategy"
      width="lg"
      onClose={close}
      footer={
        <>
          {refusal && (
            <span
              id="add-refusal"
              className="mr-auto flex items-center gap-1.5 text-sm font-medium text-warn"
            >
              <Icon name="alert" />
              {refusal}
            </span>
          )}
          <Button
            variant={adding ? "secondary" : "primary"}
            size="lg"
            disabled={locked || refusals.replace !== null}
            aria-describedby={described}
            onClick={() => add(true)}
          >
            {adding ? `Replace ${current}` : "Add to builder"}
          </Button>
          {adding && (
            <>
              <Button
                size="lg"
                disabled={locked || refusals.join !== null}
                aria-describedby={described}
                onClick={() => add(false)}
              >
                Add to {current}
              </Button>
              <Button
                variant="primary"
                size="lg"
                title="Sent with the others, as an order of its own"
                disabled={locked || refusals.order !== null}
                aria-describedby={described}
                onClick={() => usable && desk.addStrategyOrder(usable) && close()}
              >
                Add as order {desk.orders.length + 1}
              </Button>
            </>
          )}
        </>
      }
    >
      <div className="flex h-[580px] min-h-0">
        <nav
          aria-label="Strategies"
          onKeyDown={step}
          className="flex w-72 shrink-0 flex-col gap-2 border-r border-line pt-3 pl-3"
        >
          <div className="flex gap-2 pr-3">
            <Input
              type="search"
              aria-label="Find a strategy"
              placeholder="Find a strategy"
              autoFocus
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            <Select
              aria-label="Outlook"
              className="max-w-24"
              value={outlook ?? ""}
              onChange={(event) =>
                setOutlook(OUTLOOKS.find((each) => each === event.target.value) ?? null)
              }
            >
              <option value="">All</option>
              {OUTLOOKS.map((each) => (
                <option key={each}>{each}</option>
              ))}
            </Select>
          </div>
          <div data-list className="min-h-0 flex-1 overflow-y-auto pr-2 pb-3 [scrollbar-width:thin]">
            {matching.map((category) => (
              <section key={category.name} aria-label={category.name}>
                <h2 className="sticky top-0 bg-surface px-2 pt-2 pb-1 text-sm text-muted">
                  {category.name}
                </h2>
                {category.strategies.map((each) => (
                  <button
                    key={each.name}
                    data-strategy
                    aria-pressed={each === strategy}
                    onClick={() => chooseStrategy(each)}
                    className="flex h-8 w-full items-center justify-between gap-2 rounded-md px-2 text-left whitespace-nowrap hover:bg-hover focus-visible:-outline-offset-2 aria-pressed:bg-selected aria-pressed:font-semibold"
                  >
                    <span>{each.name}</span>
                    <span
                      className={cx(
                        "text-xs",
                        each === strategy ? "text-ink" : toneText[TONES[each.outlook]],
                      )}
                    >
                      {each.outlook}
                    </span>
                  </button>
                ))}
              </section>
            ))}
            {matching.length === 0 && <p className="p-2 text-muted">No strategies match.</p>}
          </div>
        </nav>
        <section
          aria-label="Strategy"
          className="flex min-w-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3"
        >
          <div className="flex flex-col gap-1">
            <h2 aria-live="polite" className="flex items-center gap-2 text-xl font-semibold">
              {strategy.name}
              <Badge tone={TONES[strategy.outlook]}>{strategy.outlook}</Badge>
            </h2>
            <p className="text-secondary">{strategy.description}</p>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Segmented label="Select strike by" options={TARGETS} value={targetBy} onChange={setTargetBy} />
            {deltaMode && front && connected && (
              <div className="flex items-center gap-2">
                {snapshot && (
                  <span className="text-xs text-muted">Chain read at {clockTime(snapshot.capturedAt)}</span>
                )}
                <Button size="xs" variant="soft" disabled={deltaRead === null} onClick={refreshDelta}>
                  Refresh deltas
                </Button>
              </div>
            )}
          </div>
          <div className="flex flex-wrap gap-3">
            {dates(twoDates ? "Near expiration" : "Expiration", keys, front, setFront)}
            {twoDates && dates("Later expiration", later, back, setBack)}
            {deltaMode ? (
              <Field label="Delta target" hint="0–100. Use 30 for a 0.30 delta." className="grow basis-36">
                <Input
                  inputMode="decimal"
                  value={deltaText}
                  onChange={(event) => setDelta(event.target.value)}
                />
              </Field>
            ) : (
              <Field label="Center price" className="grow basis-28">
                <Input
                  inputMode="decimal"
                  value={center}
                  onChange={(event) => setCenter(event.target.value)}
                />
              </Field>
            )}
            {deltaMode && references.length > 1 && (
              <Field label="Match delta on" className="grow basis-40">
                <Select
                  aria-label="Match delta on"
                  value={reference.index}
                  onChange={(event) => setReference(Number(event.target.value))}
                >
                  {references.map(({ part, index }) => (
                    <option key={index} value={index}>
                      {part.quantity > 0 ? "Buy" : "Sell"} {Math.abs(part.quantity)} {part.right} · leg {index + 1}
                    </option>
                  ))}
                </Select>
              </Field>
            )}
            {spaced && (
              <Field label="Strike width" className="grow basis-28">
                <Input
                  inputMode="decimal"
                  value={chosenWidth ?? (automatic ? strike(automatic) : "")}
                  onChange={(event) => setWidth(event.target.value)}
                />
              </Field>
            )}
          </div>
          <ul aria-label="Resulting legs" className="divide-y divide-line">
            {usable?.map(({ contract, instruction, quantity }) => {
              const buy = instruction === "buyToOpen";
              return (
                <li
                  key={`${contract.symbol} ${instruction}`}
                  className="grid grid-cols-3 py-1.5"
                >
                  <span className={cx("text-left", buy ? "text-pos" : "text-neg")}>
                    {buy ? "Buy" : "Sell"} {quantity}
                  </span>
                  <span className="flex items-center justify-center gap-2">
                    <strong className="font-semibold">{strike(contract.strike)}</strong>
                    <Badge tone={contract.right}>{contract.right === "call" ? "Call" : "Put"}</Badge>
                  </span>
                  <span className="text-right text-secondary">
                    {shortDate(contract.expiration.key.date, today)}
                  </span>
                </li>
              );
            })}
          </ul>
          {problem ? (
            <Empty>{problem}</Empty>
          ) : (
            <>
              <Figures figures={summary(analysis ?? undefined)} />
              <div className="flex min-h-44 flex-1 flex-col rounded-md border border-line">
                {analysis && curve && drawable ? (
                  <PayoffGraph curve={curve} spot={desk.spot} scale={PLAIN} />
                ) : (
                  <Empty>
                    {result === null
                      ? "Loading payoff…"
                      : typeof result === "string"
                        ? result
                        : `${UNKNOWN} Payoff unavailable`}
                  </Empty>
                )}
              </div>
            </>
          )}
        </section>
      </div>
    </Modal>
  );
}

/** `Jan 15 '27 AM · SPX · 14d`. */
function expiryName({ date, root, settlement }: ExpirationKey, today: string, now: number): string {
  const year = date.slice(0, 4) === today.slice(0, 4) ? "" : ` '${date.slice(2, 4)}`;
  // Noon UTC is on the same ET date.
  const days = daysBetween(now, Date.parse(`${date}T12:00:00Z`));
  return `${dayName(date)}${year}${settlement === "am" ? " AM" : ""} · ${symbolName(root)} · ${days}d`;
}
