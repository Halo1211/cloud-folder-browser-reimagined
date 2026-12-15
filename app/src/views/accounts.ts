// AccountManagerForm ("Cloud accounts") + CloudAccountEditorForm
// (Add/Edit cloud account). Secrets stay in the editor input and are sent
// separately from the account view model to the encrypted account store.

import { PROVIDER_NAMES } from "../api";
import { openUrl } from "@tauri-apps/plugin-opener";
import { errorMessage, type Shell } from "../context";
import { button, el, openDialog, selectInput, textInput } from "../dom";
import type { Account, AccountProvider } from "../types";

const PROVIDERS: AccountProvider[] = [
  "Mega",
  "YandexDisk",
  "WebDav",
  "Dropbox",
  "GoogleDrive",
  "AllDebrid",
  "RealDebrid",
  "DebridLink",
  "Premiumize",
  "TorBox",
];
const DEBRID_PROVIDERS: AccountProvider[] = [
  "AllDebrid",
  "RealDebrid",
  "DebridLink",
  "Premiumize",
  "TorBox",
];
const API_KEY_URLS: Partial<Record<AccountProvider, string>> = {
  AllDebrid: "https://alldebrid.com/apikeys",
  RealDebrid: "https://real-debrid.com/apitoken",
  DebridLink: "https://debrid-link.com/webapp/apikey",
  Premiumize: "https://www.premiumize.me/account",
  TorBox: "https://torbox.app/settings",
};

function helpText(provider: AccountProvider): string {
  switch (provider) {
    case "Mega":
      return "The password is exchanged for a MEGA session. Only the encrypted session is saved.";
    case "YandexDisk":
      return "Paste a Yandex OAuth token. The connection is verified before saving.";
    case "WebDav":
      return "Works with standards-compatible servers, including Nextcloud and ownCloud WebDAV endpoints.";
    case "Dropbox":
      return "Public Dropbox links work without an account. Account access uses an OAuth access token.";
    case "GoogleDrive":
      return "Public Google Drive file links work without an account. Account access uses an OAuth access token.";
    case "AllDebrid":
      return "Paste an AllDebrid API key to resolve supported MEGA and hoster links into temporary direct links.";
    case "RealDebrid":
      return "Paste a Real-Debrid API token. It is verified with the official account endpoint before saving.";
    case "DebridLink":
      return "Paste a Debrid-Link API key or access token. Its downloader supports MEGA and other hosters.";
    case "Premiumize":
      return "Paste a Premiumize.me API key. Direct-download support is checked by Premiumize for each submitted hoster link.";
    case "TorBox":
      return "Paste a TorBox API token. Web Downloads can prepare supported hoster links, including TeraBox when the host is available.";
  }
}

function secretLabel(provider: AccountProvider, isNew: boolean): string {
  if (provider === "Mega") {
    return isNew ? "MEGA password" : "New password (leave blank to keep session)";
  }
  if (provider === "WebDav") {
    return isNew ? "Password" : "New password (leave blank to keep current)";
  }
  if (DEBRID_PROVIDERS.includes(provider)) {
    return isNew ? "API key / access token" : "New API key / token (leave blank to keep current)";
  }
  return isNew ? "OAuth access token" : "New access token (leave blank to keep current)";
}

