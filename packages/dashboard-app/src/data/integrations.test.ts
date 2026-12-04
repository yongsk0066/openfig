import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import integrationOptions from "./integrations";

const publicIntegrationsDir = path.resolve(import.meta.dirname, "../../public/images/integrations");

it("ships matching 224x224 icon PNG and header SVG assets for every integration card", () => {
  const items = integrationOptions.flatMap((section) => section.properties);
  expect(items.length).toBeGreaterThan(0);

  for (const item of items) {
    const [, integrationId] = item.id.split(".");
    expect(integrationId).toBeTruthy();

    const svgPath = path.join(publicIntegrationsDir, "bg", `${integrationId}.svg`);
    const pngPath = path.join(publicIntegrationsDir, "icons", `${integrationId}.png`);

    expect(existsSync(svgPath), `missing bg/${integrationId}.svg`).toBe(true);
    expect(existsSync(pngPath), `missing icons/${integrationId}.png`).toBe(true);

    const svg = readFileSync(svgPath, "utf8");
    expect(svg).toContain("<svg");

    const png = readFileSync(pngPath);
    // PNG signature + IHDR width/height at byte offsets 16..24
    expect(png.subarray(0, 8)).toEqual(
      Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    );
    expect(png.readUInt32BE(16)).toBe(224);
    expect(png.readUInt32BE(20)).toBe(224);
  }
});
