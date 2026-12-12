import { getCurrentWindow } from "@tauri-apps/api/window";

import { isTauri } from "../api";
import { el } from "../dom";

type TitlebarIcon = "minimize" | "maximize" | "restore" | "close";

const iconPaths: Record<TitlebarIcon, string[]> = {
  minimize: ["M5 12h14"],
  maximize: ["M5 5h14v14H5z"],
  restore: ["M8 5h11v11H8z", "M5 8v11h11"],
  close: ["M6 6l12 12", "M18 6 6 18"],
};

function createIcon(name: TitlebarIcon): SVGSVGElement {
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  icon.setAttribute("viewBox", "0 0 24 24");
  icon.setAttribute("aria-hidden", "true");
  for (const pathData of iconPaths[name]) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", pathData);
    icon.append(path);
  }
  return icon;
}

function logWindowError(action: string, error: unknown): void {
  console.error(`Could not ${action} the window.`, error);
}

export function renderWindowTitlebar(): HTMLElement {
  const appWindow = isTauri() ? getCurrentWindow() : undefined;

  const dragRegion = el(
    "div",
    { class: "window-titlebar-drag", "data-tauri-drag-region": true },
    [
      el("img", {
        class: "window-titlebar-icon",
        src: "/brand/cloud-browser-icon.png",
        alt: "",
        draggable: "false",
      }),
      el("span", { class: "window-titlebar-title" }, [
        "Cloud Folder Browser Reimagined",
      ]),
    ],
  );

  const minimizeButton = el(
    "button",
    {
      type: "button",
      class: "window-control",
      "aria-label": "Minimize",
      title: "Minimize",
    },
    [createIcon("minimize")],
  );
  minimizeButton.addEventListener("click", () => {
    if (!appWindow) return;
    void appWindow.minimize().catch((error: unknown) => {
      logWindowError("minimize", error);
    });
  });

  const maximizeButton = el(
    "button",
    {
      type: "button",
      class: "window-control",
      "aria-label": "Maximize",
      title: "Maximize",
    },
    [createIcon("maximize")],
  );
  const syncMaximizeButton = async (): Promise<void> => {
    if (!appWindow) return;
    const maximized = await appWindow.isMaximized();
    const label = maximized ? "Restore" : "Maximize";
    maximizeButton.setAttribute("aria-label", label);
    maximizeButton.title = label;
    maximizeButton.replaceChildren(createIcon(maximized ? "restore" : "maximize"));
  };
  const toggleMaximize = async (): Promise<void> => {
    if (!appWindow) return;
    try {
      await appWindow.toggleMaximize();
      await syncMaximizeButton();
    } catch (error) {
      logWindowError("toggle maximize", error);
    }
  };
  maximizeButton.addEventListener("click", () => {
    void toggleMaximize();
  });
  dragRegion.addEventListener("dblclick", () => {
    void toggleMaximize();
  });
  if (appWindow) {
    void syncMaximizeButton().catch((error: unknown) => {
      logWindowError("read maximize state for", error);
    });
    void appWindow.onResized(() => {
      void syncMaximizeButton().catch((error: unknown) => {
        logWindowError("read maximize state for", error);
      });
    }).catch((error: unknown) => {
      logWindowError("listen for window resize on", error);
    });
  }

  const closeButton = el(
    "button",
    {
      type: "button",
      class: "window-control window-control-close",
      "aria-label": "Close",
      title: "Close",
    },
    [createIcon("close")],
  );
  closeButton.addEventListener("click", () => {
    if (!appWindow) return;
    void appWindow.close().catch((error: unknown) => {
      logWindowError("close", error);
    });
  });

  return el("div", { class: "window-titlebar" }, [
    dragRegion,
    el("div", { class: "window-titlebar-controls" }, [
      minimizeButton,
      maximizeButton,
      closeButton,
    ]),
  ]);
}
