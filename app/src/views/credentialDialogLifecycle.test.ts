import { describe, expect, it, vi } from "vitest";
import { CredentialDialogLifecycle } from "./credentialDialogLifecycle";

describe("credential dialog lifecycle", () => {
  it("dismisses only the matching dialog when its request is canceled", () => {
    const dialogs = new CredentialDialogLifecycle();
    const first = vi.fn();
    const second = vi.fn();
    dialogs.open("request-1", () => first);
    dialogs.open("request-2", () => second);

    dialogs.cancel("request-1");

    expect(first).toHaveBeenCalledOnce();
    expect(second).not.toHaveBeenCalled();
    expect(dialogs.registeredCount()).toBe(1);
  });

  it("ignores a canceled request if cancellation arrives before its dialog", () => {
    const dialogs = new CredentialDialogLifecycle();
    const dismiss = vi.fn();

    dialogs.cancel("request-late");

    const createDialog = vi.fn(() => dismiss);
    expect(dialogs.open("request-late", createDialog)).toBe(false);
    expect(createDialog).not.toHaveBeenCalled();
    expect(dismiss).not.toHaveBeenCalled();
    expect(dialogs.registeredCount()).toBe(0);
  });
});