function openAccountEditor(
  shell: Shell,
  existing: Account | null,
  onSaved: (id: string) => void,
): void {
  openDialog(existing ? "Edit cloud account" : "Add cloud account", (body, close) => {
    const providerSelect = selectInput(
      PROVIDERS,
      existing?.provider ?? "Mega",
      PROVIDERS.map((provider) => PROVIDER_NAMES[provider]),
    ) as HTMLSelectElement;
    const nameInput = textInput(existing?.displayName ?? "");
    const userInput = textInput(existing?.userName ?? "");
    const serverInput = textInput(existing?.serverUrl ?? "");
    const secretInput = textInput("", { type: "password" });
    const help = el("div", { class: "muted", style: "margin:10px 0" });
    const userLabel = el("label", { class: "field-label" }, ["Email / username"]);
    const serverLabel = el("label", { class: "field-label" }, ["Server URL"]);
    const secretLabelEl = el("label", { class: "field-label" }, ["Password / access token"]);
    const userRow = el("div", { class: "field-stack" }, [userLabel, userInput]);
    const serverRow = el("div", { class: "field-stack" }, [serverLabel, serverInput]);
    const getKeyButton = button("Get API key", "subtle", () => {
      const url = API_KEY_URLS[providerSelect.value as AccountProvider];
      if (url) void openUrl(url).catch((cause: unknown) => shell.toast(errorMessage(cause), true));
    });
    // Guards against a double click creating two accounts before the first
    // save resolves.
    let savingAccount = false;

    const updateProviderFields = (): void => {
      const provider = providerSelect.value as AccountProvider;
      const showUser = provider === "Mega" || provider === "WebDav";
      const showServer = provider === "WebDav";
      userRow.style.display = showUser ? "" : "none";
      serverRow.style.display = showServer ? "" : "none";
      userLabel.textContent = provider === "Mega" ? "MEGA email" : "Username";
      secretLabelEl.textContent = secretLabel(provider, existing === null);
      help.textContent = helpText(provider);
      getKeyButton.style.display = DEBRID_PROVIDERS.includes(provider) ? "" : "none";
    };
    providerSelect.addEventListener("change", updateProviderFields);

    body.append(
      el("div", { class: "field-stack" }, [
        el("label", { class: "field-label" }, ["Provider"]),
        providerSelect,
      ]),
      el("div", { class: "field-stack" }, [
        el("label", { class: "field-label" }, ["Account name"]),
        nameInput,
      ]),
      userRow,
      serverRow,
      el("div", { class: "field-stack" }, [secretLabelEl, secretInput]),
      help,
      el("div", { class: "dialog-footer" }, [
        getKeyButton,
        el("span", { class: "spacer" }),
        button("Cancel", "subtle", close),
        button("Save & connect", "primary", () => {
          if (savingAccount) return;
          const provider = providerSelect.value as AccountProvider;
          const displayName = nameInput.value.trim();
          if (displayName === "") {
            shell.toast("Enter an account name.", true);
            return;
          }
          if (existing === null && secretInput.value === "") {
            shell.toast("Enter the password or access token.", true);
            return;
          }
          if (provider === "Mega" && userInput.value.trim() === "") {
            shell.toast("Enter the MEGA email address.", true);
            return;
          }
          if (provider === "WebDav") {
            let valid = false;
            try {
              const url = new URL(serverInput.value.trim());
              valid = url.protocol === "http:" || url.protocol === "https:";
            } catch {
              valid = false;
            }
            if (!valid) {
              shell.toast("Enter a valid HTTP or HTTPS WebDAV URL.", true);
              return;
            }
          }
          savingAccount = true;
          void (async () => {
            try {
              const account: Account = {
                id: existing?.id ?? crypto.randomUUID(),
                provider,
                providerName: PROVIDER_NAMES[provider],
                displayName,
                userName: userInput.value.trim(),
                serverUrl: serverInput.value.trim(),
                isActive: existing?.isActive ?? true,
              };
              await shell.api.saveAccount(account, secretInput.value);
              close();
              onSaved(account.id);
              shell.toast(`Connected to ${account.providerName}.`);
            } catch (error) {
              savingAccount = false;
              shell.toast(errorMessage(error), true);
            }
          })();
        }),
      ]),
    );
    updateProviderFields();
  }, { className: "account-editor-dialog" });
}

