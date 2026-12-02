/**
 * Import documents — registre extensible (facture fournisseur, client, devis,
 * commande, frais, tickets, relevés → écriture journal postée après revue humaine ;
 * devis / commande → fiche Commercial sans écriture).
 *
 * Pour ajouter un type : 1) classifier Rust, 2) entrée DOC_TYPE_REGISTRY,
 * 3) template de lignes (buildProposedLines + Rust) si posting, 4) flags.
 */

import {
  buildGuidedLines,
  defaultJournalForGuided,
  FRAIS_HT_ACCOUNT,
  type GuidedVatMode,
} from "./guidedEntry";
import type { EntryLineInput } from "./types";

export type DocumentDocType =
  | "supplier_invoice"
  | "customer_invoice"
  | "customer_quote"
  | "customer_order"
  | "expense_receipt"
  | "bank_statement"
  | "ticket"
  | "unknown";

export type DocumentImportStatus =
  | "pending_review"
  | "confirmed"
  | "discarded";

export type BankDirection = "debit" | "credit";

export type DocumentExtraction = {
  rawTextPreview?: string;
  extractionMethod?: string;
  docType?: string;
  confidence?: number;
  issueDate?: string | null;
  invoiceNumber?: string | null;
  supplierName?: string | null;
  supplierSiret?: string | null;
  matchedThirdPartyId?: number | null;
  matchedThirdPartyCode?: string | null;
  matchedThirdPartyName?: string | null;
  htCents?: number | null;
  vatCents?: number | null;
  ttcCents?: number | null;
  rateBp?: number | null;
  vatMode?: GuidedVatMode | string | null;
  vatCode?: string | null;
  htAccount?: string | null;
  counterpartAccount?: string | null;
  journalCode?: string | null;
  bankDirection?: BankDirection | string | null;
  reverseCharge?: boolean;
  /** Indice OCR/PDF : le document ressemble à un avoir (sélection manuelle en revue). */
  creditNoteHint?: boolean;
  postingSupported?: boolean;
  notes?: string;
  confirmedDocType?: string;
  confirmedHtCents?: number;
  confirmedVatMode?: string;
  confirmedEntryId?: number;
  confirmedEcritureNum?: string;
  confirmedInvoiceId?: number;
  confirmedQuoteId?: number;
  confirmedQuoteNumber?: string;
  confirmedOrderId?: number;
  confirmedOrderNumber?: string;
  confirmedIsCreditNote?: boolean;
};

export type DocumentImport = {
  id: number;
  docType: DocumentDocType | string;
  sourceFileName: string;
  storedPath: string;
  mimeType: string | null;
  extractionMethod: string;
  extraction: DocumentExtraction;
  confidence: number;
  status: DocumentImportStatus | string;
  entryId: number | null;
  /** Facture client créée à la confirmation (Encaisser). */
  invoiceId?: number | null;
  /** Devis client créé à la confirmation (Commercial → Devis). */
  quoteId?: number | null;
  /** Commande client créée à la confirmation (Commercial → Commandes). */
  orderId?: number | null;
  createdAt: string;
  confirmedAt: string | null;
  sourceFingerprint?: string | null;
  sourceOriginPath?: string | null;
};

/**
 * File Import affichée : uniquement `pending_review`.
 * Une pièce validée (confirmed) ou supprimée (discarded / purge Hector)
 * doit disparaître immédiatement — pas de section « Traités ».
 */
export function activeImportQueue(docs: DocumentImport[]): DocumentImport[] {
  return docs.filter((d) => d.status === "pending_review");
}

/**
 * Après validation ou suppression d’un id : reste de la file + prochain à ouvrir.
 * Le « prochain » est le voisin **au même index** (item suivant dans la liste),
 * sinon le précédent si on était en bas — jamais un jump vers le haut de file
 * (remaining[0]) sauf si l’item retiré était déjà en tête.
 */
export function removeFromImportQueue(
  docs: DocumentImport[],
  removedId: number,
): { remaining: DocumentImport[]; next: DocumentImport | null } {
  const queue = activeImportQueue(docs);
  const idx = queue.findIndex((d) => d.id === removedId);
  const remaining = queue.filter((d) => d.id !== removedId);
  if (idx < 0) {
    return { remaining, next: remaining[0] ?? null };
  }
  // Après filtre, l’ancien idx+1 glisse à `idx` ; si dernier, prendre idx-1.
  const next = remaining[idx] ?? remaining[idx - 1] ?? null;
  return { remaining, next };
}

