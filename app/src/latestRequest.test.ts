import { describe, expect, it } from "vitest";
import { LatestRequest } from "./latestRequest";

describe("LatestRequest", () => {
  it("ignores a slower result after a newer request starts", () => {
    const requests = new LatestRequest();
    const first = requests.begin();
    const second = requests.begin();

    expect(requests.isCurrent(first)).toBe(false);
    expect(requests.isCurrent(second)).toBe(true);
  });
});
