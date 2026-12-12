// Secondary dialogs: FogLinkForm (server address + URL encryption),
// PasswordForm ("Link may be protected by password"), the
// DownloadsFinishedForm ("Close" / "Open folder"), BackupPasswordForm
// (encrypted settings backup password) and NetworkDiagnosticsForm
// (monospace report with Copy).

import type { Shell } from "../context";
import { button, el, openDialog, textInput } from "../dom";
import type { Credentials, CredentialPrompt } from "../api";

export function answerCredentialRequest(
  shell: Shell,
  id: string,
  credentials: Credentials | null,
): Promise<boolean> {
  return shell.api.answerCredentialRequest(id, credentials);
}

export function openCredentialRequestDialog(shell: Shell, request: CredentialPrompt): void {
  const login = request.kind === "login";
  let hasAnswered = false;
  openDialog(login ? `Login: ${request.provider}` : "Link may be protected by password", (body, close) => {
    const usernameInput = textInput("");
    usernameInput.autocomplete = "username";
    const passwordInput = textInput("", { type: "password" });
    passwordInput.autocomplete = "current-password";
    const remember = el("input", { type: "checkbox" });
    const status = el("div", { class: "muted" }, [`${request.provider} · ${request.share}`]);
    const submit = (credentials: Credentials | null) => {
      if (hasAnswered) return;
      hasAnswered = true;
      close();
      void answerCredentialRequest(shell, request.id, credentials).catch((error: unknown) => {
        shell.toast(error instanceof Error ? error.message : String(error), true);
      });
    };
    body.append(
      status,
      ...(login ? [el("div", { class: "field-stack" }, [el("label", { class: "field-label" }, ["Username"]), usernameInput])] : []),
      el("div", { class: "field-stack" }, [el("label", { class: "field-label" }, ["Password"]), passwordInput]),
      el("label", { class: "field-row" }, [remember, " Remember me"]),
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("CANCEL", "subtle", () => submit(null)),
        button("OK", "primary", () => submit({ username: usernameInput.value, password: passwordInput.value, remember: remember.checked })),
      ]),
    );
    passwordInput.addEventListener("keydown", (event) => { if (event.key === "Enter") submit({ username: usernameInput.value, password: passwordInput.value, remember: remember.checked }); });
  }, {
    className: "small-dialog",
    onClose: () => {
      if (hasAnswered) return;
      hasAnswered = true;
      void answerCredentialRequest(shell, request.id, null).catch((error: unknown) => {
        shell.toast(error instanceof Error ? error.message : String(error), true);
      });
    },
  });
}

export function openFogLinkDialog(shell: Shell): void {
  openDialog("FogLink", (body, close) => {
    const serverInput = textInput("https://foglink.onrender.com/");
    const urlInput = textInput("", { placeholder: "Paste a FogLink URL to encrypt" });
    const result = el("div", { class: "muted" });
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
        button("encrypt", "subtle", () => {
          void shell.api
            .exportFogLink(serverInput.value.trim(), urlInput.value.trim())
            .then((url) => {
              result.textContent = urlInput.value.trim() === ""
                ? "Enter a URL to encrypt."
                : `Encrypted FogLink URL: ${url}`;
            })
            .catch((error: unknown) => {
              result.textContent = error instanceof Error ? error.message : String(error);
            });
        }),
        button("save", "primary", () => {
          // FogLinkForm persists fogLinkAddress (used by provider health).
          void shell.api
            .saveSettings({
              ...shell.snapshot.settings,
              fogLinkAddress: serverInput.value.trim(),
            })
            .then((saved) => {
              shell.setSnapshot({ ...shell.snapshot, settings: saved });
              shell.toast(`FogLink server saved: ${serverInput.value}`);
            })
            .catch((error: unknown) => {
              shell.toast(error instanceof Error ? error.message : String(error), true);
            });
          close();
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
