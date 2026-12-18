// @vitest-environment node
import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  VISUAL_PAGES,
  VISUAL_THEMES,
  VISUAL_VIEWPORTS,
  baselineDir,
  visualMatrix,
} from "../e2e/visual/matrix";

describe("视觉基线矩阵", () => {
  it("matrix_has_42_unique_baselines", () => {
    const matrix = visualMatrix();

    expect(matrix).toHaveLength(42);
    expect(new Set(matrix.map((entry) => entry.file)).size).toBe(42);
    expect(new Set(matrix.map((entry) => entry.page.name)).size).toBe(
      VISUAL_PAGES.length,
    );
    expect(VISUAL_PAGES).toHaveLength(7);
    expect(VISUAL_THEMES).toEqual(["light", "dark", "midnight"]);
    expect(VISUAL_VIEWPORTS).toHaveLength(2);

    for (const entry of matrix) {
      expect(entry.file).toBe(
        `${entry.page.name}-${entry.theme}-${entry.viewport.name}.png`,
      );
      expect(entry.path).toBe(entry.page.path);
    }

    expect(matrix.map((entry) => entry.file)).toContain("room-dark-narrow.png");
  });

  it("committed_baselines_cover_matrix", () => {
    const missing: string[] = [];
    const invalid: string[] = [];
    const pngSignature = "89504e470d0a1a0a";

    for (const { file } of visualMatrix()) {
      const fullPath = path.join(baselineDir, file);
      if (!fs.existsSync(fullPath) || fs.statSync(fullPath).size === 0) {
        missing.push(file);
        continue;
      }
      const header = fs.readFileSync(fullPath).subarray(0, 8).toString("hex");
      if (header !== pngSignature) {
        invalid.push(file);
      }
    }

    expect(missing).toEqual([]);
    expect(invalid).toEqual([]);
  });
});
