import {
  draftLinesToInput,
  emptyDraftLine,
  legalMentionsFor,
  summarizeQuoteLines,
  type DraftLine,
} from "./quotes";
import type {
  BillingVatMode,
  CreateInvoiceInput,
  FiscalYear,
  Invoice,
  InvoiceKind,
  InvoiceStatus,
} from "../../lib/types";

export const INVOICE_KIND_LABELS: Record<InvoiceKind, string> = {
  standard: "Facture",
  deposit: "Acompte",
  balance: "Solde",
  credit_note: "Avoir",
};

export const INVOICE_STATUS_LABELS: Record<InvoiceStatus, string> = {
  draft: "Brouillon",
  issued: "Émise",
  sent: "Envoyée",
  partially_paid: "Partiellement payée",
  paid: "Payée",
  cancelled: "Annulée",
};

export function kindLabel(kind: string): string {
  return INVOICE_KIND_LABELS[kind as InvoiceKind] ?? kind;
}

export function statusLabel(status: string): string {
  return INVOICE_STATUS_LABELS[status as InvoiceStatus] ?? status;
}

/** Facture émise/envoyée sans paiement : éligible à la dévalidation. */
export function canUnvalidateInvoice(
  inv: Pick<Invoice, "status" | "paidCents">,
): boolean {
  return (
    (inv.status === "issued" || inv.status === "sent") && inv.paidCents === 0
  );
}

/** Libellé léger pour les factures issues d’un import PDF client. */
export function invoiceSourceHint(source?: string | null): string | null {
  return source === "import" ? "Import" : null;
}

export function isImportedInvoice(inv: Pick<Invoice, "source">): boolean {
  return inv.source === "import";
}

/**
 * Facture liée à une pièce importée : correctible même si payée
 * (tiers, montants/TVA, dates, classification) via le panneau Pièce.
 */
export function canEditImportedInvoice(
  inv: Pick<Invoice, "source" | "documentImportId" | "status">,
): boolean {
  if (inv.status === "cancelled") return false;
  return isImportedInvoice(inv) || inv.documentImportId != null;
}

/** @deprecated alias — préférer `canEditImportedInvoice`. */
export function canEditInvoicePieceDate(
  inv: Pick<Invoice, "source" | "documentImportId" | "status">,
): boolean {
  return canEditImportedInvoice(inv);
}

/** Marqueur d’erreur backend : confirmation HITL resync VTE requise. */
export const IMPORTED_INVOICE_HITL_RESYNC = "HITL_RESYNC_VTE_REQUIS";

export function needsImportedInvoiceLedgerConfirm(error: unknown): boolean {
  return String(error).includes(IMPORTED_INVOICE_HITL_RESYNC);
}

/**
 * Visibilité Factures pour un exercice :
 * - non payées : toujours visibles (recouvrement multi-exercices)
 * - payées : uniquement si `issueDate` dans [startDate, endDate]
 */
export function invoiceVisibleForExercice(
  inv: Pick<Invoice, "status" | "issueDate">,
  fy: Pick<FiscalYear, "startDate" | "endDate">,
): boolean {
  if (inv.status !== "paid") return true;
  const d = inv.issueDate?.trim() ?? "";
  if (!d) return false;
  return d >= fy.startDate && d <= fy.endDate;
}

/** Filtre client (aperçu / tests) — miroir de `list_invoices_for_exercice`. */
export function filterInvoicesForExercice<T extends Pick<Invoice, "status" | "issueDate">>(
  invoices: T[],
  fy: Pick<FiscalYear, "startDate" | "endDate">,
): T[] {
  return invoices.filter((inv) => invoiceVisibleForExercice(inv, fy));
}

export function defaultAccountForKind(kind: InvoiceKind | string): string {
  return kind === "deposit" ? "4191" : "706";
}

/**
 * Échéance par défaut « 45 j fin de mois » :
 * fin du mois de la date de facture, puis + 45 jours.
 * Ex. 15/03 → 31/03 + 45 j → 15/05.
 */
