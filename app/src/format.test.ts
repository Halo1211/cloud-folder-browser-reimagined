import { describe, expect, it } from "vitest";

import { parseIsoDate } from "./format";

describe("parseIsoDate", () => {
  it("accepts real yyyy-MM-dd calendar dates", () => {
    expect(parseIsoDate("2024-02-29")).toBe("2024-02-29");
    expect(parseIsoDate("2012-01-01")).toBe("2012-01-01");
  });

  it("rejects days that do not exist in that month", () => {
    expect(parseIsoDate("2024-02-31")).toBe("");
    expect(parseIsoDate("2024-04-31")).toBe("");
    expect(parseIsoDate("2023-02-29")).toBe("");
    expect(parseIsoDate("2024-13-01")).toBe("");
  });

  it("trims surrounding whitespace and rejects malformed text", () => {
    expect(parseIsoDate("  2024-06-02 ")).toBe("2024-06-02");
    expect(parseIsoDate("")).toBe("");
    expect(parseIsoDate("2024-6-2")).toBe("");
    expect(parseIsoDate("02/06/2024")).toBe("");
  });
});
