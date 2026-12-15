// Tiny DOM helpers (no framework): build elements the way the WinForms
// designer composes controls, with class hooks instead of Tag roles.

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs?: Record<string, string | boolean>,
  children?: Array<Node | string>,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (key === "class") node.className = value as string;
      else if (value === true) node.setAttribute(key, "");
      else node.setAttribute(key, value as string);
    }
  }
  for (const child of children ?? []) {
    node.append(child);
  }
  return node;
}

export function text(value: string): Text {
  return document.createTextNode(value);
}

export function clear(node: HTMLElement): void {
  while (node.firstChild) node.removeChild(node.firstChild);
}

export type ButtonRole = "primary" | "subtle" | "danger" | "danger-subtle" | "ghost";

export function button(
  label: string,
  role: ButtonRole,
  onClick: () => void,
  extraClass?: string,
): HTMLButtonElement {
  const btn = el("button", {
    type: "button",
    class: `btn btn-${role}${extraClass ? ` ${extraClass}` : ""}`,
  }, [label]);
  btn.addEventListener("click", onClick);
  return btn;
}

export function labeledCheckbox(
  label: string,
  checked: boolean,
  onChange: (checked: boolean) => void,
): HTMLLabelElement {
  const input = el("input", { type: "checkbox" }) as HTMLInputElement;
  input.checked = checked;
  input.addEventListener("change", () => onChange(input.checked));
  return el("label", { class: "check" }, [input, text(label)]);
}

/** A modal `<dialog>` styled like a centred ThemedForm (CenterParent). */
export interface DialogHandle {
  dialog: HTMLDialogElement;
  body: HTMLElement;
  close: () => void;
}

export function openDialog(
  title: string,
  build: (body: HTMLElement, close: () => void) => void,
  options?: { wide?: boolean; className?: string; onClose?: () => void },
): DialogHandle {
  const body = el("div", { class: "dialog-body" });
  const dialog = el("dialog", {
    class: `dialog${options?.wide ? " dialog-wide" : ""}${options?.className ? ` ${options.className}` : ""}`,
    "aria-label": title,
  }, [
    el("div", { class: "dialog-content" }, [
      el("div", { class: "dialog-header" }, [
        el("span", { class: "dialog-title-text" }, [title]),
        el("button", {
          type: "button",
          class: "dialog-close",
          "aria-label": "Close dialog",
          title: "Close",
        }, ["×"]),
      ]),
      body,
    ]),
  ]) as HTMLDialogElement;
  let didClose = false;
  const finishClose = (): void => {
    if (didClose) return;
    didClose = true;
    options?.onClose?.();
    dialog.remove();
  };
  const close = (): void => {
    if (dialog.open) dialog.close();
    finishClose();
  };
  dialog.querySelector(".dialog-close")?.addEventListener("click", close);
  dialog.addEventListener("close", finishClose);
  dialog.addEventListener("click", (event) => {
    // Click on the backdrop (outside .dialog-content) closes, like Esc.
    if (event.target === dialog) close();
  });
  build(body, close);
  document.body.append(dialog);
  dialog.showModal();
  const firstFocusable = dialog.querySelector<HTMLElement>(
    "input, select, button",
  );
  firstFocusable?.focus();
  return { dialog, body, close };
}

export function fieldRow(
  labelText: string,
  control: HTMLElement,
): HTMLDivElement {
  return el("div", { class: "field-row" }, [
    el("label", { class: "field-label" }, [labelText]),
    control,
  ]) as HTMLDivElement;
}

export function textInput(
  value: string,
  options?: { type?: string; placeholder?: string; readonly?: boolean },
): HTMLInputElement {
  const input = el("input", {
    type: options?.type ?? "text",
    class: "input",
    placeholder: options?.placeholder ?? "",
  }) as HTMLInputElement;
  input.value = value;
  if (options?.readonly) input.readOnly = true;
  return input;
}

export function selectInput(
  values: string[],
  selected: string,
  labels?: string[],
): HTMLSelectElement {
  const select = el("select", { class: "input select" }) as HTMLSelectElement;
  values.forEach((value, index) => {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = labels?.[index] ?? value;
    if (value === selected) option.selected = true;
    select.append(option);
  });
  return select;
}

export function numberInput(
  value: number,
  options?: { min?: number; max?: number; step?: number },
): HTMLInputElement {
  const input = el("input", {
    type: "number",
    class: "input",
  }) as HTMLInputElement;
  input.value = String(value);
  if (options?.min !== undefined) input.min = String(options.min);
  if (options?.max !== undefined) input.max = String(options.max);
  if (options?.step !== undefined) input.step = String(options.step);
  return input;
}
