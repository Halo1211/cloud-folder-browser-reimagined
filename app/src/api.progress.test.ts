import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, listen } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openPath: vi.fn() }));

import { TauriApi } from "./api";

describe("Tauri download-progress subscription", () => {
  beforeEach(() => {
    listen.mockReset();
    listen.mockResolvedValue(() => undefined);
  });

  it("subscribes once on first use, not while constructing the API", async () => {
    const api = new TauriApi();
    expect(listen).not.toHaveBeenCalled();

    const offA = api.onDownloadProgress(() => undefined);
    const offB = api.onDownloadProgress(() => undefined);
    expect(listen).toHaveBeenCalledTimes(1);

    offA();
    offB();
    await Promise.resolve();
  });

  it("reports a failed subscription after startup and retries on next use", async () => {
    const failure = new Error("event bridge unavailable");
    listen.mockRejectedValueOnce(failure).mockResolvedValueOnce(() => undefined);
    const dispatched: unknown[] = [];
    const scope = globalThis as { window?: unknown };
    const originalWindow = scope.window;
    scope.window = {
      dispatchEvent: (event: Event) => {
        dispatched.push((event as CustomEvent<unknown>).detail);
        return true;
      },
    };
    try {
      const api = new TauriApi();
      api.onDownloadProgress(() => undefined);
      await vi.waitFor(() => expect(dispatched).toEqual([failure]));

      api.onDownloadProgress(() => undefined);
      expect(listen).toHaveBeenCalledTimes(2);
    } finally {
      scope.window = originalWindow;
    }
  });
});
