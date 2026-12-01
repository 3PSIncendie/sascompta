import { describe, expect, it } from "vitest";
import {
  buildInvoiceCreateInput,
  canUnvalidateInvoice,
  defaultAccountForKind,
  defaultInvoiceDueDate,
  emptyDraftLine,
  invoiceSourceHint,
  isImportedInvoice,
  kindLabel,
  previewInvoices,
  statusLabel,
} from "./invoices";

describe("billing invoices helpers", () => {
  it("labels FR", () => {
    expect(kindLabel("deposit")).toBe("Acompte");
    expect(kindLabel("credit_note")).toBe("Avoir");
    expect(statusLabel("issued")).toBe("Émise");
  });

  it("canUnvalidateInvoice — émise/envoyée sans paiement", () => {
    expect(
      canUnvalidateInvoice({ status: "issued", paidCents: 0 }),
    ).toBe(true);
    expect(canUnvalidateInvoice({ status: "sent", paidCents: 0 })).toBe(true);
    expect(
      canUnvalidateInvoice({ status: "issued", paidCents: 100 }),
    ).toBe(false);
    expect(
      canUnvalidateInvoice({ status: "paid", paidCents: 0 }),
    ).toBe(false);
    expect(
      canUnvalidateInvoice({ status: "draft", paidCents: 0 }),
    ).toBe(false);
  });

  it("repère les factures importées", () => {
    expect(invoiceSourceHint("import")).toBe("Import");
    expect(invoiceSourceHint("native")).toBeNull();
    expect(isImportedInvoice({ source: "import" })).toBe(true);
    expect(isImportedInvoice({ source: "native" })).toBe(false);
    expect(previewInvoices().some((i) => i.source === "import")).toBe(true);
  });

  it("compte 4191 pour acompte", () => {
    expect(defaultAccountForKind("deposit")).toBe("4191");
    expect(defaultAccountForKind("standard")).toBe("706");
  });

  it("defaultInvoiceDueDate = 45 j fin de mois", () => {
    // 15/03 → 31/03 + 45 → 15/05
    expect(defaultInvoiceDueDate("2026-03-15")).toBe("2026-05-15");
    // 01/04 → 30/04 + 45 → 14/06
    expect(defaultInvoiceDueDate("2026-04-01")).toBe("2026-06-14");
    expect(defaultInvoiceDueDate("2026-12-20")).toBe("2027-02-14");
    expect(defaultInvoiceDueDate("2026-02-10")).toBe("2026-04-14");
    expect(defaultInvoiceDueDate("")).toBe("");
    expect(defaultInvoiceDueDate("nope")).toBe("");
  });

  it("buildInvoiceCreateInput", () => {
    const line = emptyDraftLine(2000, "T20C");
    line.label = "Prestation";
    line.quantity = "1";
    line.unitPriceEuros = "100";
    const input = buildInvoiceCreateInput({
      kind: "standard",
      thirdPartyId: 3,
      issueDate: "2026-04-01",
      dueDate: "2026-06-14",
      serviceDate: "",
      vatMode: "normale",
      notes: "",
      lines: [line],
      parseEuros: (s) => Math.round(Number(s.replace(",", ".")) * 100),
    });
    expect(input.kind).toBe("standard");
    expect(input.lines[0].htCents).toBe(10_000);
    expect(input.dueDate).toBe("2026-06-14");
  });
});