/** Contenu binaire renvoyé par `read_document_import_file` (aperçu revue). */
export type DocumentImportFileData = {
  fileName: string;
  mimeType: string;
  base64: string;
  byteLen: number;
};

export type ConfirmDocumentImportInput = {
  docType: string;
  entryDate: string;
  pieceRef: string;
  label: string;
  journalCode: string;
  htCents: number;
  vatCents?: number | null;
  rateBp: number;
  vatMode: string;
  vatCode: string;
  htAccount: string;
  counterpartAccount?: string | null;
  bankDirection?: string | null;
  thirdPartyId?: number | null;
  createSupplierName?: string | null;
  createSupplierCode?: string | null;
  createSupplierSiret?: string | null;
  /** Avoir / credit note — inverse les lignes ACH/VTE. */
  isCreditNote?: boolean;
};

export type DocTypeMeta = {
  id: DocumentDocType;
  label: string;
  shortHelp: string;
  /** Crée une écriture journal à la confirmation. */
  postingSupported: boolean;
  /** Crée une fiche Commercial → Devis (sans écriture). */
  createsQuote?: boolean;
  /** Crée une fiche Commercial → Commandes (sans écriture). */
  createsOrder?: boolean;
  defaultJournal: string;
  /** Compte HT / produit / contrepartie mouvement (relevé). */
  defaultHtAccount: string;
  defaultCounterpart: string;
  partyKind: "supplier" | "customer" | "none";
  partyRequired: boolean;
  comingSoonHint?: string;
};

/** Confirmable = écriture journal ou fiche commerciale (devis / commande). */
export function confirmSupported(meta: DocTypeMeta): boolean {
  return (
    meta.postingSupported ||
    meta.createsQuote === true ||
    meta.createsOrder === true
  );
}

/** Registre typé — extension = ajouter une entrée + template. */
export const DOC_TYPE_REGISTRY: DocTypeMeta[] = [
  {
    id: "supplier_invoice",
    label: "Facture fournisseur",
    shortHelp:
      "Achat : charge + TVA déductible (ou autoliquidation BTP) + fournisseur 401 → journal ACH.",
    postingSupported: true,
    defaultJournal: "ACH",
    defaultHtAccount: "606",
    defaultCounterpart: "401",
    partyKind: "supplier",
    partyRequired: true,
  },
  {
    id: "customer_invoice",
    label: "Facture client",
    shortHelp: "Vente : produit + TVA collectée + client 411 → journal VTE.",
    postingSupported: true,
    defaultJournal: "VTE",
    defaultHtAccount: "706",
    defaultCounterpart: "411",
    partyKind: "customer",
    partyRequired: true,
  },
  {
    id: "customer_quote",
    label: "Devis client (non importable)",
    shortHelp:
      "Devis PDF externe : ne s’importe plus. Créez le devis dans Commercial → Devis. Purgez via Hector (anti-réimport).",
    postingSupported: false,
    createsQuote: false,
    defaultJournal: "DEV",
    defaultHtAccount: "706",
    defaultCounterpart: "411",
    partyKind: "customer",
    partyRequired: true,
  },
  {
    id: "customer_order",
    label: "Commande client",
    shortHelp:
      "Bon de commande / commande PDF → fiche Commercial / Commandes (numéro externe). Aucune écriture comptable.",
    postingSupported: false,
    createsOrder: true,
    defaultJournal: "CMD",
    defaultHtAccount: "706",
    defaultCounterpart: "411",
    partyKind: "customer",
    partyRequired: true,
  },
  {
    id: "expense_receipt",
    label: "Note de frais / reçu",
    shortHelp:
      "Frais : charge 625 + TVA ; contrepartie 401 (ACH) ou banque/caisse (OD).",
    postingSupported: true,
    defaultJournal: "ACH",
    defaultHtAccount: FRAIS_HT_ACCOUNT,
    defaultCounterpart: "401",
    partyKind: "supplier",
    partyRequired: false,
  },
  {
    id: "bank_statement",
    label: "Relevé bancaire",
    shortHelp:
      "OFX/CSV multi-lignes → lettrage unitaire dans Banque (HITL). PDF : un mouvement saisi → brouillon BQ.",
    postingSupported: true,
    defaultJournal: "BQ",
    defaultHtAccount: "471",
    defaultCounterpart: "512",
    partyKind: "none",
    partyRequired: false,
  },
  {
    id: "ticket",
    label: "Ticket de caisse",
    shortHelp: "Petit ticket commerçant → frais OD (caisse 530) ou ACH si 401.",
    postingSupported: true,
    defaultJournal: "OD",
    defaultHtAccount: FRAIS_HT_ACCOUNT,
    defaultCounterpart: "530",
    partyKind: "supplier",
    partyRequired: false,
  },
  {
    id: "unknown",
    label: "Type inconnu — à préciser",
    shortHelp: "Confiance trop basse : choisissez le type avant de confirmer.",
    postingSupported: false,
    defaultJournal: "OD",
    defaultHtAccount: "606",
    defaultCounterpart: "401",
    partyKind: "none",
    partyRequired: false,
    comingSoonHint: "Indiquez le type détecté manuellement pour proposer une écriture.",
  },
];

