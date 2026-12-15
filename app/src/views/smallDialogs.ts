// Secondary dialogs: FogLinkForm (server address + URL encryption),
// PasswordForm ("Link may be protected by password"), the
// DownloadsFinishedForm ("Close" / "Open folder"), BackupPasswordForm
// (encrypted settings backup password) and NetworkDiagnosticsForm
// (monospace report with Copy).

import { errorMessage, type Shell } from "../context";
import { button, el, openDialog, textInput } from "../dom";
import type { Credentials, CredentialPrompt } from "../api";

const DEFAULT_FOGLINK_SERVER = "https://foglink.onrender.com/";

/**
 * FogLinkForm.encrypt_button_Click only encrypts an absolute URL; returns
 * the trimmed URL, or null when the input is blank or not a valid URL.
 */
export function fogLinkEncryptSource(value: string): string | null {
  const trimmed = value.trim();
  if (trimmed === "") return null;
  try {
    new URL(trimmed);
    return trimmed;
  } catch {
    return null;
  }
}

/**
 * FogLinkForm.saveServerAddress_button_Click: an empty address means the
 * default server and only HTTP(S) addresses are accepted.
 */
export function normalizeFogLinkServer(value: string): string | null {
  const trimmed = value.trim();
  const candidate = trimmed === "" ? DEFAULT_FOGLINK_SERVER : trimmed;
  try {
    const url = new URL(candidate);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return candidate;
  } catch {
    return null;
  }
}

export function answerCredentialRequest(
  shell: Shell,
  id: string,
  credentials: Credentials | null,
): Promise<boolean> {
  return shell.api.answerCredentialRequest(id, credentials);
}

/**
 * PasswordForm/LoginForm validation: the dialog only answers with a
 * complete credential, otherwise it shows the message and stays open.
 */
export function credentialProblem(
  kind: CredentialPrompt["kind"],
  credentials: Credentials,
): string | null {
  if (kind === "login" && credentials.username.trim() === "") {
    return "Enter the account email or username.";
  }
  if (credentials.password === "") {
    return kind === "login"
      ? "Enter the account password."
      : "Enter the share password.";
  }
  return null;
}

export function openCredentialRequestDialog(
  shell: Shell,
  request: CredentialPrompt,
  onClosed: () => void = () => undefined,
): () => void {
  const login = request.kind === "login";
  let hasAnswered = false;
  let closeDialog: (() => void) | undefined;
  openDialog(login ? `Login: ${request.provider}` : "Link may be protected by password", (body, close) => {
    closeDialog = close;
    const usernameInput = textInput("");
    usernameInput.autocomplete = "username";
    const passwordInput = textInput("", { type: "password" });
    passwordInput.autocomplete = "current-password";
    const remember = el("input", { type: "checkbox" });
    const status = el("div", { class: "muted" }, [`${request.provider} · ${request.share}`]);
    const error = el("div", { class: "danger-text" });
    const currentCredentials = (): Credentials => ({
      username: usernameInput.value,
      password: passwordInput.value,
      remember: remember.checked,
    });
    const answer = (credentials: Credentials | null): void => {
      void answerCredentialRequest(shell, request.id, credentials)
        .then((answered) => {
          if (!answered && credentials !== null) {
            shell.toast(
              "The credential request is no longer active. Load the link again.",
              true,
            );
          }
        })
        .catch((cause: unknown) => {
          shell.toast(errorMessage(cause), true);
        });
    };
    const submit = (credentials: Credentials | null) => {
      if (hasAnswered) return;
      if (credentials !== null) {
        const problem = credentialProblem(login ? "login" : "password", credentials);
        if (problem !== null) {
          error.textContent = problem;
          (login && credentials.username.trim() === ""
            ? usernameInput
            : passwordInput
          ).focus();
          return;
        }
      }
      hasAnswered = true;
      close();
      answer(credentials);
    };
    body.append(
      status,
      error,
      ...(login ? [el("div", { class: "field-stack" }, [el("label", { class: "field-label" }, ["Username"]), usernameInput])] : []),
      el("div", { class: "field-stack" }, [el("label", { class: "field-label" }, ["Password"]), passwordInput]),
      el("label", { class: "field-row" }, [remember, " Remember me"]),
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("CANCEL", "subtle", () => submit(null)),
        button("OK", "primary", () => submit(currentCredentials())),
      ]),
    );
    for (const input of [usernameInput, passwordInput]) {
      input.addEventListener("keydown", (event) => {
        if (event.key === "Enter") submit(currentCredentials());
      });
    }
  }, {
    className: "small-dialog",
    onClose: () => {
      if (!hasAnswered) {
        hasAnswered = true;
        // Cancelling is expected to be a no-op when the request already
        // expired, so no resolved-false warning is needed here.
        void answerCredentialRequest(shell, request.id, null).catch((cause: unknown) => {
          shell.toast(errorMessage(cause), true);
        });
      }
      onClosed();
    },
  });
  return () => {
    if (hasAnswered) return;
    hasAnswered = true;
    closeDialog?.();
  };
}

