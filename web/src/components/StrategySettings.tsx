import { useCallback, useEffect, useState, type FormEvent } from "react";

import { HostError } from "../api";
import {
  routes,
  type SaveStrategyRequest,
  type SaveStrategyAccountRequest,
  type SchwabAccounts,
  type Strategy,
  type TrackedPosition,
} from "../api.gen";
import type { Desk } from "../desk";
import { UNKNOWN } from "../format";
import { terminalPosition } from "../orders";
import { settingsHref } from "../pages";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Field, Input, Select } from "../ui/Field";
import { Cell, Table } from "../ui/Table";
import { accountLabel } from "./AccountPicker";
import { errorText } from "./useLedger";

export function StrategySettings({ desk }: { desk: Desk }) {
  const [strategies, setStrategies] = useState<Strategy[] | null>(null);
  const [positions, setPositions] = useState<TrackedPosition[] | null>(null);
  const [accounts, setAccounts] = useState<SchwabAccounts | null>(null);
  const [accountsError, setAccountsError] = useState("");
  const connected = desk.token?.connected === true && !desk.tokenUnknown;
  const [editing, setEditing] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void desk.api.get<Strategy[]>(routes.STRATEGIES).then(
      (data) => { if (active) setStrategies(data); },
      (failure: unknown) => { if (active) setError(errorText(failure)); },
    );
    void desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then(
      (data) => { if (active) setPositions(data); },
      () => {},
    );
    return () => { active = false; };
  }, [desk]);

  const loadAccounts = useCallback((active: () => boolean = () => true) =>
    desk.api.get<SchwabAccounts>(routes.SCHWAB_ACCOUNTS).then(
      (data) => { if (active()) { setAccounts(data); setAccountsError(""); } },
      (failure: unknown) => { if (active()) setAccountsError(errorText(failure)); },
    ), [desk]);
  useEffect(() => {
    if (!connected) return;
    let active = true;
    void loadAccounts(() => active);
    return () => { active = false; };
  }, [loadAccounts, connected]);

  const save = async (request: () => Promise<Strategy>): Promise<boolean> => {
    setBusy(true);
    setError("");
    try {
      const saved = await request();
      setStrategies((old) => [
        ...(old ?? []).filter((strategy) => strategy.strategyId !== saved.strategyId), saved,
      ].sort((a, b) => a.name.localeCompare(b.name)));
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const saveName = async (event: FormEvent) => {
    event.preventDefault();
    const request: SaveStrategyRequest = { strategyId: editing, name };
    if (await save(() => desk.api.post<Strategy>(routes.STRATEGIES, request))) {
      setName("");
      setEditing(null);
    }
  };
  const mapAccount = async (strategyId: string, accountId: string | null) => {
    const request: SaveStrategyAccountRequest = {
      strategyId, account: accountId ? { kind: "linked", accountId } : { kind: "default" },
    };
    await save(async () => {
      try {
        return await desk.api.post<Strategy>(routes.STRATEGY_ACCOUNT, request);
      } catch (failure) {
        if (!(failure instanceof HostError && failure.rejected)) {
          try { setStrategies(await desk.api.get<Strategy[]>(routes.STRATEGIES)); }
          catch { setStrategies(null); }
        }
        throw failure;
      } finally {
        const trade = desk.trade;
        if (trade.mode === "live" && !trade.positionId && trade.strategyId === strategyId) {
          desk.invalidateReview("The strategy's account may have changed. Review the order again.");
        }
      }
    });
  };
  const linked = connected ? accounts?.accounts ?? [] : [];
  const defaultAccount = linked.find((account) => account.id === accounts?.defaultId);

  const nameForm = (renaming: boolean) =>
      <form onSubmit={(event) => void saveName(event)} className="flex flex-wrap items-end gap-2">
        <Field label="Strategy name">
          <Input required maxLength={120} value={name} onChange={(event) => setName(event.target.value)} />
        </Field>
        <Button variant="primary" type="submit" disabled={busy || !name.trim() || !strategies}>
          {renaming ? "Save name" : "Create strategy"}
        </Button>
        {renaming && <Button type="button" onClick={() => { setEditing(null); setName(""); }}>Cancel</Button>}
      </form>;
  return <Card label="Strategies">
      <CardHeader title="Strategies" note={strategies?.length} />
      <div className="flex flex-wrap items-end justify-between gap-x-8 gap-y-2 border-t border-line p-3">
        <p className="max-w-xl text-sm text-secondary">
          A strategy labels positions that trade the same plan. Its account applies to new Live orders and positions; existing positions keep theirs.
        </p>
        {!editing && nameForm(false)}
      </div>
      {error && <Callout role="alert" tone="warn" className="mx-3 mb-3">{error}</Callout>}
      {accountsError && connected && <Callout role="alert" tone="warn" className="mx-3 mb-3">
        <p>{accountsError}</p>
        <Button className="self-start" onClick={() => { setAccountsError(""); void loadAccounts(); }}>Retry accounts</Button>
      </Callout>}
      {!connected && <p className="px-3 pb-2 text-sm text-muted">Connect to <a href={settingsHref("schwab")} className="text-accent underline">Schwab</a> to map a linked account.</p>}
      {connected && !accounts && !accountsError && <p role="status" className="px-3 pb-2 text-sm text-muted">Loading Schwab accounts…</p>}
      {connected && accounts?.accounts.length === 0 && <p className="px-3 pb-2 text-sm text-muted">Schwab returned no linked accounts.</p>}
      {!!strategies?.length && <div className="border-t border-line"><Table label="Strategies" columns={[
        { name: "Strategy" }, { name: "Active", end: true }, { name: "Positions", end: true }, { name: "Live account" }, { name: "Edit", end: true, hidden: true },
      ]}>
        {strategies.map((strategy) => {
          const used = positions?.filter((position) => position.strategyId === strategy.strategyId);
          return <tr key={strategy.strategyId}>
            <Cell className="w-full max-w-0 min-w-40 whitespace-normal">{editing === strategy.strategyId
              ? nameForm(true) : <strong className="wrap-anywhere font-semibold">{strategy.name}</strong>}</Cell>
            <Cell end>{used?.filter((position) => !terminalPosition(position)).length ?? UNKNOWN}</Cell>
            <Cell end className="text-muted">{used?.length ?? UNKNOWN}</Cell>
            <Cell>
              <Select className="min-w-60" aria-label={`Schwab account for ${strategy.name}`}
                value={strategy.accountId ?? ""} disabled={busy || (!linked.length && !strategy.accountId)}
                onChange={(event) => void mapAccount(strategy.strategyId, event.target.value || null)}>
                <option value="">{defaultAccount?.lastFour
                  ? `Use default (ending in ${defaultAccount.lastFour})` : "Use default account"}</option>
                {strategy.accountId && !linked.some((account) => account.id === strategy.accountId) &&
                  <option value={strategy.accountId} disabled>{accounts && connected ? "Unavailable mapped account" : "Mapped account"}</option>}
                {linked.map((account, index) => <option key={account.id} value={account.id}>{accountLabel(account.lastFour, index)}</option>)}
              </Select>
            </Cell>
            <Cell end><Button variant="soft" disabled={busy} aria-expanded={editing === strategy.strategyId}
              onClick={() => { setEditing(strategy.strategyId); setName(strategy.name); }}>Rename</Button></Cell>
          </tr>;
        })}
      </Table></div>}
      {strategies?.length === 0 && <Empty>Create a strategy to label and track related positions.</Empty>}
      {strategies === null && !error && <Empty>Loading strategies…</Empty>}
      {strategies === null && error && <div className="px-3 py-2">
        <Button disabled={busy} onClick={() => {
          setBusy(true);
          void desk.api.get<Strategy[]>(routes.STRATEGIES).then(
            (data) => { setStrategies(data); setError(""); },
            (failure: unknown) => setError(errorText(failure)),
          ).finally(() => setBusy(false));
        }}>Reload strategies</Button>
      </div>}
    </Card>;
}