export function docTypeMeta(id: string): DocTypeMeta {
  return (
    DOC_TYPE_REGISTRY.find((d) => d.id === id) ??
    DOC_TYPE_REGISTRY.find((d) => d.id === "unknown")!
  );
}

export function confidenceLabel(confidence: number): string {
  if (confidence >= 0.75) return "Élevée";
  if (confidence >= 0.45) return "Moyenne — vérifiez";
  return "Faible — complètez à la main";
}

export function centsToEuroInput(cents: number | null | undefined): string {
  if (cents == null || Number.isNaN(cents)) return "";
  return (cents / 100).toFixed(2).replace(".", ",");
}

export type ReviewFormState = {
  docType: string;
  entryDate: string;
  pieceRef: string;
  label: string;
  journalCode: string;
  htStr: string;
  vatStr: string;
  rateBp: number;
  vatMode: GuidedVatMode;
  vatCode: string;
  htAccount: string;
  counterpartAccount: string;
  bankDirection: BankDirection;
  thirdPartyId: number | null;
  createSupplierName: string;
  createSupplierCode: string;
  createSupplierSiret: string;
  /** Avoir (note de crédit) — factures fournisseur / client uniquement. */
  isAvoir: boolean;
};

/** Types sur lesquels le bascule Avoir a un sens comptable. */
export function creditNoteApplicable(docType: string): boolean {
  return docType === "supplier_invoice" || docType === "customer_invoice";
}

function defaultLabel(
  docType: string,
  piece: string,
  party: string,
  isAvoir = false,
): string {
  const meta = docTypeMeta(docType);
  const kind = isAvoir
    ? docType === "customer_invoice"
      ? "avoir client"
      : docType === "supplier_invoice"
        ? "avoir fournisseur"
        : "avoir"
    : meta.label.toLowerCase();
  if (piece) return `Import ${kind} ${piece}`;
  if (party) return `Import ${kind} ${party}`;
  return `Import ${kind}`;
}

export function formFromImport(doc: DocumentImport): ReviewFormState {
  const x = doc.extraction ?? {};
  const meta = docTypeMeta(doc.docType);
  const vatMode = (x.vatMode as GuidedVatMode) || (meta.id === "bank_statement" ? "sans" : "normale");
  const ht = x.htCents ?? null;
  const vat = x.vatCents ?? null;
  const party = x.matchedThirdPartyName || x.supplierName || "";
  const counterpart =
    x.counterpartAccount || meta.defaultCounterpart || "401";
  const saleDoc =
    doc.docType === "customer_invoice" ||
    doc.docType === "customer_quote" ||
    doc.docType === "customer_order";
  const applicable = creditNoteApplicable(doc.docType);
  // Sélection manuelle obligatoire : l’indice PDF (`creditNoteHint`) n’auto-coche pas.
  // Après confirmation, on restaure l’état confirmé pour l’affichage.
  const isAvoir =
    applicable &&
    (doc.status === "confirmed"
      ? x.confirmedIsCreditNote === true
      : false);
  // Date de comptabilisation = date sur la pièce (OCR). Jamais la date d’import :
  // si l’OCR rate, le champ reste vide → saisie obligatoire avant Confirmer.
  const pieceDate = (x.issueDate || "").trim();
  return {
    docType: doc.docType || "supplier_invoice",
    entryDate: pieceDate,
    pieceRef: x.invoiceNumber || "",
    label: defaultLabel(doc.docType, x.invoiceNumber || "", party, isAvoir),
    journalCode: x.journalCode || meta.defaultJournal || "ACH",
    htStr: centsToEuroInput(ht),
    vatStr: centsToEuroInput(vat),
    rateBp: x.rateBp ?? 2000,
    vatMode,
    vatCode:
      x.vatCode ||
      (saleDoc
        ? "T20C"
        : doc.docType === "bank_statement"
          ? "TEX"
          : "T20D"),
    htAccount: x.htAccount || meta.defaultHtAccount,
    counterpartAccount: counterpart,
    bankDirection: (x.bankDirection as BankDirection) || "debit",
    thirdPartyId: x.matchedThirdPartyId ?? null,
    createSupplierName: x.matchedThirdPartyId ? "" : x.supplierName || "",
    createSupplierCode: "",
    createSupplierSiret: x.supplierSiret || "",
    isAvoir,
  };
}

