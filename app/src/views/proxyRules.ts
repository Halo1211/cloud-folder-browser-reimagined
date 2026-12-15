// ProviderProxyRulesForm ("Provider proxy rules"): per-provider proxy
// overrides list (Provider / Mode / Proxy / Auth) with Add rule / Edit /
// Remove and a Done button that persists the whole list. The editor
// (ProviderProxyRuleEditorForm) edits one rule: Provider, Mode, Proxy URL,
// Username, Password, BypassLocal — URL/auth fields enabled only for the
// Custom mode, exactly as UpdateEnabledState does in C#.

import { errorMessage, type Shell } from "../context";
import {
  button,
  el,
  labeledCheckbox,
  openDialog,
  selectInput,
  textInput,
} from "../dom";
import type {
  ProviderProxyRuleInput,
  ProviderProxyRuleView,
  ProviderRouteOption,
} from "../types";

const MODE_LABELS = ["Direct", "System", "Custom"];

/** Whole-list editor state: the backend view plus the pending password edit. */
interface RuleDraft {
  routeKey: string;
  routeName: string;
  mode: number;
  proxyUrl: string;
  username: string;
  hasPassword: boolean;
  bypassLocal: boolean;
  /** null = keep the stored password; a value replaces it. */
  password: string | null;
}

function toDraft(rule: ProviderProxyRuleView): RuleDraft {
  return {
    routeKey: rule.routeKey,
    routeName: rule.routeName,
    mode: rule.mode,
    proxyUrl: rule.proxyUrl,
    username: rule.username,
    hasPassword: rule.hasPassword,
    bypassLocal: rule.bypassLocal,
    password: null,
  };
}

function toInput(draft: RuleDraft): ProviderProxyRuleInput {
  return {
    routeKey: draft.routeKey,
    mode: draft.mode,
    proxyUrl: draft.proxyUrl,
    username: draft.username,
    password: draft.password,
    bypassLocal: draft.bypassLocal,
  };
}

