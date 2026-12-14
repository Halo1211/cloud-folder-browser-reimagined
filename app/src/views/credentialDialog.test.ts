import { describe, expect, it, vi } from "vitest";

import type { Shell } from "../context";
import type { Credentials } from "../api";
import { answerCredentialRequest, credentialProblem } from "./smallDialogs";

describe("credential request dialog", () => {
  it("answers through answer_credential_request with the entered credentials", async () => {
    const credentials: Credentials = { username: "share-user", password: "secret", remember: true };
    const answer = vi.fn().mockResolvedValue(true);
    const shell = { api: { answerCredentialRequest: answer } } as unknown as Shell;

    await answerCredentialRequest(shell, "request-17", credentials);

    expect(answer).toHaveBeenCalledWith("request-17", credentials);
  });
});

describe("credential validation", () => {
  it("requires a password for a protected link", () => {
    expect(
      credentialProblem("password", { username: "", password: "", remember: false }),
    ).toBe("Enter the share password.");
  });

  it("requires both fields for a provider login", () => {
    expect(
      credentialProblem("login", { username: " ", password: "secret", remember: false }),
    ).toBe("Enter the account email or username.");
    expect(
      credentialProblem("login", { username: "user@example.com", password: "", remember: false }),
    ).toBe("Enter the account password.");
  });

  it("accepts complete credentials", () => {
    expect(
      credentialProblem("password", { username: "", password: "secret", remember: false }),
    ).toBeNull();
    expect(
      credentialProblem("login", { username: "user", password: "secret", remember: true }),
    ).toBeNull();
  });
});
