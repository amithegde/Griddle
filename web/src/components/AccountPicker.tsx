import { useCallback, useEffect, useRef, useState } from "react";

import { HostError } from "../api";
import { routes, type SchwabAccounts } from "../api.gen";
import type { Desk } from "../desk";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader } from "../ui/Card";
import { Field, Select } from "../ui/Field";

const errorText = (error: unknown) =>
  error instanceof HostError ? error.message : "The local host did not respond.";

export const accountLabel = (lastFour: string, index: number): string =>
  lastFour ? `Account ending in ${lastFour}` : `Account ${index + 1}`;

export function AccountPicker({ desk, connected }: { desk: Desk; connected: boolean }) {
  const [accounts, setAccounts] = useState<SchwabAccounts | null>(null);
  const [loadError, setLoadError] = useState("");
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const revision = useRef(0);
  const load = useCallback((active: () => boolean = () => true) => {
    const request = ++revision.current;
    return desk.api.get<SchwabAccounts>(routes.SCHWAB_ACCOUNTS).then(
      (value) => { if (active() && request === revision.current) setAccounts(value); },
      (error: unknown) => { if (active() && request === revision.current) setLoadError(errorText(error)); },
    );
  }, [desk]);
  useEffect(() => {
    if (!connected) return;
    let active = true;
    void load(() => active);
    return () => { active = false; };
  }, [connected, load]);

  const invalidate = () => {
    if (desk.trade.mode === "live" && !desk.trade.positionId) {
      desk.invalidateReview("The default Schwab account may have changed. Review the order again.");
    }
  };

  const select = async (accountId: string) => {
    setSaving(true);
    setSaveError("");
    try {
      const saved = await desk.api.post<SchwabAccounts>(routes.SCHWAB_ACCOUNTS, { accountId });
      setAccounts(saved);
      invalidate();
    } catch (error: unknown) {
      setSaveError(errorText(error));
      if (!(error instanceof HostError && error.rejected)) {
        invalidate();
        setAccounts(null);
        void load();
      }
    } finally {
      setSaving(false);
    }
  };
  return <Card label="Schwab accounts">
    <CardHeader title="Schwab accounts" note={connected ? accounts?.accounts.length : undefined} />
    <div className="flex flex-col gap-2 border-t border-line p-3">
      {!connected ? <p className="text-muted">Connect to Schwab to choose a default account.</p>
        : loadError ? <>
          <Callout role="alert" tone="warn">{loadError}</Callout>
          <Button className="self-start" onClick={() => { setLoadError(""); void load(); }}>Retry</Button>
        </>
        : !accounts ? <p role="status">Loading Schwab accounts…</p>
        : accounts.accounts.length === 0 ? <p className="text-muted">Schwab returned no linked accounts.</p>
        : <>
          <div className="w-full max-w-xs">
            <Field label="Default account">
              <Select value={accounts.defaultId ?? ""} disabled={saving || accounts.locked}
                onChange={(event) => void select(event.target.value)}>
                <option value="" disabled>Select an account</option>
                {accounts.accounts.map((account, index) => <option key={account.id} value={account.id}>
                  {accountLabel(account.lastFour, index)}
                </option>)}
              </Select>
            </Field>
          </div>
          <p className="text-sm text-muted">
            {accounts.locked ? "Set by the host’s --account option."
              : accounts.automatic ? "Using the first linked account automatically. Save it to keep this account as the default."
              : "Strategies can use a different account from the default."}
          </p>
          {accounts.automatic && accounts.defaultId && !accounts.locked &&
            <Button className="self-start" disabled={saving}
              onClick={() => { if (accounts.defaultId) void select(accounts.defaultId); }}>Save as default</Button>}
          {saving && <p role="status">Saving default account…</p>}
        </>}
      {saveError && <Callout role="alert" tone="neg">{saveError}</Callout>}
    </div>
  </Card>;
}