export function defaultInvoiceDueDate(issueDate: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(issueDate.trim());
  if (!m) return "";
  const year = Number(m[1]);
  const month = Number(m[2]); // 1–12
  if (!year || month < 1 || month > 12) return "";
  // Date.UTC(y, month, 0) avec month 1–12 = dernier jour du mois civil.
  const due = new Date(Date.UTC(year, month, 0));
  due.setUTCDate(due.getUTCDate() + 45);
  return due.toISOString().slice(0, 10);
}

export function invoiceToDraftLines(inv: Invoice): DraftLine[] {
  return inv.lines.map((l) => ({
    key: `i-${l.id}`,
    label: l.label,
    description: l.description ?? "",
    quantity: (l.quantityMilli / 1000).toString(),
    unit: l.unit,
    unitPriceEuros: (l.unitPriceCents / 100).toFixed(2),
    vatRateBp: l.vatRateBp,
    vatCode: l.vatCode ?? "",
    accountNumber: l.accountNumber,
  }));
}

export function buildInvoiceCreateInput(opts: {
  kind: InvoiceKind;
  thirdPartyId: number;
  parentInvoiceId?: number | null;
  quoteId?: number | null;
  issueDate: string;
  dueDate: string;
  serviceDate: string;
  vatMode: BillingVatMode;
  notes: string;
  purchaseOrderNumber?: string;
  lines: DraftLine[];
  parseEuros: (s: string) => number;
}): CreateInvoiceInput {
  const lines = draftLinesToInput(opts.lines, opts.parseEuros).map((l) => ({
    ...l,
    accountNumber:
      l.accountNumber.trim() || defaultAccountForKind(opts.kind),
    analyticCode: null as string | null,
  }));
  return {
    kind: opts.kind,
    thirdPartyId: opts.thirdPartyId,
    quoteId: opts.quoteId ?? null,
    parentInvoiceId: opts.parentInvoiceId ?? null,
    issueDate: opts.issueDate,
    dueDate: opts.dueDate.trim() || null,
    serviceDate: opts.serviceDate.trim() || null,
    vatMode: opts.vatMode,
    notes: opts.notes.trim() || null,
    legalMentions: legalMentionsFor(opts.vatMode) || null,
    purchaseOrderNumber: opts.purchaseOrderNumber?.trim() || null,
    lines,
  };
}

export function summarizeInvoiceDraft(
  lines: DraftLine[],
  vatMode: BillingVatMode | string,
  parseEuros: (s: string) => number,
) {
  return summarizeQuoteLines(draftLinesToInput(lines, parseEuros), vatMode);
}

export { emptyDraftLine };

