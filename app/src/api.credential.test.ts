import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn().mockResolvedValue(() => undefined) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openPath: vi.fn() }));

import { TauriApi } from "./api";

describe("Tauri credential answer command", () => {
  beforeEach(() => { invoke.mockReset(); listen.mockClear(); });

  it("invokes answer_credential_request with credentials or null", async () => {
    invoke.mockResolvedValue(true);
    const api = new TauriApi();
    const credentials = { username: "share", password: "secret", remember: true };

    await api.answerCredentialRequest("request-17", credentials);
    expect(invoke).toHaveBeenCalledWith("answer_credential_request", { id: "request-17", credentials });

    await api.answerCredentialRequest("request-18", null);
    expect(invoke).toHaveBeenLastCalledWith("answer_credential_request", { id: "request-18", credentials: null });
  });

  it("subscribes to credential request cancellation events", async () => {
    const api = new TauriApi();
    const handler = vi.fn();

    await api.onCredentialRequestCancelled(handler);

    expect(listen).toHaveBeenCalledWith(
      "credential-request-cancelled",
      expect.any(Function),
    );
  });
});
