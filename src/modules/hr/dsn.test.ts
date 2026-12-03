import { describe, expect, it } from "vitest";
import {
  DSN_ASSISTED_SCHEMA,
  confirmDsnEnrichedExport,
  parseDsnChecklistJson,
  previewDsnExportFallback,
} from "./dsn";

describe("dsn assisted helpers", () => {
  it("parses checklist json", () => {
    const items = parseDsnChecklistJson(
      JSON.stringify([
        { code: "SIREN", label: "SIREN", ok: true },
        { code: "VALIDATED", label: "Validés", ok: false },
      ]),
    );
    expect(items).toHaveLength(2);
    expect(items[0]?.code).toBe("SIREN");
    expect(parseDsnChecklistJson("nope")).toEqual([]);
  });

  it("builds preview fallback", () => {
    const p = previewDsnExportFallback("2026-03");
    expect(p.schema).toBe(DSN_ASSISTED_SCHEMA);
    expect(p.periodYm).toBe("2026-03");
    expect(p.checklist.some((c) => c.code === "DISCLAIMER")).toBe(true);
  });

  it("confirm returns boolean", () => {
    expect(typeof confirmDsnEnrichedExport("2026-03")).toBe("boolean");
  });
});
