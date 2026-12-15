import { describe, expect, it, vi } from "vitest";

import type { Shell } from "../context";
import type { Credentials } from "../api";
import { answerCredentialRequest, credentialProblem, openCredentialRequestDialog } from "./smallDialogs";

const domMocks = vi.hoisted(() => ({
  button: vi.fn(),
  el: vi.fn(),
  openDialog: vi.fn(),
  textInput: vi.fn(),
}));
vi.mock("../dom", () => domMocks);

describe("credential request dialog", () => {
  it("can be dismissed by broker cancellation without sending a stale answer", () => {
    const answer = vi.fn().mockResolvedValue(true);
    const shell = { api: { answerCredentialRequest: answer } } as unknown as Shell;
    const input = {
      addEventListener: vi.fn(),
      autocomplete: "",
      checked: false,
      focus: vi.fn(),
      value: "",
    };
    domMocks.textInput.mockReturnValue(input);
    let closeDialog = vi.fn();
    domMocks.el.mockImplementation((tag: string) =>
      tag === "input"
        ? { addEventListener: vi.fn(), checked: false }
        : { addEventListener: vi.fn(), textContent: "" },
    );
    domMocks.button.mockReturnValue({ addEventListener: vi.fn() });
    domMocks.openDialog.mockImplementation((_title, build, options) => {
      const body = { append: vi.fn() };
      const close = vi.fn(() => options?.onClose?.());
      closeDialog = close;
      build(body, close);
      return { body, close, dialog: {} };
    });

    const dismiss = openCredentialRequestDialog(shell, {
      id: "request-old",
      provider: "AllSync / Qloud",
      share: "old-share",
      kind: "password",
    });

    dismiss();

    expect(closeDialog).toHaveBeenCalledOnce();
    expect(answer).not.toHaveBeenCalled();
  });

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
