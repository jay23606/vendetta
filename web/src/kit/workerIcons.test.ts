import { describe, expect, it } from "vitest";
import { builtInIcon, osName, workerIcon, workerIconTitle } from "./workers";

const BUILT_IN = ["linux", "apple", "desktop", "laptop", "server", "raspberry-pi", "cloud"];

describe("a worker's icon", () => {
  it("is the owner's pick, else apple for macOS and linux for any other", () => {
    expect(workerIcon({ os: "macos" })).toBe("apple");
    expect(workerIcon({ os: "linux" })).toBe("linux");
    expect(workerIcon({ os: "freebsd" })).toBe("linux");
    expect(workerIcon(undefined)).toBe("linux");
    expect(workerIcon({ os: "linux", icon: "cloud" })).toBe("cloud");
    expect(workerIcon({ os: "macos", icon: "🦀" })).toBe("🦀");
  });

  it("distinguishes built-in icons from emojis", () => {
    for (const icon of BUILT_IN) expect(builtInIcon(icon), icon).toBe(true);
    expect(builtInIcon("🦀")).toBe(false);
  });

  it("words built-in icons and OSes as people say them", () => {
    expect(workerIconTitle("raspberry-pi")).toBe("Raspberry Pi");
    expect(workerIconTitle("🦀")).toBe("🦀");
    expect(osName("macos")).toBe("macOS");
    expect(osName("linux")).toBe("Linux");
    expect(osName("haiku")).toBe("Haiku");
    expect(osName(undefined)).toBeUndefined();
  });
});
