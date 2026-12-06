/** Helpers UI Phase A — inbox de propositions / autonomie. */

export type AutonomyLevel = "L0" | "L1" | "L2";

export type ProposalConfidence = "high" | "medium" | "low";

export type ProposalStatus =
  | "open"
  | "snoozed"
  | "accepted"
  | "dismissed"
  | "auto_applied";

export type ProposalDomain =
  | "import"
  | "billing"
  | "hr"
  | "deadline"
  | "integrity"
  | string;

export interface Proposal {
  id: number;
  type: string;
  title: string;
  rationale: string;
  rationaleDetail: string | null;
  impact: Record<string, unknown>;
  confidence: ProposalConfidence | string;
  status: ProposalStatus | string;
  provenance: string;
  provenanceKey: string;
  domain: ProposalDomain;
  payload: Record<string, unknown>;
  navTarget: string | null;
  riskIfIgnored: string | null;
  snoozeUntil: string | null;
  dismissReason: string | null;
  resolvedAt: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface LedgerHealth {
  draftCount: number;
  postedCount: number;
  pendingImports: number;
  bilanEcartCents: number;
  ok: boolean;
}

export interface ProposalInbox {
  autonomyLevel: AutonomyLevel | string;
  proposals: Proposal[];
  health: LedgerHealth;
  autoAppliedCount: number;
}

export const AUTONOMY_OPTIONS: {
  level: AutonomyLevel;
  label: string;
  blurb: string;
}[] = [
  {
    level: "L0",
    label: "Observateur",
    blurb: "Détecte et alerte — n’écrit rien sans vous.",
  },
  {
    level: "L1",
    label: "Conseiller (recommandé)",
    blurb: "Propose des actions ; zéro écriture / envoi sans votre OK.",
  },
  {
    level: "L2",
    label: "Exécutant contrôlé",
    blurb:
      "Auto-applique le faible risque (VTE postée, OD paie draft, import haute confiance → écriture postée). Jamais si OCR basse.",
  },
];

export function isAutonomyLevel(v: string): v is AutonomyLevel {
  return v === "L0" || v === "L1" || v === "L2";
}

export function autonomyLabel(level: string): string {
  return AUTONOMY_OPTIONS.find((o) => o.level === level)?.label ?? level;
}

/** Confiance OCR numérique → libellé (aligné backend). */
export function ocrConfidenceLabel(score: number): ProposalConfidence {
  if (score >= 0.72) return "high";
  if (score >= 0.45) return "medium";
  return "low";
}

export function confidenceLabelFr(c: string): string {
  switch (c) {
    case "high":
      return "Haute";
    case "medium":
      return "Moyenne";
    case "low":
      return "Basse";
    default:
      return c;
  }
}

export function domainLabelFr(domain: string): string {
  switch (domain) {
    case "import":
      return "Import";
    case "bank":
      return "Banque";
    case "billing":
      return "Commercial";
    case "hr":
      return "Paie";
    case "deadline":
      return "Échéance";
    case "integrity":
      return "Intégrité";
    case "advice":
      return "Conseil";
    default:
      return domain;
  }
}

/**
 * Libellé du bouton primaire Accueil — honnête sur l’effet réel.
 * Import comptable : Accepter = poster (HITL), pas « brouillon ».
 */
export function acceptActionLabelFr(p: Proposal): string {
  if (p.type === "purge_non_comptable") {
    return "Purger non-comptable";
  }
  if (p.type === "match_bank") {
    return "Lettrer banque (HITL)";
  }
  if (p.type === "issue_reminder") {
    return "PDF relance (HITL)";
  }
  if (p.type === "bank_balance_ecart") {
    return "Prendre en compte (HITL)";
  }
  if (p.type === "einvoice_queue") {
    return "Préparer e-facture";
  }
  if (p.type === "prepare_is") return "Préparer IS";
  if (p.type === "prepare_liasse") return "Préparer liasse";
  if (p.type === "prepare_cfe") return "Préparer CFE";
  if (p.type === "prepare_cvae") return "Préparer CVAE";
  if (p.type === "prepare_ca3") return "Préparer CA3";
  if (p.type === "prepare_dsn") return "Préparer DSN";
  if (p.domain === "import") {
    const docType =
      (typeof p.impact.docType === "string" && p.impact.docType) ||
      (typeof p.payload.docType === "string" && p.payload.docType) ||
      "";
    if (docType === "customer_quote") return "Purger devis parasite";
    if (docType === "customer_order") return "Confirmer → créer la commande";
    const journal =
      (typeof p.impact.journalCode === "string" && p.impact.journalCode) ||
      "";
    return journal
      ? `Confirmer & poster ${journal}`
      : "Confirmer & poster";
  }
  if (p.type === "post_entry") return "Poster";
  return "Accepter";
}

/**
 * Priorise 3–7 propositions pour le cockpit Accueil.
 * Intégrité et OCR basse d’abord, puis import / commercial / paie / échéances.
 */
export function prioritizeProposals(
  proposals: Proposal[],
  limit = 7,
): Proposal[] {
  const open = proposals.filter(
    (p) => p.status === "open" || p.status === "snoozed",
  );
  const rank = (p: Proposal): number => {
    const domainRank: Record<string, number> = {
      integrity: 0,
      import: 1,
      bank: 2,
      billing: 3,
      hr: 4,
      deadline: 5,
      advice: 6,
    };
    const confRank: Record<string, number> = {
      low: 0,
      medium: 1,
      high: 2,
    };
    return (
      (domainRank[p.domain] ?? 5) * 10 + (confRank[p.confidence] ?? 3)
    );
  };
  return [...open].sort((a, b) => rank(a) - rank(b)).slice(0, Math.max(3, limit));
}

export function previewProposalInbox(): ProposalInbox {
  const now = new Date().toISOString();
  return {
    autonomyLevel: "L1",
    autoAppliedCount: 0,
    health: {
      draftCount: 2,
      postedCount: 12,
      pendingImports: 1,
      bilanEcartCents: 0,
      ok: true,
    },
    proposals: [
      {
        id: 1,
        type: "create_entry_draft",
        title: "Importer facture fournisseur (ACH) « facture-fourn-042.pdf »",
        rationale:
          "Pièce en revue — facture fournisseur (ACH), journal ACH, tiers « BTP Loire ». Accepter poste l’écriture ACH (HITL) — pas un brouillon silencieux. Ne jamais mélanger factures clients (VTE) et fournisseurs (ACH).",
        rationaleDetail: "Vérifiez le régime TVA avant validation.",
        impact: {
          htCents: 120_000,
          ocrConfidence: 0.81,
          docType: "supplier_invoice",
          journalCode: "ACH",
          side: "supplier",
        },
        confidence: "high",
        status: "open",
        provenance: "Import document — facture fournisseur (ACH)",
        provenanceKey: "import:1",
        domain: "import",
        payload: { documentImportId: 1 },
        navTarget: "import-docs",
        riskIfIgnored:
          "Facture fournisseur hors ledger : charges / TVA déductible non comptabilisées (ne pas confondre avec une vente VTE).",
        snoozeUntil: null,
        dismissReason: null,
        resolvedAt: null,
        createdAt: now,
        updatedAt: now,
      },
      {
        id: 2,
        type: "post_entry",
        title: "Valider l’écriture VTE — F2026-0012",
        rationale:
          "Facture émise pour Client Demo (1 200,00 € TTC) : brouillon VTE prêt à poster.",
        rationaleDetail: null,
        impact: { ttcCents: 120_000, journal: "VTE" },
        confidence: "high",
        status: "open",
        provenance: "Facturation — posting VTE",
        provenanceKey: "invoice_post:2",
        domain: "billing",
        payload: { invoiceId: 2, entryId: 9, action: "post" },
        navTarget: "factures",
        riskIfIgnored:
          "Le chiffre d’affaires reste en brouillon : états et TVA incomplets.",
        snoozeUntil: null,
        dismissReason: null,
        resolvedAt: null,
        createdAt: now,
        updatedAt: now,
      },
      {
        id: 3,
        type: "prepare_ca3",
        title: "Préparer la CA3 mensuelle",
        rationale: "Échéance indicative au 19 — brouillon CA3 dans TVA & tiers.",
        rationaleDetail: "Échéance indicative : 2026-12-19",
        impact: { dueDate: "2026-12-19", severity: "soon" },
        confidence: "medium",
        status: "open",
        provenance: "Calendrier déclaratif",
        provenanceKey: "deadline:tva-ca3-m-2026-12-19",
        domain: "deadline",
        payload: { kind: "tva" },
        navTarget: "tva",
        riskIfIgnored:
          "Échéance légale : ignorez seulement avec un report daté.",
        snoozeUntil: null,
        dismissReason: null,
        resolvedAt: null,
        createdAt: now,
        updatedAt: now,
      },
    ],
  };
}

/** Date AAAA-MM-JJ + n jours (calendaire simple). */
export function addDaysYmd(ymd: string, days: number): string {
  const [y, m, d] = ymd.split("-").map(Number);
  const dt = new Date(y, m - 1, d + days);
  const yy = dt.getFullYear();
  const mm = String(dt.getMonth() + 1).padStart(2, "0");
  const dd = String(dt.getDate()).padStart(2, "0");
  return `${yy}-${mm}-${dd}`;
}

export function todayYmd(): string {
  const dt = new Date();
  const yy = dt.getFullYear();
  const mm = String(dt.getMonth() + 1).padStart(2, "0");
  const dd = String(dt.getDate()).padStart(2, "0");
  return `${yy}-${mm}-${dd}`;
}
