// Bootstrap: load the snapshot through the Api (Tauri commands inside the
// desktop app, mock data in a plain browser), resolve System/Light/Dark
// via ThemeManager rules (AppTheme.cs), and mount the main window.

import "./styles.css";

import { createApi } from "./api";
import { enhanceFileWorkspace } from "./components/panelResize";
import type { Shell } from "./context";
import { errorMessage } from "./context";
import { el } from "./dom";
import type { Snapshot, ThemeMode } from "./types";
import { renderMainWindow } from "./views/mainWindow";
import { openCredentialRequestDialog } from "./views/smallDialogs";
import { CredentialDialogLifecycle } from "./views/credentialDialogLifecycle";

function resolveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode === "Dark") return "dark";
  if (mode === "Light") return "light";
  return window.matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

async function main(): Promise<void> {
  const host = document.getElementById("app");
  if (!host) return;

  const api = createApi();

  // Busy overlay (ProgressLoading_panel). Visibility honours the main
  // window's "Progress overlay" checkbox; otherwise the bottom compare
  // progress bar goes indeterminate instead.
  const overlay = el("div", { class: "progress-overlay", hidden: "hidden" }, [
    el("div", { class: "spinner", "aria-hidden": "true" }),
    el("div", { class: "overlay-label" }, [""]),
    el("div", { class: "progress overlay-bar" }, [
      el("div", { class: "progress-fill indeterminate" }),
    ]),
  ]);
  const overlayLabel = overlay.querySelector(".overlay-label") as HTMLElement;
  // Hidden until setBusy(true) runs during an operation; the matching
  // [hidden] CSS rules keep the flex overlay off the first frame.
  overlay.hidden = true;
  document.body.append(overlay);

  const toastArea = el("div", { class: "toast-area" });
  document.body.append(toastArea);

  let snapshot: Snapshot;
  try {
    snapshot = await api.getSnapshot();
  } catch (error) {
    host.append(
      el("div", { class: "dialog-body" }, [
        el("h2", {}, ["Cloud Folder Browser"]),
        el("p", { class: "danger-text" }, [errorMessage(error)]),
      ]),
    );
    return;
  }

  const shell: Shell = {
    api,
    snapshot,
    setSnapshot(next) {
      this.snapshot = next;
      document.documentElement.dataset.theme = resolveTheme(next.themeMode);
    },
    setCompareStatus: () => undefined,
    setBusy(active, label) {
      const mainWindow = document.querySelector<HTMLElement>(".main-window");
      const overlayEnabled = mainWindow?.dataset.progressOverlay !== "off";
      if (active) {
        overlayLabel.textContent = label ?? "";
        if (overlayEnabled) {
          overlay.hidden = false;
        } else {
          this.setCompareStatus(label ?? "Working…", null);
        }
      } else {
        overlay.hidden = true;
      }
    },
    toast(message, isError) {
      const toast = el(
        "div",
        { class: `toast${isError ? " toast-error" : ""}` },
        [message],
      );
      // Native modal dialogs live in the top layer; a toast in the body
      // would be painted underneath the dialog and its backdrop.
      const openDialogs = document.querySelectorAll("dialog[open]");
      const host = openDialogs[openDialogs.length - 1] ?? document.body;
      host.append(toastArea);
      toastArea.append(toast);
      window.setTimeout(() => toast.remove(), 4200);
    },
    applyTheme(mode) {
      document.documentElement.dataset.theme = resolveTheme(mode);
    },
    refreshMain: async () => undefined,
  };
  const credentialDialogs = new CredentialDialogLifecycle();
  await Promise.all([
    api
      .onCredentialRequestCancelled(({ id }) => credentialDialogs.cancel(id))
      .catch((cause: unknown) => {
        shell.toast(`Credential dialog cancellation subscription failed: ${errorMessage(cause)}`, true);
      }),
    api
      .onCredentialRequest((request) => {
        credentialDialogs.open(request.id, () =>
          openCredentialRequestDialog(shell, request, () => credentialDialogs.complete(request.id)),
        );
      })
      .catch((cause: unknown) => {
        shell.toast(`Credential dialog subscription failed: ${errorMessage(cause)}`, true);
      }),
  ]);
  window.addEventListener("cloud-folder-browser-api-error", (event) => {
    const cause = (event as CustomEvent<unknown>).detail;
    shell.toast(`Download progress subscription failed: ${errorMessage(cause)}`, true);
  });

  shell.applyTheme(snapshot.themeMode);
  document.documentElement.dataset.theme = resolveTheme(snapshot.themeMode);
  window
    .matchMedia("(prefers-color-scheme: dark)")
    .addEventListener("change", () => {
      if (shell.snapshot.themeMode === "System") shell.applyTheme("System");
    });

  host.append(renderMainWindow(shell));
  const workspace = host.querySelector<HTMLElement>(".file-workspace");
  if (workspace) enhanceFileWorkspace(workspace);
}

void main();