export function openFogLinkDialog(shell: Shell): void {
  openDialog("FogLink", (body, close) => {
    const savedServer = shell.snapshot.settings.fogLinkAddress?.trim() ?? "";
    const serverInput = textInput(
      savedServer !== "" ? savedServer : "https://foglink.onrender.com/",
    );
    const urlInput = textInput("", { placeholder: "Paste a FogLink URL to encrypt" });
    const result = el("div", { class: "muted" });
    const encryptButton = button("encrypt", "subtle", () => {
      const server = serverInput.value.trim();
      const sourceText = urlInput.value;
      const sourceUrl = fogLinkEncryptSource(sourceText);
      if (sourceUrl === null) {
        result.textContent = "Enter a valid URL to encrypt.";
        return;
      }
      encryptButton.disabled = true;
      void shell.api
        .exportFogLink(server, sourceUrl)
        .then((url) => {
          // Editing while the request ran makes this answer stale.
          if (serverInput.value.trim() === server && urlInput.value === sourceText) {
            result.textContent = `Encrypted FogLink URL: ${url}`;
          }
        })
        .catch((error: unknown) => {
          result.textContent = errorMessage(error);
        })
        .finally(() => {
          encryptButton.disabled = false;
        });
    });
    body.append(
      // Designer label keeps the original "adress" spelling.
      el("div", { class: "field-stack" }, [
        el("label", { class: "field-label" }, ["FogLink server adress"]),
        serverInput,
      ]),
      el("div", { class: "field-stack" }, [
        el("label", { class: "field-label" }, ["URL encryption"]),
        urlInput,
      ]),
      result,
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        encryptButton,
        button("save", "primary", () => {
          const serverAddress = normalizeFogLinkServer(serverInput.value);
          if (serverAddress === null) {
            result.textContent =
              "Enter a valid HTTP or HTTPS FogLink server address.";
            return;
          }
          // FogLinkForm persists fogLinkAddress (used by provider health).
          // Keep the dialog open when saving fails so the entered address is
          // not lost.
          void shell.api
            .saveSettings({
              ...shell.snapshot.settings,
              fogLinkAddress: serverAddress,
            })
            .then((saved) => {
              shell.setSnapshot({ ...shell.snapshot, settings: saved });
              serverInput.value = serverAddress;
              shell.toast(`FogLink server saved: ${serverAddress}`);
              close();
            })
            .catch((error: unknown) => {
              const message = errorMessage(error);
              result.textContent = message;
              shell.toast(message, true);
            });
        }),
      ]),
    );
  }, { className: "small-dialog" });
}

export function openPasswordDialog(
  shell: Shell,
  onContinue: (password: string) => void,
): void {
  openDialog("Link may be protected by password", (body, close) => {
    const passwordInput = textInput("", { type: "password" });
    body.append(
      el("div", { class: "field-stack" }, [
        el("label", { class: "field-label" }, ["Password"]),
        passwordInput,
      ]),
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("CANCEL", "subtle", close),
        button("OK", "primary", () => {
          const value = passwordInput.value;
          close();
          onContinue(value);
        }),
      ]),
    );
    void shell;
  }, { className: "small-dialog" });
}

