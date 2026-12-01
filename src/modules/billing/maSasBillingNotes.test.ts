import { describe, expect, it } from "vitest";
import { workspaceWithBillingNotes } from "./maSasBillingNotes";
import type { WorkspaceInfo } from "../../lib/types";

const base: WorkspaceInfo = {
  path: "/tmp/demo.sascompta",
  organization: {
    id: 1,
    name: "Demo SAS",
    siren: "123456782",
    siret: null,
    legalForm: "SAS",
    vatRegime: "reel_mensuel",
    address: null,
    capitalCents: 1000,
    invoiceBillingNotes: null,
  },
  fiscalYear: {
    id: 1,
    label: "2026",
    startDate: "2026-01-01",
    endDate: "2026-12-31",
    status: "open",
  },
  profile: { id: 1, displayName: "Dirigeant" },
};

describe("maSasBillingNotes", () => {
  it("persiste la note permanente avec la fiche société", () => {
    const next = workspaceWithBillingNotes(
      base,
      { name: "Atelier SAS", capitalCents: 5000 },
      "  Paiement à 45 jours fin de mois.  ",
    );
    expect(next.organization.name).toBe("Atelier SAS");
    expect(next.organization.capitalCents).toBe(5000);
    expect(next.organization.invoiceBillingNotes).toBe(
      "Paiement à 45 jours fin de mois.",
    );
  });

  it("efface la note permanente si le textarea est vide", () => {
    const seeded = workspaceWithBillingNotes(base, {}, "Ancienne note");
    const cleared = workspaceWithBillingNotes(seeded, {}, "   ");
    expect(cleared.organization.invoiceBillingNotes).toBeNull();
  });
});
