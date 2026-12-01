// @vitest-environment node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { collectBareValues, shouldTrack } from "./bareValues";

const stylesDir = path.dirname(fileURLToPath(import.meta.url));
const baselinePath = path.join(stylesDir, "bare-values.baseline.json");

describe("bare value ratchet", () => {
  it("rejects_new_bare_values", () => {
    const current = collectBareValues(stylesDir);
    if (process.env.UPDATE_BARE_VALUES === "1") {
      fs.writeFileSync(
        baselinePath,
        `${JSON.stringify(current, null, 2)}\n`,
        "utf8",
      );
      return;
    }

    const baseline = JSON.parse(
      fs.readFileSync(baselinePath, "utf8"),
    ) as string[];
    const allowed = new Set(baseline);
    const added = current.filter((key) => !allowed.has(key));

    expect(added).toEqual([]);
  });

  it("ui_css_uses_tokens", () => {
    const current = collectBareValues(stylesDir);
    const uiBareValues = current.filter((key) =>
      key.startsWith("components/ui.css|"),
    );

    expect(uiBareValues).toEqual([]);
  });

  it("tracks_transition_and_animation_longhands", () => {
    expect(shouldTrack("transition-delay", "200ms")).toBe(true);
    expect(shouldTrack("animation-delay", "150ms")).toBe(true);
    expect(shouldTrack("padding", "0 calc(2px + 2px)")).toBe(false);
  });
});