/** Applique les défauts compte / journal quand l’utilisateur change de type. */
export function applyDocTypeDefaults(form: ReviewFormState, docType: string): ReviewFormState {
  const meta = docTypeMeta(docType);
  const saleDoc =
    docType === "customer_invoice" ||
    docType === "customer_quote" ||
    docType === "customer_order";
  const vatMode: GuidedVatMode =
    docType === "bank_statement"
      ? "sans"
      : saleDoc && form.vatMode === "autoliquidation_sous_traitance"
        ? "normale"
        : docType === "supplier_invoice" && form.vatMode === "autoliquidation_chantier"
          ? "normale"
          : form.vatMode === "autoliquidation_sous_traitance" &&
              (docType === "expense_receipt" || docType === "ticket")
            ? "normale"
            : form.vatMode;
  const vatCode =
    saleDoc
      ? vatMode === "sans" || vatMode === "autoliquidation_chantier"
        ? vatMode === "sans"
          ? "TEX"
          : form.vatCode || "T20C"
        : "T20C"
      : docType === "bank_statement"
        ? "TEX"
        : vatMode === "autoliquidation_sous_traitance"
          ? "T20R"
          : vatMode === "sans"
            ? "TEX"
            : "T20D";
  const isAvoir = creditNoteApplicable(docType) ? form.isAvoir : false;
  return {
    ...form,
    docType,
    journalCode: meta.defaultJournal,
    htAccount:
      docType === "supplier_invoice" && vatMode === "autoliquidation_sous_traitance"
        ? "604"
        : meta.defaultHtAccount,
    counterpartAccount: meta.defaultCounterpart,
    vatMode,
    vatCode,
    bankDirection: form.bankDirection || "debit",
    isAvoir,
  };
}

function reverseProposedLines(lines: EntryLineInput[]): EntryLineInput[] {
  return lines.map((l) => ({
    ...l,
    debitCents: l.creditCents,
    creditCents: l.debitCents,
  }));
}

function parseHtCents(htStr: string): number {
  return Math.round(
    Number(String(htStr).replace(/\s/g, "").replace(",", ".")) * 100,
  );
}

