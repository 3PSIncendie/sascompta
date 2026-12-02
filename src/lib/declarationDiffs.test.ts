import { describe, expect, it } from "vitest";
import {
  activeDeclarationDossiers,
  collectMissingPieces,
  dossierKindForDeadline,
  formatDeclarationDiff,
  matchDossierForDeadline,
  previewDeclarationDossiers,
} from "./declarationDiffs";
import type { DeclarationDossier } from "./types";

const base: DeclarationDossier = {
  id: 1,
  kind: "ca3",
  periodKey: "2026-11",
  periodFrom: "2026-11-01",
  periodTo: "2026-11-30",
  dueDate: "2026-12-19",
  status: "prepared",
  checklist: [],
  summary: {},
  missing: [],
  createdAt: "",
  updatedAt: "",
};

describe("formatDeclarationDiff", () => {
  it("formats CA3 net delta with previous period", () => {
    const label = formatDeclarationDiff({
      ...base,
      diff: {
        previousPeriodKey: "2026-10",
        previousNetCents: 10_000,
        currentNetCents: 12_000,
        deltaNetCents: 2_000,
      },
    });
    expect(label).toContain("2026-10");
    expect(label).toContain("Δ");
    expect(label).toMatch(/20,00/);
  });

  it("formats social employer charges delta", () => {
    const label = formatDeclarationDiff({
      ...base,
      kind: "social",
      diff: {
        previousPeriodKey: "2026-10",
        deltaEmployerChargesCents: -500,
        deltaNetCents: 100,
      },
    });
    expect(label).toContain("charges patronales");
    expect(label).toContain("Δ net");
  });

  it("formats closing resultat delta", () => {
    const label = formatDeclarationDiff({
      ...base,
      kind: "closing",
      diff: { deltaResultatCents: 1_500, previousPeriodKey: "2024" },
    });
    expect(label).toContain("Δ résultat");
    expect(label).toContain("2024");
  });

  it("returns null without usable delta", () => {
    expect(formatDeclarationDiff({ ...base, diff: null })).toBeNull();
    expect(formatDeclarationDiff({ ...base, diff: {} })).toBeNull();
  });
});

describe("collectMissingPieces / match", () => {
  it("aggregates missing across active dossiers", () => {
    const dossiers = previewDeclarationDossiers();
    const missing = collectMissingPieces(dossiers);
    expect(missing.length).toBeGreaterThanOrEqual(2);
    expect(missing.some((m) => m.dossierKind === "ca3")).toBe(true);
    expect(missing.some((m) => m.navTarget === "paie")).toBe(true);
  });

  it("skips dismissed dossiers", () => {
    const missing = collectMissingPieces([
      {
        ...base,
        status: "dismissed",
        missing: [{ code: "X", label: "gone", navTarget: "tva" }],
      },
    ]);
    expect(missing).toHaveLength(0);
  });

  it("maps deadline kinds and matches dossiers", () => {
    expect(dossierKindForDeadline("tva")).toBe("ca3");
    expect(dossierKindForDeadline("dsn")).toBe("social");
    expect(dossierKindForDeadline("depot")).toBe("closing");
    expect(dossierKindForDeadline("einvoice")).toBe("einvoice");
    expect(dossierKindForDeadline("is")).toBe("is");
    expect(dossierKindForDeadline("liasse")).toBe("liasse");
    expect(dossierKindForDeadline("cfe")).toBe("cfe");
    expect(dossierKindForDeadline("cvae")).toBe("cvae");

    const dossiers = previewDeclarationDossiers();
    const hit = matchDossierForDeadline(dossiers, "tva", "2026-12-19");
    expect(hit?.kind).toBe("ca3");
    expect(activeDeclarationDossiers(dossiers)).toHaveLength(3);
    expect(matchDossierForDeadline(dossiers, "is", "2026-12-15")?.kind).toBe(
      "is",
    );
  });
});
