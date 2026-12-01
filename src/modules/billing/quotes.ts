import { computeVatCents } from "../../lib/guidedEntry";
import type {
  BillingVatMode,
  CreateQuoteInput,
  Quote,
  QuoteLine,
  QuoteLineInput,
  QuoteStatus,
  VatCode,
} from "../../lib/types";

export const QUOTE_STATUS_LABELS: Record<QuoteStatus, string> = {
  draft: "Brouillon",
  sent: "Envoyé",
  accepted: "Validé",
  refused: "Refusé",
  expired: "Expiré",
  invoiced: "Facturé",
};

/** Modifiable tant que le document reste un devis (avant facturation / clôture). */
export function isQuoteEditable(status: QuoteStatus | string): boolean {
  return status === "draft" || status === "sent" || status === "accepted";
}

export function quoteSourceHint(source?: string | null): string | null {
  return source === "import" ? "Import" : null;
}

export function isImportedQuote(q: Pick<Quote, "source">): boolean {
  return q.source === "import";
}

export const BILLING_VAT_MODE_OPTIONS: {
  id: BillingVatMode;
  label: string;
  help: string;
}[] = [
  {
    id: "normale",
    label: "TVA classique",
    help: "TVA collectée au taux des lignes.",
  },
  {
    id: "sans",
    label: "Sans TVA",
    help: "Franchise / exonération / hors champ.",
  },
  {
    id: "autoliquidation_chantier",
    label: "Autoliquidation chantier (art. 283)",
    help: "Travaux BTP HT — le client assujetti reverse la TVA.",
  },
];

/** Direction des codes TVA compatibles avec le régime document. */
export function vatDirectionForBillingMode(
  vatMode: BillingVatMode | string,
): VatCode["direction"] {
  if (vatMode === "sans") return "exempt";
  if (vatMode === "autoliquidation_chantier") return "reverse";
  return "collected";
}

/** Codes TVA proposés sur les lignes pour un régime donné. */
export function vatCodesForBillingMode(
  vatMode: BillingVatMode | string,
  codes: VatCode[],
): VatCode[] {
  const direction = vatDirectionForBillingMode(vatMode);
  return codes.filter((c) => c.active !== false && c.direction === direction);
}

/**
 * Code TVA par défaut pour un régime (préfère 20 % si disponible).
 * Utilisé pour les nouvelles lignes et le remappage hors régime.
 */
export function defaultVatCodeForBillingMode(
  vatMode: BillingVatMode | string,
  codes: VatCode[],
  preferredRateBp = 2000,
): VatCode | null {
  const allowed = vatCodesForBillingMode(vatMode, codes);
  if (!allowed.length) return null;
  return (
    allowed.find((c) => c.rateBp === preferredRateBp) ?? allowed[0] ?? null
  );
}

/**
 * Aligne les lignes sur le régime TVA :
 * - conserve une ligne dont le code est déjà autorisé (override utilisateur) ;
 * - sinon tente un code du même taux dans le nouveau régime ;
 * - sinon applique le défaut du régime.
 */
export function syncDraftLinesToVatMode(
  lines: DraftLine[],
  vatMode: BillingVatMode | string,
  codes: VatCode[],
): DraftLine[] {
  const allowed = vatCodesForBillingMode(vatMode, codes);
  if (!allowed.length) return lines;
  const fallback =
    allowed.find((c) => c.rateBp === 2000) ?? allowed[0]!;
  const byCode = new Map(allowed.map((c) => [c.code, c]));

  return lines.map((line) => {
    const current = byCode.get(line.vatCode);
    if (current) {
      return {
        ...line,
        vatCode: current.code,
        vatRateBp: current.rateBp,
      };
    }
    const sameRate =
      allowed.find((c) => c.rateBp === line.vatRateBp) ?? fallback;
    return {
      ...line,
      vatCode: sameRate.code,
      vatRateBp: sameRate.rateBp,
    };
  });
}

/** Régime document initial selon le régime société (franchise → sans TVA). */
export function defaultBillingVatModeForOrg(
  vatRegime: string | null | undefined,
): BillingVatMode {
  const r = (vatRegime ?? "").toLowerCase();
  if (r.includes("franchise")) return "sans";
  return "normale";
}

export function emptyDraftLineForVatMode(
  vatMode: BillingVatMode | string,
  codes: VatCode[],
  accountNumber = "706",
): DraftLine {
  const def = defaultVatCodeForBillingMode(vatMode, codes);
  if (def) {
    return { ...emptyDraftLine(def.rateBp, def.code), accountNumber };
  }
  if (vatMode === "sans") {
    return { ...emptyDraftLine(0, "TEX"), accountNumber };
  }
  if (vatMode === "autoliquidation_chantier") {
    return { ...emptyDraftLine(2000, "T20R"), accountNumber };
  }
  return { ...emptyDraftLine(2000, "T20C"), accountNumber };
}