export function openDownloadsFinishedDialog(
  shell: Shell,
  directory: string = shell.snapshot.localFolderPath,
  message = "All downloads are finished.",
): void {
  // DownloadsFinishedForm: "Close" (subtle) / "Open folder" (primary);
  // opening the folder also closes the form.
  openDialog("Downloads finished", (body, close) => {
    body.append(
      el("p", {}, [message]),
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("Close", "subtle", close),
        button("Open folder", "primary", () => {
          void shell.api
            .openFolder(directory)
            .then(() => close())
            .catch((error: unknown) => {
              shell.toast(error instanceof Error ? error.message : String(error), true);
            });
        }),
      ]),
    );
  }, { className: "small-dialog" });
}

/**
 * BackupPasswordForm: "Protect encrypted backup" (with Confirm row) when
 * exporting, "Open encrypted backup" when importing. Validation matches
 * the C# MessageBoxes: at least 8 characters, confirmation must match.
 */
export function openBackupPasswordDialog(
  shell: Shell,
  confirmPassword: boolean,
  onProceed: (password: string) => void,
): void {
  openDialog(
    confirmPassword ? "Protect encrypted backup" : "Open encrypted backup",
    (body, close) => {
      const passwordInput = textInput("", { type: "password" });
      const confirmationInput = textInput("", { type: "password" });
      const error = el("div", { class: "danger-text backup-error" });
      const proceed = button(
        confirmPassword ? "Export" : "Open",
        "primary",
        () => {
          if (passwordInput.value.length < 8) {
            error.textContent = "Password too short: Use at least 8 characters.";
            passwordInput.focus();
            return;
          }
          if (confirmPassword && passwordInput.value !== confirmationInput.value) {
            error.textContent = "Check password: The passwords do not match.";
            confirmationInput.focus();
            return;
          }
          const value = passwordInput.value;
          close();
          onProceed(value);
        },
        "backup-dialog-btn",
      );
      for (const input of [passwordInput, confirmationInput]) {
        input.addEventListener("keydown", (event) => {
          if (event.key === "Enter") proceed.click();
        });
      }
      const rows: Array<[string, HTMLInputElement]> = [["Password", passwordInput]];
      if (confirmPassword) rows.push(["Confirm", confirmationInput]);
      body.append(
        el("p", { class: "subtitle backup-note" }, [
          confirmPassword
            ? "Accounts and passwords are encrypted with this password. It cannot be recovered."
            : "Enter the password used when this backup was exported.",
        ]),
        ...rows.map(([label, input]) =>
          el("div", { class: "field-row backup-row" }, [
            el("label", { class: "field-label" }, [label]),
            input,
          ]),
        ),
        error,
        el("div", { class: "dialog-footer" }, [
          el("span", { class: "spacer" }),
          button("Cancel", "subtle", close, "backup-dialog-btn"),
          proceed,
        ]),
      );
      void shell;
    },
    { className: "small-dialog backup-dialog" },
  );
}

/** NetworkDiagnosticsForm: monospace report, Copy (→ "Copied"), Close. */
export function openNetworkDiagnosticsDialog(report: string): void {
  openDialog(
    "Network diagnostics",
    (body, close) => {
      const reportBox = el("pre", { class: "diagnostics-report" }, [report]);
      const copyButton = button("Copy", "subtle", () => {
        void navigator.clipboard
          .writeText(report)
          .then(() => {
            copyButton.textContent = "Copied";
          })
          .catch(() => {
            copyButton.textContent = "Copy";
          });
      });
      body.append(
        reportBox,
        el("div", { class: "dialog-footer" }, [
          el("span", { class: "spacer" }),
          copyButton,
          button("Close", "primary", close),
        ]),
      );
    },
    { className: "small-dialog diagnostics-dialog" },
  );
}