/** Aperçu des lignes proposées (miroir des templates Rust / saisie guidée). */
export function buildProposedLines(form: ReviewFormState): EntryLineInput[] {
  const meta = docTypeMeta(form.docType);
  if (!meta.postingSupported) return [];
  const htCents = parseHtCents(form.htStr);
  if (!Number.isFinite(htCents) || htCents <= 0) return [];

  const asAvoir =
    form.isAvoir && creditNoteApplicable(form.docType);

  if (form.docType === "supplier_invoice") {
    const lines = buildGuidedLines({
      kind: "achat",
      htAccount: form.htAccount || "606",
      htCents,
      vatMode: form.vatMode,
      vatCode: form.vatCode,
      rateBp: form.vatMode === "sans" ? 0 : form.rateBp,
      counterpartAccount: "401",
      thirdPartyId: form.thirdPartyId,
    }).lines;
    return asAvoir ? reverseProposedLines(lines) : lines;
  }

  if (form.docType === "customer_invoice") {
    const mode =
      form.vatMode === "autoliquidation_chantier" ? form.vatMode : form.vatMode;
    const lines = buildGuidedLines({
      kind: "vente",
      htAccount: form.htAccount || "706",
      htCents,
      vatMode: mode,
      vatCode: form.vatCode,
      rateBp:
        form.vatMode === "sans" || form.vatMode === "autoliquidation_chantier"
          ? 0
          : form.rateBp,
      counterpartAccount: "411",
      thirdPartyId: form.thirdPartyId,
    }).lines;
    return asAvoir ? reverseProposedLines(lines) : lines;
  }

  if (form.docType === "expense_receipt" || form.docType === "ticket") {
    const counterpart = form.counterpartAccount || meta.defaultCounterpart;
    return buildGuidedLines({
      kind: "frais",
      htAccount: form.htAccount || FRAIS_HT_ACCOUNT,
      htCents,
      vatMode: form.vatMode === "normale" ? "normale" : "sans",
      vatCode: form.vatCode,
      rateBp: form.vatMode === "normale" ? form.rateBp : 0,
      counterpartAccount: counterpart,
      thirdPartyId: counterpart.startsWith("401") ? form.thirdPartyId : null,
    }).lines;
  }

  if (form.docType === "bank_statement") {
    const bank = (form.counterpartAccount || "512").startsWith("512")
      ? form.counterpartAccount || "512"
      : "512";
    const other =
      form.htAccount && !form.htAccount.startsWith("512")
        ? form.htAccount
        : "471";
    if (form.bankDirection === "credit") {
      return [
        {
          accountNumber: bank,
          debitCents: htCents,
          creditCents: 0,
          vatCode: null,
          thirdPartyId: null,
        },
        {
          accountNumber: other,
          debitCents: 0,
          creditCents: htCents,
          vatCode: null,
          thirdPartyId: form.thirdPartyId,
        },
      ];
    }
    return [
      {
        accountNumber: other,
        debitCents: htCents,
        creditCents: 0,
        vatCode: null,
        thirdPartyId: form.thirdPartyId,
      },
      {
        accountNumber: bank,
        debitCents: 0,
        creditCents: htCents,
        vatCode: null,
        thirdPartyId: null,
      },
    ];
  }

  return [];
}

export function suggestedJournal(form: ReviewFormState): string {
  if (form.docType === "expense_receipt" || form.docType === "ticket") {
    return defaultJournalForGuided("frais", form.counterpartAccount || "401");
  }
  return docTypeMeta(form.docType).defaultJournal;
}

export function toConfirmInput(
  form: ReviewFormState,
  htCents: number,
  vatCents: number | null,
): ConfirmDocumentImportInput {
  return {
    docType: form.docType,
    entryDate: form.entryDate,
    pieceRef: form.pieceRef,
    label: form.label,
    journalCode: form.journalCode || suggestedJournal(form),
    htCents,
    vatCents,
    rateBp: form.rateBp,
    vatMode: form.vatMode,
    vatCode: form.vatCode,
    htAccount: form.htAccount,
    counterpartAccount: form.counterpartAccount || null,
    bankDirection:
      form.docType === "bank_statement" ? form.bankDirection : null,
    thirdPartyId: form.thirdPartyId,
    createSupplierName: form.thirdPartyId
      ? null
      : form.createSupplierName || null,
    createSupplierCode: form.thirdPartyId
      ? null
      : form.createSupplierCode || null,
    createSupplierSiret: form.thirdPartyId
      ? null
      : form.createSupplierSiret || null,
    isCreditNote:
      form.isAvoir && creditNoteApplicable(form.docType) ? true : false,
  };
}

