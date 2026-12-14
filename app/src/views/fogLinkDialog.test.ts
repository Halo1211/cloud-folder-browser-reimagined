import { describe, expect, it } from "vitest";

import { fogLinkEncryptSource, normalizeFogLinkServer } from "./smallDialogs";

// FogLinkForm validates before calling the server (encrypt_button_Click
// requires an absolute Uri) and validates the server address on save
// (HTTP/HTTPS only, empty falls back to the default). These helpers keep
// that behaviour out of the DOM code.
describe("fogLinkEncryptSource", () => {
  it("rejects blank and relative input", () => {
    expect(fogLinkEncryptSource("")).toBeNull();
    expect(fogLinkEncryptSource("   ")).toBeNull();
    expect(fogLinkEncryptSource("mega.nz/folder/x")).toBeNull();
  });

  it("returns the trimmed absolute URL", () => {
    expect(fogLinkEncryptSource("  https://mega.nz/folder/aB3d#key  ")).toBe(
      "https://mega.nz/folder/aB3d#key",
    );
  });
});

describe("normalizeFogLinkServer", () => {
  it("falls back to the default server for an empty value", () => {
    expect(normalizeFogLinkServer("")).toBe("https://foglink.onrender.com/");
    expect(normalizeFogLinkServer("   ")).toBe("https://foglink.onrender.com/");
  });

  it("accepts HTTP and HTTPS servers", () => {
    expect(normalizeFogLinkServer(" http://127.0.0.1:8191 ")).toBe("http://127.0.0.1:8191");
    expect(normalizeFogLinkServer("https://foglink.example/")).toBe("https://foglink.example/");
  });

  it("rejects non-HTTP schemes and malformed addresses", () => {
    expect(normalizeFogLinkServer("ftp://foglink.example/")).toBeNull();
    expect(normalizeFogLinkServer("foglink.example")).toBeNull();
  });
});