/** Aperçu navigateur (`?preview=factures`). */
export function previewInvoices(): Invoice[] {
  const now = "2026-04-01T10:00:00Z";
  return [
    {
      id: 1,
      number: null,
      kind: "standard",
      thirdPartyId: 3,
      thirdPartyCode: "C001",
      thirdPartyName: "Client Gamma",
      quoteId: null,
      parentInvoiceId: null,
      status: "draft",
      issueDate: "2026-04-01",
      dueDate: "2026-06-14",
      serviceDate: "2026-03-28",
      htCents: 120_000,
      vatCents: 24_000,
      ttcCents: 144_000,
      paidCents: 0,
      vatMode: "normale",
      vatCode: "T20C",
      einvoiceProfile: "none",
      einvoiceStatus: "local_only",
      entryId: null,
      pdfPath: null,
      facturxPath: null,
      notes: "Maintenance annuelle détection",
      legalMentions: null,
      purchaseOrderNumber: "BC-DEMO-2026",
      createdAt: now,
      updatedAt: now,
      source: "native",
      documentImportId: null,
      lines: [
        {
          id: 1,
          invoiceId: 1,
          lineNo: 1,
          label: "Contrat maintenance annuelle",
          description: "Visites périodiques + rapport",
          quantityMilli: 1000,
          unit: "u",
          unitPriceCents: 120_000,
          htCents: 120_000,
          vatRateBp: 2000,
          vatCode: "T20C",
          accountNumber: "706",
          analyticCode: null,
        },
      ],
    },
    {
      id: 2,
      number: "2026-03-0001",
      kind: "standard",
      thirdPartyId: 3,
      thirdPartyCode: "C001",
      thirdPartyName: "Client Gamma",
      quoteId: 1,
      parentInvoiceId: null,
      status: "issued",
      issueDate: "2026-03-15",
      dueDate: "2026-04-15",
      serviceDate: null,
      htCents: 302_000,
      vatCents: 60_400,
      ttcCents: 362_400,
      paidCents: 0,
      vatMode: "normale",
      vatCode: "T20C",
      einvoiceProfile: "none",
      einvoiceStatus: "local_only",
      entryId: 42,
      pdfPath: null,
      facturxPath: null,
      notes: "Depuis devis 2026-03-0001",
      legalMentions: null,
      purchaseOrderNumber: null,
      createdAt: now,
      updatedAt: now,
      source: "native",
      documentImportId: null,
      lines: [
        {
          id: 2,
          invoiceId: 2,
          lineNo: 1,
          label: "Centrale détection addressable",
          description:
            "Fourniture centrale + boucles adressables\nMise en service incluse",
          quantityMilli: 1000,
          unit: "u",
          unitPriceCents: 250_000,
          htCents: 250_000,
          vatRateBp: 2000,
          vatCode: "T20C",
          accountNumber: "707",
          analyticCode: null,
        },
        {
          id: 3,
          invoiceId: 2,
          lineNo: 2,
          label: "Main d'œuvre pose",
          description: "Pose et câblage sur site",
          quantityMilli: 8000,
          unit: "h",
          unitPriceCents: 6_500,
          htCents: 52_000,
          vatRateBp: 2000,
          vatCode: "T20C",
          accountNumber: "706",
          analyticCode: null,
        },
      ],
    },
    {
      id: 3,
      number: "FAC-EXT-88",
      kind: "standard",
      thirdPartyId: 3,
      thirdPartyCode: "C001",
      thirdPartyName: "Client Gamma",
      quoteId: null,
      parentInvoiceId: null,
      status: "issued",
      issueDate: "2026-03-10",
      dueDate: null,
      serviceDate: null,
      htCents: 10_000,
      vatCents: 2_000,
      ttcCents: 12_000,
      paidCents: 0,
      vatMode: "normale",
      vatCode: "T20C",
      einvoiceProfile: "none",
      einvoiceStatus: "local_only",
      entryId: 77,
      pdfPath: null,
      facturxPath: null,
      notes: "Import document #12",
      legalMentions: null,
      purchaseOrderNumber: null,
      createdAt: now,
      updatedAt: now,
      source: "import",
      documentImportId: 12,
      lines: [
        {
          id: 4,
          invoiceId: 3,
          lineNo: 1,
          label: "Import FAC-EXT-88",
          description: "Facture client importée (autre logiciel)",
          quantityMilli: 1000,
          unit: "u",
          unitPriceCents: 10_000,
          htCents: 10_000,
          vatRateBp: 2000,
          vatCode: "T20C",
          accountNumber: "706",
          analyticCode: null,
        },
      ],
    },
    {
      id: 4,
      number: "FAC-2024-12",
      kind: "standard",
      thirdPartyId: 4,
      thirdPartyCode: "C002",
      thirdPartyName: "Client Delta",
      quoteId: null,
      parentInvoiceId: null,
      status: "paid",
      issueDate: "2024-11-20",
      dueDate: "2025-01-04",
      serviceDate: null,
      htCents: 50_000,
      vatCents: 10_000,
      ttcCents: 60_000,
      paidCents: 60_000,
      vatMode: "normale",
      vatCode: "T20C",
      einvoiceProfile: "none",
      einvoiceStatus: "local_only",
      entryId: 90,
      pdfPath: null,
      facturxPath: null,
      notes: "Import document #20",
      legalMentions: null,
      purchaseOrderNumber: null,
      createdAt: now,
      updatedAt: now,
      source: "import",
      documentImportId: 20,
      lines: [
        {
          id: 5,
          invoiceId: 4,
          lineNo: 1,
          label: "Import FAC-2024-12",
          description: "Facture client importée (autre logiciel)",
          quantityMilli: 1000,
          unit: "u",
          unitPriceCents: 50_000,
          htCents: 50_000,
          vatRateBp: 2000,
          vatCode: "T20C",
          accountNumber: "706",
          analyticCode: null,
        },
      ],
    },
  ];
}
