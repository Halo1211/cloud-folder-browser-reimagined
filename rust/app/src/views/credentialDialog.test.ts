import { describe, expect, it, vi } from "vitest";

import type { Shell } from "../context";
import type { Credentials } from "../api";
import { answerCredentialRequest } from "./smallDialogs";

describe("credential request dialog", () => {
  it("answers through answer_credential_request with the entered credentials", async () => {
    const credentials: Credentials = { username: "share-user", password: "secret", remember: true };
    const answer = vi.fn().mockResolvedValue(true);
    const shell = { api: { answerCredentialRequest: answer } } as unknown as Shell;

    await answerCredentialRequest(shell, "request-17", credentials);

    expect(answer).toHaveBeenCalledWith("request-17", credentials);
  });
});