export function openAccountsDialog(shell: Shell): void {
  openDialog("Cloud accounts", (body, close) => {
    body.append(
      el("h2", {}, ["Cloud accounts"]),
      el("p", { class: "subtitle" }, [
        "Cloud storage and debrid accounts stay separate, encrypted, and easy to switch.",
      ]),
    );
    const gridWrap = el("div", { class: "grid-wrap accounts-grid-wrap" });
    const info = el(
      "div",
      { class: "selection-info" },
      ["Select an account to activate, edit, or remove it."],
    );
    body.append(gridWrap, info);

    let accounts: Account[] = shell.snapshot.accounts;
    let selectedId: string | null = null;
    // Activate/remove/refresh share one guard: overlapping calls could
    // otherwise let a stale list overwrite a newer one or remove twice.
    let accountsBusy = false;

    const editButton = button("Edit", "subtle", () => {
      const account = accounts.find((item) => item.id === selectedId);
      if (account) {
        openAccountEditor(shell, account, (id) => {
          void refresh(id);
        });
      }
    });
    // One routine for the Activate button and the grid double-click: the
    // button's disabled state is only a hint, so double-click must not go
    // through it when the previously selected row was active (or nothing
    // was selected yet).
    const activateSelected = (): void => {
      if (!selectedId || accountsBusy) return;
      accountsBusy = true;
      void (async () => {
        try {
          accounts = await shell.api.activateAccount(selectedId as string);
          shell.setSnapshot({ ...shell.snapshot, accounts });
          render();
        } catch (error) {
          shell.toast(errorMessage(error), true);
        } finally {
          accountsBusy = false;
        }
      })();
    };
    const activateButton = button("Activate", "primary", activateSelected);
    const removeButton = button("Remove", "danger-subtle", () => {
      const account = accounts.find((item) => item.id === selectedId);
      if (!account) return;
      openDialog("Remove account", (confirmBody, confirmClose) => {
        confirmBody.append(el("p", {}, [
          `Remove ${account.displayName}? The encrypted credential will also be deleted.`,
        ]));
        confirmBody.append(
          el("div", { class: "dialog-footer" }, [
            el("span", { class: "spacer" }),
            button("Cancel", "subtle", confirmClose),
            button("Remove", "danger", () => {
              if (accountsBusy) return;
              accountsBusy = true;
              void (async () => {
                try {
                  accounts = await shell.api.removeAccount(account.id);
                  shell.setSnapshot({ ...shell.snapshot, accounts });
                  selectedId = null;
                  confirmClose();
                  render();
                } catch (error) {
                  shell.toast(errorMessage(error), true);
                } finally {
                  accountsBusy = false;
                }
              })();
            }),
          ]),
        );
      }, { className: "small-dialog" });
    });

    const updateSelection = (): void => {
      const selected = accounts.find((item) => item.id === selectedId);
      activateButton.disabled = !selected || selected.isActive;
      editButton.disabled = !selected;
      removeButton.disabled = !selected;
      if (!selected) {
        info.textContent = "Select an account to activate, edit, or remove it.";
        return;
      }
      const endpoint =
        selected.provider === "WebDav" && selected.serverUrl !== ""
          ? `\n${selected.serverUrl}`
          : "";
      info.textContent = selected.isActive
        ? `${selected.providerName} — active — credentials are encrypted for this Windows user.${endpoint}`
        : `${selected.providerName} — saved — activate it to verify the connection.${endpoint}`;
    };

    const render = (): void => {
      const table = el("table", { class: "grid" });
      const head = el("thead");
      head.append(
        el("tr", {}, [
          el("th", { style: "width:20%" }, ["Status"]),
          el("th", { style: "width:34%" }, ["Provider"]),
          el("th", { style: "width:38%" }, ["Account name"]),
          el("th", {}, ["Account / server"]),
        ]),
      );
      const tbody = el("tbody");
      const sorted = [...accounts].sort((a, b) =>
        a.providerName === b.providerName
          ? a.displayName.localeCompare(b.displayName)
          : a.providerName.localeCompare(b.providerName),
      );
      for (const account of sorted) {
        let location = account.userName;
        if (account.provider === "WebDav" && account.serverUrl !== "") {
          try {
            location = new URL(account.serverUrl).host;
          } catch {
            location = account.serverUrl;
          }
        }
        const tr = el("tr", account.id === selectedId ? { class: "selected" } : {}, [
          el("td", {}, [
            el("span", account.isActive ? { class: "status-active" } : {}, [
              account.isActive ? "Active" : "Saved",
            ]),
          ]),
          el("td", {}, [account.providerName]),
          el("td", {}, [account.displayName]),
          el("td", {}, [location === "" ? "—" : location]),
        ]);
        tr.addEventListener("click", () => {
          selectedId = account.id;
          render();
        });
        tr.addEventListener("dblclick", () => {
          selectedId = account.id;
          render();
          if (!account.isActive) activateSelected();
        });
        tbody.append(tr);
      }
      table.append(head, tbody);
      gridWrap.replaceChildren(table);
      updateSelection();
    };

    const refresh = async (selectId?: string): Promise<void> => {
      if (accountsBusy) return;
      accountsBusy = true;
      try {
        accounts = await shell.api.listAccounts();
        shell.setSnapshot({ ...shell.snapshot, accounts });
        if (selectId) selectedId = selectId;
        render();
      } catch (error) {
        shell.toast(errorMessage(error), true);
      } finally {
        accountsBusy = false;
      }
    };

    body.append(
      el("div", { class: "accounts-actions" }, [
        button("Add account", "primary", () => {
          openAccountEditor(shell, null, (id) => {
            void refresh(id);
          });
        }),
        editButton,
        activateButton,
        removeButton,
        el("span", { class: "spacer" }),
        button("Close", "subtle", close),
      ]),
    );
    render();
  }, { className: "accounts-dialog" });
}
