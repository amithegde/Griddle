import { describe, expect, it, vi } from "vitest";

import { forgetSession, HostError, HttpApi, signIn } from "./api";
import { routes } from "./api.gen";
import { MemoryStorage } from "./testing";

const reply = (status: number, body: unknown) => () =>
  Promise.resolve(new Response(JSON.stringify(body), { status }));

describe("sign in", () => {
  it("removes the code from the address before exchanging it", async () => {
    const storage = new MemoryStorage();
    const replaced: unknown[] = [];
    const send = vi.fn(() => {
      expect(replaced).toEqual(["/"]);
      return reply(200, { sessionToken: "session-1" })();
    });
    const session = await signIn(
      { hash: "#code=abc", pathname: "/" },
      { replaceState: (_data, _unused, url) => replaced.push(url) },
      storage,
      send,
    );
    expect(session).toBe("session-1");
    expect(storage.getItem("griddle.session")).toBe("session-1");
    expect(storage.dump()).not.toContain("abc");
  });

  it("leaves a page's fragment in the address", async () => {
    const storage = new MemoryStorage();
    storage.setItem("griddle.session", "stored");
    const replaceState = vi.fn();
    const send = vi.fn();
    const session = await signIn(
      { hash: "#/positions", pathname: "/" },
      { replaceState },
      storage,
      send,
    );
    expect(session).toBe("stored");
    expect(replaceState).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
  });

  it("has no session when the code is refused and none is stored", async () => {
    const session = await signIn(
      { hash: "#code=used", pathname: "/" },
      { replaceState: () => {} },
      new MemoryStorage(),
      reply(401, { code: "unauthorized", message: "no" }),
    );
    expect(session).toBeNull();
  });
});

describe("host requests", () => {
  it("sends the session as a bearer token and ends it on 401", async () => {
    let authorization = "";
    const ended = vi.fn();
    const api = new HttpApi("session-1", ended, (_input, init) => {
      authorization = new Headers(init?.headers).get("authorization") ?? "";
      return reply(401, { code: "unauthorized", message: "Sign in again." })();
    });
    await expect(api.get("/v1/health")).rejects.toThrow("Sign in again.");
    expect(authorization).toBe("Bearer session-1");
    expect(ended).toHaveBeenCalledOnce();
  });

  it("lets an old tab's rejection leave a newer tab's session stored", () => {
    const storage = new MemoryStorage();
    storage.setItem("griddle.session", "newer");
    forgetSession(storage, "older");
    expect(storage.getItem("griddle.session")).toBe("newer");
    forgetSession(storage, "newer");
    expect(storage.getItem("griddle.session")).toBeNull();
  });

  it("waits as long for a batch as eight orders can take", async () => {
    const timeout = vi.spyOn(AbortSignal, "timeout");
    const api = new HttpApi("s", () => {}, reply(200, {}));
    for (const route of [routes.BATCH_PREVIEW, routes.BATCH_SUBMIT, routes.ORDER_SUBMIT]) {
      await api.post(route, {});
    }
    expect(timeout.mock.calls).toEqual([[180_000], [180_000], [15_000]]);
    timeout.mockRestore();
  });

  it("does not count a failed transport as a refusal", async () => {
    const api = new HttpApi("s", () => {}, () => Promise.reject(new TypeError("offline")));
    const error = await api.post("/v1/trades/submit", {}).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(HostError);
    expect((error as HostError).rejected).toBe(false);
  });
});