export function openProviderProxyRulesDialog(shell: Shell): void {
  openDialog(
    "Provider proxy rules",
    (body, close) => {
      const error = el("div", { class: "danger-text backup-error" });
      const gridWrap = el("div", { class: "grid-wrap" });
      let drafts: RuleDraft[] = [];
      let options: ProviderRouteOption[] = [];
      let selectedKey: string | null = null;
      // Until both lists have loaded, drafts is empty: saving then would
      // overwrite every stored rule with an empty list.
      let loaded = false;

      const render = (): void => {
        const sorted = [...drafts].sort((a, b) =>
          a.routeName.localeCompare(b.routeName),
        );
        const table = el("table", { class: "grid" });
        const head = el("thead");
        head.append(
          el("tr", {}, [
            el("th", { style: "width:190px" }, ["Provider"]),
            el("th", { style: "width:110px" }, ["Mode"]),
            el("th", { style: "width:275px" }, ["Proxy"]),
            el("th", { style: "width:120px" }, ["Auth"]),
          ]),
        );
        const tbody = el("tbody");
        for (const draft of sorted) {
          const tr = el("tr", {}, [
            el("td", {}, [draft.routeName]),
            el("td", {}, [MODE_LABELS[draft.mode] ?? String(draft.mode)]),
            el("td", {}, [
              draft.mode === 2 ? draft.proxyUrl : "—",
            ]),
            el("td", {}, [draft.username.trim() === "" ? "No" : "Yes"]),
          ]);
          if (draft.routeKey === selectedKey) tr.classList.add("selected");
          tr.addEventListener("click", () => {
            selectedKey = draft.routeKey;
            render();
          });
          tr.addEventListener("dblclick", () => {
            selectedKey = draft.routeKey;
            openEditor(draft, true);
          });
          tbody.append(tr);
        }
        table.append(head, tbody);
        gridWrap.replaceChildren(table);
      };

      const openEditor = (existing: RuleDraft | null, _fromEdit: boolean): void => {
        const unavailable = new Set(
          drafts
            .filter((draft) => draft !== existing)
            .map((draft) => draft.routeKey.toLowerCase()),
        );
        openDialog(
          existing ? "Edit proxy rule" : "Add proxy rule",
          (editorBody, editorClose) => {
            const editorError = el("div", { class: "danger-text backup-error" });
            const providerOptions = existing
              ? options.filter((option) => option.key === existing.routeKey)
              : options.filter(
                  (option) => !unavailable.has(option.key.toLowerCase()),
                );
            const providerSelect = selectInput(
              providerOptions.map((option) => option.key),
              existing?.routeKey ?? providerOptions[0]?.key ?? "",
              providerOptions.map((option) => option.name),
            );
            if (existing) providerSelect.disabled = true;
            const modeSelect = selectInput(
              MODE_LABELS.map((_, index) => String(index)),
              String(existing?.mode ?? 2),
              MODE_LABELS,
            );
            const urlInput = textInput(existing?.proxyUrl ?? "");
            const usernameInput = textInput(existing?.username ?? "");
            const passwordInput = textInput("", {
              type: "password",
              placeholder: existing?.hasPassword
                ? "Stored password (leave blank to keep)"
                : "",
            });
            const bypass = labeledCheckbox(
              "Bypass proxy for local addresses",
              existing?.bypassLocal ?? true,
              () => undefined,
            );
            const bypassInput = bypass.querySelector(
              "input",
            ) as HTMLInputElement | null;

            const updateEnabled = (): void => {
              const custom = modeSelect.value === "2";
              urlInput.disabled = !custom;
              usernameInput.disabled = !custom;
              passwordInput.disabled = !custom;
              if (bypassInput) bypassInput.disabled = !custom;
            };
            modeSelect.addEventListener("change", updateEnabled);
            updateEnabled();

            const field = (label: string, control: HTMLElement): HTMLElement =>
              el("div", { class: "field-row" }, [
                el("label", { class: "field-label" }, [label]),
                control,
              ]);

            editorBody.append(
              field("Provider", providerSelect),
              field("Mode", modeSelect),
              field("Proxy URL", urlInput),
              field("Username", usernameInput),
              field("Password", passwordInput),
              el("div", { class: "field-row" }, [
                el("span"),
                bypass,
              ]),
              editorError,
              el("div", { class: "dialog-footer" }, [
                el("span", { class: "spacer" }),
                button("Cancel", "subtle", editorClose),
                button("Save", "primary", () => {
                  const routeKey = providerSelect.value;
                  if (!existing && unavailable.has(routeKey.toLowerCase())) {
                    // ProviderProxyRuleEditorForm.SaveRule message.
                    editorError.textContent =
                      "That provider already has a proxy rule.";
                    return;
                  }
                  const draft: RuleDraft = {
                    routeKey,
                    routeName:
                      options.find((option) => option.key === routeKey)?.name ??
                      routeKey,
                    mode: Number.parseInt(modeSelect.value, 10),
                    proxyUrl: urlInput.value.trim(),
                    username: usernameInput.value.trim(),
                    hasPassword: existing?.hasPassword ?? false,
                    bypassLocal: bypassInput?.checked ?? true,
                    password:
                      passwordInput.value === "" ? null : passwordInput.value,
                  };
                  if (draft.mode === 2 && draft.proxyUrl === "") {
                    editorError.textContent =
                      "Invalid proxy rule: Proxy must be an HTTP(S) or SOCKS server URL without credentials or a path, for example http://127.0.0.1:8080 or socks5://127.0.0.1:1080.";
                    return;
                  }
                  if (draft.password !== null) draft.hasPassword = draft.password !== "";
                  if (existing) {
                    const index = drafts.indexOf(existing);
                    if (index >= 0) drafts[index] = draft;
                  } else {
                    drafts = drafts.filter(
                      (item) => item.routeKey.toLowerCase() !== routeKey.toLowerCase(),
                    );
                    drafts.push(draft);
                  }
                  selectedKey = draft.routeKey;
                  editorClose();
                  render();
                }),
              ]),
            );
          },
          { className: "small-dialog proxy-rule-editor" },
        );
      };

      body.append(
        el("p", { class: "subtitle" }, [
          "A provider rule overrides the global proxy. Providers without a rule keep the global setting.",
        ]),
        gridWrap,
        error,
        el("div", { class: "dialog-footer" }, [
          button("Add rule", "subtle", () => {
            if (!loaded) return;
            openEditor(null, false);
          }),
          button("Edit", "subtle", () => {
            const selected = drafts.find(
              (draft) => draft.routeKey === selectedKey,
            );
            if (selected) openEditor(selected, true);
          }),
          button("Remove", "subtle", () => {
            drafts = drafts.filter((draft) => draft.routeKey !== selectedKey);
            selectedKey = null;
            render();
          }),
          el("span", { class: "spacer" }),
          button("Done", "primary", () => {
            if (!loaded) {
              error.textContent = "Proxy rules are still loading.";
              return;
            }
            void shell.api
              .saveProviderProxyRules(drafts.map(toInput))
              .then(() => close())
              .catch((cause: unknown) => {
                error.textContent = `Invalid proxy rule: ${errorMessage(cause)}`;
              });
          }),
        ]),
      );

      void (async () => {
        try {
          const [rules, routeOptions] = await Promise.all([
            shell.api.listProviderProxyRules(),
            shell.api.listProviderRouteOptions(),
          ]);
          drafts = rules.map(toDraft);
          options = routeOptions;
          selectedKey = drafts[0]?.routeKey ?? null;
          loaded = true;
          render();
        } catch (cause) {
          shell.toast(errorMessage(cause), true);
        }
      })();
    },
    { wide: true, className: "proxy-rules-dialog" },
  );
}
