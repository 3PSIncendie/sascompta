import { describe, expect, it } from "vitest";
import {
  acceptActionLabelFr,
  addDaysYmd,
  AUTONOMY_OPTIONS,
  confidenceLabelFr,
  domainLabelFr,
  isAutonomyLevel,
  ocrConfidenceLabel,
  prioritizeProposals,
  previewProposalInbox,
  type Proposal,
} from "./proposals";

function stub(partial: Partial<Proposal> & Pick<Proposal, "id" | "domain" | "confidence">): Proposal {
  return {
    type: "post_entry",
    title: "t",
    rationale: "r",
    rationaleDetail: null,
    impact: {},
    status: "open",
    provenance: "p",
    provenanceKey: `k-${partial.id}`,
    payload: {},
    navTarget: null,
    riskIfIgnored: null,
    snoozeUntil: null,
    dismissReason: null,
    resolvedAt: null,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    ...partial,
  };
}

describe("proposals helpers", () => {
  it("maps OCR scores to confidence labels", () => {
    expect(ocrConfidenceLabel(0.9)).toBe("high");
    expect(ocrConfidenceLabel(0.72)).toBe("high");
    expect(ocrConfidenceLabel(0.5)).toBe("medium");
    expect(ocrConfidenceLabel(0.2)).toBe("low");
  });

  it("validates autonomy L0–L2 only", () => {
    expect(isAutonomyLevel("L1")).toBe(true);
    expect(isAutonomyLevel("L3")).toBe(false);
    expect(AUTONOMY_OPTIONS).toHaveLength(3);
  });

  it("prioritizes integrity and low confidence first", () => {
    const ranked = prioritizeProposals(
      [
        stub({ id: 1, domain: "deadline", confidence: "high" }),
        stub({ id: 2, domain: "billing", confidence: "high" }),
        stub({ id: 3, domain: "import", confidence: "low" }),
        stub({ id: 4, domain: "integrity", confidence: "high" }),
        stub({ id: 5, domain: "hr", confidence: "medium" }),
      ],
      7,
    );
    expect(ranked.map((p) => p.id)).toEqual([4, 3, 2, 5, 1]);
  });

  it("caps cockpit list and keeps at least open items", () => {
    const many = Array.from({ length: 12 }, (_, i) =>
      stub({ id: i + 1, domain: "billing", confidence: "high" }),
    );
    expect(prioritizeProposals(many, 7)).toHaveLength(7);
  });

  it("labels domains and confidence in French", () => {
    expect(domainLabelFr("import")).toBe("Import");
    expect(confidenceLabelFr("low")).toBe("Basse");
  });

  it("accept label for import means post, not draft", () => {
    expect(
      acceptActionLabelFr(
        stub({
          id: 1,
          domain: "import",
          confidence: "high",
          type: "create_entry_draft",
          impact: { docType: "supplier_invoice", journalCode: "ACH" },
        }),
      ),
    ).toBe("Confirmer & poster ACH");
    expect(
      acceptActionLabelFr(
        stub({
          id: 2,
          domain: "import",
          confidence: "medium",
          type: "create_entry_draft",
          impact: { docType: "customer_quote" },
        }),
      ),
    ).toBe("Purger devis parasite");
    expect(
      acceptActionLabelFr(
        stub({ id: 3, domain: "billing", confidence: "high", type: "post_entry" }),
      ),
    ).toBe("Poster");
    expect(
      acceptActionLabelFr(
        stub({ id: 4, domain: "deadline", confidence: "high", type: "prepare_ca3" }),
      ),
    ).toBe("Préparer CA3");
    expect(
      acceptActionLabelFr(
        stub({
          id: 5,
          domain: "import",
          confidence: "high",
          type: "purge_non_comptable",
        }),
      ),
    ).toBe("Purger non-comptable");
    expect(
      acceptActionLabelFr(
        stub({
          id: 6,
          domain: "bank",
          confidence: "high",
          type: "bank_balance_ecart",
        }),
      ),
    ).toBe("Prendre en compte (HITL)");
    expect(
      acceptActionLabelFr(
        stub({
          id: 7,
          domain: "billing",
          confidence: "medium",
          type: "issue_reminder",
        }),
      ),
    ).toBe("PDF relance (HITL)");
  });

  it("preview inbox is ready for browser mode", () => {
    const inbox = previewProposalInbox();
    expect(inbox.autonomyLevel).toBe("L1");
    expect(inbox.proposals.length).toBeGreaterThanOrEqual(3);
    expect(inbox.health.ok).toBe(true);
  });

  it("adds calendar days", () => {
    expect(addDaysYmd("2026-12-01", 7)).toBe("2026-12-08");
  });
});
