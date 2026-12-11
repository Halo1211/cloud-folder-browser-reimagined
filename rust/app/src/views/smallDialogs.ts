// Secondary dialogs: FogLinkForm (server address + URL encryption),
// PasswordForm ("Link may be protected by password") and the
// DownloadsFinishedForm ("Close" / "Open folder") toast dialog.

import type { Shell } from "../context";
import { button, el, openDialog, textInput } from "../dom";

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
          shell.toast(`FogLink server saved: ${serverInput.value}`);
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

export function openDownloadsFinishedDialog(shell: Shell): void {
  openDialog("Downloads finished", (body, close) => {
    body.append(
      el("p", {}, ["All downloads are finished."]),
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("Open folder", "subtle", () => {
          shell.toast(`Open folder (stub): ${shell.snapshot.localFolderPath}`);
        }),
        button("Close", "primary", close),
      ]),
    );
  }, { className: "small-dialog" });
}
