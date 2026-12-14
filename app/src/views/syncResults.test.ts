import { describe, expect, it } from "vitest";

import type { DownloadJobStatus } from "../types";
import { pausableJobIds, transferJobActions } from "./syncResults";

function actionsFor(status: DownloadJobStatus): string[] {
  return transferJobActions({ status }).map((action) => action.action);
}

describe("transferJobActions", () => {
  it("offers Pause and Cancel while a transfer is queued or downloading", () => {
    expect(actionsFor("Queued")).toEqual(["pause", "cancel"]);
    expect(actionsFor("Downloading")).toEqual(["pause", "cancel"]);
  });

  it("offers Resume and Cancel for a paused transfer", () => {
    expect(actionsFor("Paused")).toEqual(["resume", "cancel"]);
  });

  it("offers no control actions for finished transfers", () => {
    for (const status of ["Completed", "Failed", "Skipped"] as const) {
      expect(actionsFor(status)).toEqual([]);
    }
  });

  it("labels each offered action for its button", () => {
    expect(transferJobActions({ status: "Downloading" })).toEqual([
      { action: "pause", label: "Pause" },
      { action: "cancel", label: "Cancel" },
    ]);
    expect(transferJobActions({ status: "Paused" })).toEqual([
      { action: "resume", label: "Resume" },
      { action: "cancel", label: "Cancel" },
    ]);
  });
});

describe("pausableJobIds", () => {
  it("selects only queued and downloading jobs for bulk pause", () => {
    const jobs = (["Queued", "Downloading", "Paused", "Completed", "Failed"] as const).map(
      (status, index) => ({ id: `job-${index}`, status }),
    );

    expect(pausableJobIds(jobs)).toEqual(["job-0", "job-1"]);
  });
});
