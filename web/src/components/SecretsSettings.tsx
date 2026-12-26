import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";

import { HostError } from "../api";
import { routes, type SaveSecretRequest, type SecretProvider, type SecretState, type SecretStatus } from "../api.gen";
import type { Desk } from "../desk";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader } from "../ui/Card";
import { Field, Input, secretInput } from "../ui/Field";
import { errorText } from "./useLedger";

const PROVIDERS: Record<SecretProvider, string> = {
  openAi: "OpenAI",
  anthropic: "Anthropic",
  xai: "xAI",
  jev: "Jev",
  alphaVantage: "Alpha Vantage",
};

const STATES: Record<SecretState, { label: string; tone: "muted" | "pos" | "warn" }> = {
  missing: { label: "Not saved", tone: "muted" },
  saved: { label: "Saved", tone: "pos" },
  unreadable: { label: "Unreadable", tone: "warn" },
};

export function SecretsSettings({ desk }: { desk: Desk }) {
  const [keys, setKeys] = useState<SecretStatus[] | null>(null);
  const [loadError, setLoadError] = useState("");
  const [edit, setEdit] = useState<{ provider: SecretProvider; mode: "save" | "remove" } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const keyInput = useRef<HTMLInputElement>(null);

  const load = useCallback((active: () => boolean = () => true) =>
    desk.api.get<SecretStatus[]>(routes.SECRETS).then(
      (data) => { if (active()) setKeys(data); },
      (failure: unknown) => { if (active()) setLoadError(errorText(failure)); },
    ), [desk]);

  useEffect(() => {
    let active = true;
    void load(() => active);
    return () => { active = false; };
  }, [load]);

  const closeEdit = () => {
    if (keyInput.current) keyInput.current.value = "";
    setEdit(null);
    setError("");
  };

  const openEdit = (provider: SecretProvider, mode: "save" | "remove") => {
    setError("");
    setEdit({ provider, mode });
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!edit || busy) return;
    const { mode, provider } = edit;
    setBusy(true);
    setError("");
    try {
      let updated: SecretStatus;
      if (mode === "save") {
        const input = keyInput.current;
        if (!input) return;
        const request: SaveSecretRequest = { provider, value: input.value };
        input.value = "";
        updated = await desk.api.post<SecretStatus>(routes.SECRETS, request);
      } else {
        const query = new URLSearchParams({ provider });
        updated = await desk.api.delete<SecretStatus>(`${routes.SECRETS}?${query}`);
      }
      setKeys((current) => current?.map((key) => key.provider === provider ? updated : key) ?? null);
      closeEdit();
    } catch (failure) {
      if (!(failure instanceof HostError && failure.rejected)) {
        closeEdit();
        setKeys(null);
        await load();
      }
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card label="API keys">
      <CardHeader title="API keys" note="Encrypted for your Windows account" />
      {error && !loadError && <Callout tone="neg" role="alert" className="mx-3 my-2">{error}</Callout>}
      {!keys && (
        <div className="flex flex-wrap items-center gap-2 px-3 py-3">
          {loadError ? <>
            <Callout tone="neg" role="alert">{loadError}</Callout>
            <Button onClick={() => { setLoadError(""); setError(""); void load(); }}>Retry</Button>
          </> : <span role="status" className="text-muted">Loading key status…</span>}
        </div>
      )}
      {keys?.map(({ provider, state }) => {
        const name = PROVIDERS[provider];
        const status = STATES[state];
        const action = state === "missing" ? "Add key" : "Replace key";
        return (
          <div key={provider} className="border-t border-line px-3 py-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="font-medium">{name}</span>
                <Badge tone={status.tone}>{status.label}</Badge>
              </div>
              {edit?.provider !== provider && (
                <div className="flex items-center gap-2">
                  <Button aria-label={`${action} for ${name}`} disabled={edit !== null}
                    onClick={() => openEdit(provider, "save")}>{action}</Button>
                  {state !== "missing" && (
                    <Button aria-label={`Remove key for ${name}`} disabled={edit !== null}
                      onClick={() => openEdit(provider, "remove")}>Remove</Button>
                  )}
                </div>
              )}
            </div>
            {edit?.provider === provider && (
              <form autoComplete="off" onSubmit={(event) => void submit(event)} className="mt-2 flex flex-col gap-2">
                <div className="flex flex-wrap items-end gap-2">
                  {edit.mode === "save" ? (
                    <Field label={`${name} API key`} className="w-full max-w-[420px]">
                      <Input ref={keyInput} {...secretInput} autoFocus required readOnly={busy} />
                    </Field>
                  ) : <p className="w-full">Remove the saved {name} API key?</p>}
                  <Button type="submit" variant={edit.mode === "save" ? "primary" : "neg"} disabled={busy}>
                    {edit.mode === "save" ? (busy ? "Saving…" : "Save key") : (busy ? "Removing…" : "Remove key")}
                  </Button>
                  <Button type="button" disabled={busy} onClick={closeEdit}>Cancel</Button>
                </div>
              </form>
            )}
          </div>
        );
      })}
    </Card>
  );
}