/** Aperçu navigateur (`?preview`) sans backend Tauri. */
export function previewDocumentImports(): DocumentImport[] {
  const pendingExtras: DocumentImport[] = [
    {
      id: 4,
      docType: "expense_receipt",
      sourceFileName: "note-frais-peage.jpg",
      storedPath: "/preview/imports/note-frais-peage.jpg",
      mimeType: "image/jpeg",
      extractionMethod: "manual",
      extraction: {
        issueDate: "2026-03-18",
        supplierName: "APRR",
        htCents: 1_250,
        vatCents: 250,
        ttcCents: 1_500,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20D",
        htAccount: "625",
        counterpartAccount: "401",
        journalCode: "OD",
        postingSupported: true,
        notes: "Note de frais — vérifiez le règlement.",
      },
      confidence: 0.55,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-18T09:00:00Z",
      confirmedAt: null,
    },
    {
      id: 5,
      docType: "supplier_invoice",
      sourceFileName: "FA-2026-0110-outillage.pdf",
      storedPath: "/preview/imports/FA-2026-0110-outillage.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-20",
        invoiceNumber: "FA-2026-0110",
        supplierName: "OUTILLAGE PRO",
        htCents: 45_000,
        vatCents: 9_000,
        ttcCents: 54_000,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20D",
        htAccount: "606",
        counterpartAccount: "401",
        journalCode: "ACH",
        postingSupported: true,
      },
      confidence: 0.88,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-20T11:00:00Z",
      confirmedAt: null,
    },
    {
      id: 6,
      docType: "customer_invoice",
      sourceFileName: "brouillon-client-acme.pdf",
      storedPath: "/preview/imports/brouillon-client-acme.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-21",
        invoiceNumber: "FC-2026-008",
        supplierName: "ACME SAS",
        htCents: 80_000,
        vatCents: 16_000,
        ttcCents: 96_000,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20C",
        htAccount: "706",
        counterpartAccount: "411",
        journalCode: "VTE",
        postingSupported: true,
        notes: "Facture client — confirmation → Factures (Encaisser).",
      },
      confidence: 0.8,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-21T14:00:00Z",
      confirmedAt: null,
    },
    {
      id: 7,
      docType: "ticket",
      sourceFileName: "ticket-station-service.pdf",
      storedPath: "/preview/imports/ticket-station-service.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-22",
        supplierName: "Station Total",
        htCents: 5_833,
        vatCents: 1_167,
        ttcCents: 7_000,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20D",
        htAccount: "625",
        counterpartAccount: "512",
        journalCode: "OD",
        postingSupported: true,
      },
      confidence: 0.66,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-22T08:30:00Z",
      confirmedAt: null,
    },
    {
      id: 8,
      docType: "supplier_invoice",
      sourceFileName: "FA-sous-traitance-volt.pdf",
      storedPath: "/preview/imports/FA-sous-traitance-volt.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-24",
        invoiceNumber: "ST-778",
        supplierName: "VOLT ELEC",
        htCents: 120_000,
        vatMode: "autoliquidation_sous_traitance",
        vatCode: "T20R",
        htAccount: "604",
        counterpartAccount: "401",
        journalCode: "ACH",
        postingSupported: true,
        notes: "Autoliquidation sous-traitance — vérifiez le régime TVA.",
      },
      confidence: 0.74,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-24T16:00:00Z",
      confirmedAt: null,
    },
    {
      id: 9,
      docType: "expense_receipt",
      sourceFileName: "resto-chantier.png",
      storedPath: "/preview/imports/resto-chantier.png",
      mimeType: "image/png",
      extractionMethod: "manual",
      extraction: {
        issueDate: "2026-03-25",
        supplierName: "Le Bistrot du Port",
        htCents: 3_800,
        vatCents: 380,
        ttcCents: 4_180,
        rateBp: 1000,
        vatMode: "normale",
        vatCode: "T10D",
        htAccount: "625",
        counterpartAccount: "530",
        journalCode: "OD",
        postingSupported: true,
      },
      confidence: 0.48,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-25T12:45:00Z",
      confirmedAt: null,
    },
    {
      id: 10,
      docType: "bank_statement",
      sourceFileName: "releve-avril-extrait.pdf",
      storedPath: "/preview/imports/releve-avril-extrait.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-04-02",
        invoiceNumber: "REL-04",
        htCents: 9_500,
        vatMode: "sans",
        vatCode: "TEX",
        htAccount: "471",
        counterpartAccount: "512",
        journalCode: "BQ",
        bankDirection: "credit",
        postingSupported: true,
      },
      confidence: 0.71,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-04-02T10:00:00Z",
      confirmedAt: null,
    },
  ];

  return [
    {
      id: 1,
      docType: "supplier_invoice",
      sourceFileName: "FA-2026-0042-delta.pdf",
      storedPath: "/preview/imports/FA-2026-0042-delta.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-15",
        invoiceNumber: "FA-2026-0042",
        supplierName: "FOURNITURES DELTA SAS",
        supplierSiret: "12345678900012",
        htCents: 10_000,
        vatCents: 2_000,
        ttcCents: 12_000,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20D",
        htAccount: "606",
        counterpartAccount: "401",
        journalCode: "ACH",
        postingSupported: true,
        confidence: 0.82,
        notes: "Aperçu — vérifiez avant confirmation.",
        rawTextPreview:
          "FOURNITURES DELTA SAS\nFACTURE N° FA-2026-0042\nTotal TTC 120,00",
      },
      confidence: 0.82,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-15T10:00:00Z",
      confirmedAt: null,
    },
    {
      id: 2,
      docType: "ticket",
      sourceFileName: "ticket-boulangerie.pdf",
      storedPath: "/preview/imports/ticket-boulangerie.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-16",
        supplierName: "Boulangerie du Parc",
        htCents: 417,
        vatCents: 83,
        ttcCents: 500,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20D",
        htAccount: "625",
        counterpartAccount: "530",
        journalCode: "OD",
        postingSupported: true,
        notes: "Ticket — contrepartie caisse 530 par défaut.",
        rawTextPreview: "TICKET DE CAISSE\nCB ****1234\nTotal 5,00",
      },
      confidence: 0.7,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-16T10:00:00Z",
      confirmedAt: null,
    },
    {
      id: 3,
      docType: "bank_statement",
      sourceFileName: "releve-mars.pdf",
      storedPath: "/preview/imports/releve-mars.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2026-03-31",
        invoiceNumber: "REL-03",
        htCents: 15_000,
        vatMode: "sans",
        vatCode: "TEX",
        htAccount: "471",
        counterpartAccount: "512",
        journalCode: "BQ",
        bankDirection: "debit",
        postingSupported: true,
        notes:
          "Relevé PDF : un mouvement saisi ici. OFX/CSV multi-lignes → lettrage unitaire dans Banque (HITL).",
        rawTextPreview: "RELEVÉ DE COMPTE\nIBAN FR76…\nNouveau solde",
      },
      confidence: 0.78,
      status: "pending_review",
      entryId: null,
      createdAt: "2026-03-31T10:00:00Z",
      confirmedAt: null,
    },
    ...pendingExtras,
    {
      id: 13,
      docType: "customer_order",
      sourceFileName: "commande-BC-2024-0088.pdf",
      storedPath: "/preview/imports/commande-BC-2024-0088.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2024-07-01",
        invoiceNumber: "BC-2024-0088",
        supplierName: "ACME SAS",
        htCents: 80_000,
        vatCents: 16_000,
        ttcCents: 96_000,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20C",
        htAccount: "706",
        counterpartAccount: "411",
        journalCode: "CMD",
        postingSupported: false,
        notes:
          "Commande détectée : à la confirmation, une fiche Commercial → Commandes sera créée (numéro externe conservé). Aucune écriture comptable.",
        rawTextPreview:
          "BON DE COMMANDE N° BC-2024-0088\nCommande client\nTotal TTC 960,00",
      },
      confidence: 0.82,
      status: "pending_review",
      entryId: null,
      orderId: null,
      createdAt: "2024-07-01T10:00:00Z",
      confirmedAt: null,
    },
    {
      id: 12,
      docType: "customer_quote",
      sourceFileName: "devis-D-2024-0012.pdf",
      storedPath: "/preview/imports/devis-D-2024-0012.pdf",
      mimeType: "application/pdf",
      extractionMethod: "pdf_text",
      extraction: {
        issueDate: "2024-06-01",
        invoiceNumber: "D-2024-0012",
        supplierName: "ACME SAS",
        htCents: 120_000,
        vatCents: 24_000,
        ttcCents: 144_000,
        rateBp: 2000,
        vatMode: "normale",
        vatCode: "T20C",
        htAccount: "706",
        counterpartAccount: "411",
        journalCode: "DEV",
        postingSupported: false,
        notes:
          "Devis détecté : à la confirmation, une fiche Commercial → Devis sera créée (numéro externe conservé). Aucune écriture comptable.",
        rawTextPreview:
          "DEVIS N° D-2024-0012\nProposition commerciale\nTotal TTC 1 440,00",
      },
      confidence: 0.8,
      status: "pending_review",
      entryId: null,
      quoteId: null,
      createdAt: "2024-06-01T10:00:00Z",
      confirmedAt: null,
    },
    // Pas d’entrée `confirmed` : la file Import n’affiche que pending_review.
  ];
}
