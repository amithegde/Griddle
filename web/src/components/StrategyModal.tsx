import { useEffect, useState } from "react";

import type { AnalyzeResponse, ExpirationKey } from "../api.gen";
import { keyId, sameKey, type Desk } from "../desk";
import {
  contractName,
  daysBetween,
  dayName,
  easternTime,
  limitPrice,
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
  pickContracts,
  type Outlook,
  type Pick,
} from "../strategies";
import { PayoffGraph } from "./PayoffGraph";
import { Figures, figures } from "./Stats";

const DEBOUNCE_MS = 150;
const REFRESH_MS = 3_000;

const TONES: Record<Outlook, string> = {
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

  const keys = desk.expirations?.map((item) => item.key) ?? [];
  // A listed choice stands; one that is gone or too early falls back.
  const listed = (key: ExpirationKey | null) => keys.find((each) => sameKey(each, key)) ?? null;
  const front = listed(chosenFront) ?? keys[0] ?? null;
  const later = front ? keys.filter((key) => key.date > front.date) : [];
  const twoDates = needsBack(strategy);
  const back = !front
    ? null
    : (later.find((key) => sameKey(key, chosenBack)) ?? defaultBack(keys, front));

  const wanted = [front, twoDates ? back : null].filter((key) => key !== null);
  const wantedId = JSON.stringify(wanted);
  useEffect(() => desk.wantChains(JSON.parse(wantedId) as ExpirationKey[]), [desk, wantedId]);
  useEffect(() => () => desk.wantChains([]), [desk]);

  const frontRows = desk.chainFor(front);
  const backRows = desk.chainFor(twoDates ? back : null);
  const target = parsePrice(center);
  const automatic = target ? defaultWidth(frontRows, target) : null;
  const spaced = strategy.parts.some((part) => part.offset !== 0);
  const width = !spaced ? 1 : chosenWidth === null ? automatic : parsePrice(chosenWidth);
  const missing = wanted.find((key) => desk.chainFor(key).length === 0);
  const usable =
    missing || (twoDates && !back) || !target || !width
      ? null
      : pickContracts(strategy, frontRows, backRows, target, width);
  const result = useEstimate(desk, usable);
  const analysis = typeof result === "string" ? null : result;

  const problem = !front
    ? "No expirations are listed."
    : twoDates && !back
      ? "No later expiration is listed."
      : missing
        ? desk.hasChain(missing)
          ? "No strikes are listed for that expiration."
          : (desk.chainError(missing) ?? "Loading strikes…")
        : !target
          ? "Enter a center price."
          : !width
            ? chosenWidth === null
              ? "No listed strikes fit that center."
              : "Enter a strike width."
            : !usable
              ? "No listed strikes fit. Try another center or a larger width."
              : null;
  const curve = analysis?.curves.find((each) => each.kind === "frontExpiry")?.points;
  const drawable = curve?.some((point) => point.profitLossCents !== null);
  const today = easternTime(desk.now()).date;
  const matching = findStrategies(query, outlook);
  const adding = desk.legs.length > 0;
  const locked = !usable || !desk.health || desk.builderLocked;
  const refusal = usable && adding ? desk.addRefusal(usable) : null;
  const add = (replace: boolean) => {
    if (usable && desk.addStrategy(usable, replace)) close();
  };

  const dates = (
    label: string,
    options: ExpirationKey[],
    value: ExpirationKey | null,
    choose: (key: ExpirationKey | null) => void,
  ) => (
    <label>
      <span className="label">{label}</span>
      <select
        className="input"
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
      </select>
    </label>
  );

  return (
    <div
      className="backdrop"
      onPointerDown={(event) => event.target === event.currentTarget && close()}
    >
      <section
        className="dialog strategy-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="strategy-title"
      >
        <header className="strategy-head">
          <h1 id="strategy-title">Add a strategy</h1>
          <button className="button" onClick={close}>
            Close
          </button>
        </header>
        <div className="strategy-body">
          <nav className="strategy-list" aria-label="Strategies">
            <div className="strategy-filter">
              <input
                className="input"
                type="search"
                aria-label="Find a strategy"
                placeholder="Find a strategy"
                autoComplete="off"
                autoFocus
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
              <select
                className="input"
                aria-label="Outlook"
                value={outlook ?? ""}
                onChange={(event) =>
                  setOutlook(OUTLOOKS.find((each) => each === event.target.value) ?? null)
                }
              >
                <option value="">All</option>
                {OUTLOOKS.map((each) => (
                  <option key={each}>{each}</option>
                ))}
              </select>
            </div>
            <div className="strategy-scroll">
              {matching.map((category) => (
                <section key={category.name} aria-label={category.name}>
                  <h2 className="label">{category.name}</h2>
                  {category.strategies.map((each) => (
                    <button
                      key={each.name}
                      className="strategy-item"
                      aria-pressed={each === strategy}
                      onClick={() => setStrategy(each)}
                    >
                      <span>{each.name}</span>
                      <span className={`small ${TONES[each.outlook]}`}>{each.outlook}</span>
                    </button>
                  ))}
                </section>
              ))}
              {matching.length === 0 && <p className="muted">No strategies match.</p>}
            </div>
          </nav>
          <div className="strategy-detail">
            <div>
              <h1>
                {strategy.name}{" "}
                <span className={`badge ${TONES[strategy.outlook]}`}>{strategy.outlook}</span>
              </h1>
              <p className="secondary">{strategy.description}</p>
            </div>
            <div className="strategy-inputs">
              {dates(twoDates ? "Near expiration" : "Expiration", keys, front, setFront)}
              {twoDates && dates("Later expiration", later, back, setBack)}
              <label>
                <span className="label">Center price</span>
                <input
                  className="input"
                  inputMode="decimal"
                  autoComplete="off"
                  value={center}
                  onChange={(event) => setCenter(event.target.value)}
                />
              </label>
              {spaced && (
                <label>
                  <span className="label">Strike width</span>
                  <input
                    className="input"
                    inputMode="decimal"
                    autoComplete="off"
                    value={chosenWidth ?? (automatic ? strike(automatic) : "")}
                    onChange={(event) => setWidth(event.target.value)}
                  />
                </label>
              )}
            </div>
            <ul className="strategy-legs">
              {usable?.map(({ contract, instruction, quantity }) => {
                const buy = instruction === "buyToOpen";
                return (
                  <li key={`${contract.symbol} ${instruction}`}>
                    <span className={buy ? "pos" : "neg"}>
                      {buy ? "Buy" : "Sell"} {quantity}
                    </span>
                    <strong>{contractName(contract)}</strong>
                    <span className="secondary">
                      {shortDate(contract.expiration.key.date, today)}
                    </span>
                  </li>
                );
              })}
            </ul>
            {problem ? (
              <p className="empty" role="status">
                {problem}
              </p>
            ) : (
              <>
                <dl className="strategy-figures">
                  <Figures
                    fields={figures(analysis ?? undefined)[0]}
                    estimated={analysis?.estimated ?? false}
                  />
                </dl>
                <div className="strategy-graph">
                  {analysis && curve && drawable ? (
                    <PayoffGraph analysis={analysis} points={curve} spot={desk.spot} scale={PLAIN} />
                  ) : (
                    <p className="empty" role="status">
                      {result === null
                        ? "Loading payoff…"
                        : typeof result === "string"
                          ? result
                          : `${UNKNOWN} Payoff unavailable`}
                    </p>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
        <footer className="actions end">
          {refusal && <span className="muted small">{refusal}</span>}
          {adding && (
            <button className="button" disabled={locked || refusal !== null} onClick={() => add(false)}>
              Add to current legs
            </button>
          )}
          <button className="button primary" disabled={locked} onClick={() => add(true)}>
            {adding ? "Replace current legs" : "Add to builder"}
          </button>
        </footer>
      </section>
    </div>
  );
}

/** `Jan 15 '27 AM · SPX · 14d`. */
function expiryName({ date, root, settlement }: ExpirationKey, today: string, now: number): string {
  const year = date.slice(0, 4) === today.slice(0, 4) ? "" : ` '${date.slice(2, 4)}`;
  // Noon UTC is on the same ET date.
  const days = daysBetween(now, Date.parse(`${date}T12:00:00Z`));
  return `${dayName(date)}${year}${settlement === "am" ? " AM" : ""} · ${symbolName(root)} · ${days}d`;
}