export function legalMentionsFor(vatMode: BillingVatMode | string): string {
  switch (vatMode) {
    case "autoliquidation_chantier":
      return "TVA due par le preneur — autoliquidation (art. 283 du CGI). Montant HT facturé ; le client assujetti reverse la TVA.";
    case "sans":
      return "Opération sans TVA (franchise en base / exonération / hors champ).";
    default:
      return "";
  }
}

export function lineHtCents(
  quantityMilli: number,
  unitPriceCents: number,
): number {
  return Math.round((quantityMilli * unitPriceCents) / 1000);
}

export function quoteLineVatCents(
  vatMode: BillingVatMode | string,
  htCents: number,
  rateBp: number,
): number {
  if (vatMode !== "normale") return 0;
  return computeVatCents(htCents, rateBp);
}

export function summarizeQuoteLines(
  lines: QuoteLineInput[],
  vatMode: BillingVatMode | string,
): { htCents: number; vatCents: number; ttcCents: number } {
  let htCents = 0;
  let vatCents = 0;
  for (const line of lines) {
    const ht =
      line.htCents && line.htCents > 0
        ? line.htCents
        : lineHtCents(line.quantityMilli, line.unitPriceCents);
    htCents += ht;
    vatCents += quoteLineVatCents(vatMode, ht, line.vatRateBp);
  }
  return { htCents, vatCents, ttcCents: htCents + vatCents };
}

export type DraftLine = {
  key: string;
  /** Titre de ligne (affiché en gras sur PDF / UI). */
  label: string;
  /** Détails multi-ligne sous le titre (optionnel). */
  description: string;
  quantity: string;
  unit: string;
  unitPriceEuros: string;
  vatRateBp: number;
  vatCode: string;
  accountNumber: string;
};

export function emptyDraftLine(rateBp = 2000, vatCode = "T20C"): DraftLine {
  return {
    key: `l-${Math.random().toString(36).slice(2, 9)}`,
    label: "",
    description: "",
    quantity: "1",
    unit: "u",
    unitPriceEuros: "",
    vatRateBp: rateBp,
    vatCode,
    accountNumber: "706",
  };
}

export function draftLinesToInput(
  lines: DraftLine[],
  parseEuros: (s: string) => number,
): QuoteLineInput[] {
  return lines
    .filter((l) => l.label.trim())
    .map((l) => {
      const qty = Number(String(l.quantity).replace(",", ".")) || 0;
      const quantityMilli = Math.max(1, Math.round(qty * 1000));
      const unitPriceCents = parseEuros(l.unitPriceEuros);
      const description = l.description.trim() || null;
      return {
        label: l.label.trim(),
        description,
        quantityMilli,
        unit: l.unit.trim() || "u",
        unitPriceCents,
        htCents: lineHtCents(quantityMilli, unitPriceCents),
        vatRateBp: l.vatRateBp,
        vatCode: l.vatCode || null,
        accountNumber: l.accountNumber.trim() || "706",
      };
    });
}

export function quoteToDraftLines(quote: Quote): DraftLine[] {
  return quote.lines.map((l: QuoteLine) => ({
    key: `q-${l.id}`,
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

export function buildCreateInput(opts: {
  thirdPartyId: number;
  issueDate: string;
  validUntil: string;
  vatMode: BillingVatMode;
  notes: string;
  lines: DraftLine[];
  parseEuros: (s: string) => number;
}): CreateQuoteInput {
  const lines = draftLinesToInput(opts.lines, opts.parseEuros);
  return {
    thirdPartyId: opts.thirdPartyId,
    issueDate: opts.issueDate,
    validUntil: opts.validUntil.trim() || null,
    vatMode: opts.vatMode,
    notes: opts.notes.trim() || null,
    legalMentions: legalMentionsFor(opts.vatMode) || null,
    lines,
  };
}

/** Données d’aperçu navigateur (`?preview`). */
export function previewQuotes(): Quote[] {
  const now = "2026-03-01T10:00:00Z";
  return [
    {
      id: 1,
      number: "2026-03-0001",
      thirdPartyId: 3,
      thirdPartyCode: "C001",
      thirdPartyName: "Client Gamma",
      status: "sent",
      issueDate: "2026-03-01",
      validUntil: "2026-03-31",
      currency: "EUR",
      htCents: 302_000,
      vatCents: 60_400,
      ttcCents: 362_400,
      vatMode: "normale",
      notes: "Installation détection incendie — atelier",
      legalMentions: null,
      createdAt: now,
      updatedAt: now,
      source: "native",
      lines: [
        {
          id: 1,
          quoteId: 1,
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
        },
        {
          id: 2,
          quoteId: 1,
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
        },
      ],
    },
  ];
}
