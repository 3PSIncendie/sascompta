/** Diffs & pièces manquantes des dossiers déclaratifs (Phase C4). */

import { formatEuros } from "./money";
import type {
  DeclarationDossier,
  MissingPiece,
  NavId,
} from "./types";
import type { DeadlineKind } from "./deadlines";

export type DossierKind =
  | "ca3"
  | "social"
  | "closing"
  | "einvoice"
  | "is"
  | "liasse"
  | "cfe"
  | "cvae";

export function dossierKindLabel(kind: string): string {
  switch (kind) {
    case "ca3":
      return "CA3";
    case "social":
      return "Social / DSN";
    case "closing":
      return "Clôture / greffe";
    case "einvoice":
      return "E-facture / PDP";
    case "is":
      return "Acompte IS";
    case "liasse":
      return "Liasse / solde IS";
    case "cfe":
      return "CFE";
    case "cvae":
      return "CVAE";
    default:
      return kind;
  }
}

export function dossierKindNav(kind: string): NavId {
  switch (kind) {
    case "ca3":
    case "is":
    case "liasse":
    case "cfe":
    case "cvae":
      return "tva";
    case "social":
      return "paie";
    case "closing":
      return "cloture";
    case "einvoice":
      return "einvoice";
    default:
      return "guide";
  }
}

/** Mappe une échéance agenda → kind de dossier période. */
export function dossierKindForDeadline(
  kind: DeadlineKind,
): DossierKind | null {
  switch (kind) {
    case "tva":
      return "ca3";
    case "dsn":
      return "social";
    case "cloture":
    case "ag":
    case "depot":
      return "closing";
    case "einvoice":
      return "einvoice";
    case "is":
      return "is";
    case "liasse":
      return "liasse";
    case "cfe":
      return "cfe";
    case "cvae":
      return "cvae";
    default:
      return null;
  }
}

export function isNavId(value: string | null | undefined): value is NavId {
  if (!value) return false;
  const known: NavId[] = [
    "accueil",
    "guide",
    "cerveau",
    "ma-sas",
    "plan",
    "journaux",
    "ecritures",
    "import-docs",
    "banque",
    "grand-livre",
    "tva",
    "immos",
    "etats",
    "cloture",
    "devis",
    "commandes",
    "factures",
    "relances",
    "einvoice",
    "salaries",
    "conges",
    "paie",
  ];
  return (known as string[]).includes(value);
}

function num(diff: Record<string, unknown> | null | undefined, key: string): number | null {
  if (!diff) return null;
  const v = diff[key];
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function str(diff: Record<string, unknown> | null | undefined, key: string): string | null {
  if (!diff) return null;
  const v = diff[key];
  return typeof v === "string" && v.length > 0 ? v : null;
}

/**
 * Libellé « depuis la dernière déclaration préparée ».
 * Retourne null si pas de baseline / pas de delta pertinent.
 */
export function formatDeclarationDiff(
  dossier: Pick<DeclarationDossier, "kind" | "diff">,
): string | null {
  const diff = dossier.diff ?? null;
  if (!diff || typeof diff !== "object") return null;
  const prevKey = str(diff, "previousPeriodKey");
  const vs = prevKey ? ` vs ${prevKey}` : "";

  if (dossier.kind === "ca3") {
    const delta = num(diff, "deltaNetCents");
    if (delta === null) return null;
    const prev = num(diff, "previousNetCents");
    const curr = num(diff, "currentNetCents");
    if (prev !== null && curr !== null) {
      return `Diff CA3${vs} : net ${formatEuros(prev)} → ${formatEuros(curr)} (Δ ${formatEuros(delta)})`;
    }
    return `Diff CA3${vs} : Δ net ${formatEuros(delta)}`;
  }

  if (dossier.kind === "social") {
    const deltaEr = num(diff, "deltaEmployerChargesCents");
    if (deltaEr === null) return null;
    const deltaNet = num(diff, "deltaNetCents");
    const netPart =
      deltaNet !== null ? ` · Δ net ${formatEuros(deltaNet)}` : "";
    return `Diff social${vs} : Δ charges patronales ${formatEuros(deltaEr)}${netPart}`;
  }

  if (dossier.kind === "closing") {
    const delta = num(diff, "deltaResultatCents");
    if (delta === null) return null;
    return `Diff clôture${vs} : Δ résultat ${formatEuros(delta)}`;
  }

  if (dossier.kind === "einvoice") {
    const deltaReady = num(diff, "deltaOutboundReady");
    const deltaDrafts = num(diff, "deltaEreportingDrafts");
    if (deltaReady === null && deltaDrafts === null) return null;
    const parts: string[] = [];
    if (deltaReady !== null) parts.push(`Δ file prête ${deltaReady}`);
    if (deltaDrafts !== null) parts.push(`Δ brouillons e-reporting ${deltaDrafts}`);
    return `Diff e-facture${vs} : ${parts.join(" · ")}`;
  }

  if (dossier.kind === "is") {
    const delta = num(diff, "deltaSuggestedAcompteCents");
    if (delta === null) return null;
    return `Diff acompte IS${vs} : Δ acompte proposé ${formatEuros(delta)}`;
  }

  if (dossier.kind === "liasse") {
    const delta = num(diff, "deltaEstimatedIsCents");
    if (delta === null) return null;
    const deltaRes = num(diff, "deltaResultatCents");
    const resPart =
      deltaRes !== null ? ` · Δ résultat ${formatEuros(deltaRes)}` : "";
    return `Diff liasse${vs} : Δ IS estimé ${formatEuros(delta)}${resPart}`;
  }

  if (dossier.kind === "cfe" || dossier.kind === "cvae") {
    const label = dossier.kind === "cfe" ? "CFE" : "CVAE";
    const prev = diff.previousEnabled;
    const curr = diff.currentEnabled;
    const prevBool = typeof prev === "boolean" ? prev : null;
    const currBool = typeof curr === "boolean" ? curr : null;
    if (prevBool === null && currBool === null) {
      return prevKey
        ? `Diff ${label}${vs} : dossier local (montant avis = HITL)`
        : null;
    }
    if (prevBool !== null && currBool !== null && prevBool !== currBool) {
      return `Diff ${label}${vs} : param ${prevBool ? "on" : "off"} → ${currBool ? "on" : "off"}`;
    }
    if (currBool === true) {
      return `Diff ${label}${vs} : activé — reportez le montant de l’avis (HITL)`;
    }
    return `Diff ${label}${vs} : désactivé dans Ma SAS`;
  }

  return null;
}

/** Agrège les pièces manquantes de plusieurs dossiers (ordre stable). */
export function collectMissingPieces(
  dossiers: DeclarationDossier[],
): Array<MissingPiece & { dossierKind: string; periodKey: string }> {
  const out: Array<MissingPiece & { dossierKind: string; periodKey: string }> =
    [];
  for (const d of dossiers) {
    if (d.status === "dismissed") continue;
    for (const m of d.missing) {
      out.push({
        ...m,
        dossierKind: d.kind,
        periodKey: d.periodKey,
      });
    }
  }
  return out;
}

/** Dossiers actifs (open/prepared), triés par échéance. */
export function activeDeclarationDossiers(
  dossiers: DeclarationDossier[],
): DeclarationDossier[] {
  return dossiers
    .filter((d) => d.status === "open" || d.status === "prepared")
    .slice()
    .sort((a, b) => a.dueDate.localeCompare(b.dueDate));
}

/** Trouve le dossier période lié à une échéance agenda. */
export function matchDossierForDeadline(
  dossiers: DeclarationDossier[],
  deadlineKind: DeadlineKind,
  dueDate?: string,
): DeclarationDossier | null {
  const kind = dossierKindForDeadline(deadlineKind);
  if (!kind) return null;
  const candidates = activeDeclarationDossiers(dossiers).filter(
    (d) => d.kind === kind,
  );
  if (candidates.length === 0) return null;
  if (dueDate) {
    const exact = candidates.find((d) => d.dueDate === dueDate);
    if (exact) return exact;
  }
  return candidates[0] ?? null;
}

/** Fixtures navigateur / preview pour Accueil & Agenda. */
export function previewDeclarationDossiers(): DeclarationDossier[] {
  return [
    {
      id: 1,
      kind: "ca3",
      periodKey: "2026-11",
      periodFrom: "2026-11-01",
      periodTo: "2026-11-30",
      dueDate: "2026-12-19",
      status: "prepared",
      checklist: [
        {
          code: "SIRET",
          label: "SIRET renseigné",
          ok: true,
        },
        {
          code: "VAT",
          label: "Lignes TVA période",
          ok: false,
          detail: "0 ligne(s)",
        },
      ],
      summary: {
        netCents: 12_450,
        collectedCents: 20_000,
        deductibleCents: 7_550,
      },
      missing: [
        {
          code: "VAT",
          label: "Lignes TVA période",
          detail: "0 ligne(s)",
          navTarget: "tva",
        },
      ],
      diff: {
        previousPeriodKey: "2026-10",
        previousNetCents: 10_200,
        currentNetCents: 12_450,
        deltaNetCents: 2_250,
      },
      preparedAt: "2026-12-01T10:00:00Z",
      createdAt: "2026-12-01T09:00:00Z",
      updatedAt: "2026-12-01T10:00:00Z",
    },
    {
      id: 2,
      kind: "social",
      periodKey: "2026-11",
      periodFrom: "2026-11-01",
      periodTo: "2026-11-30",
      dueDate: "2026-12-05",
      status: "prepared",
      checklist: [
        {
          code: "SLIPS",
          label: "Bulletins du mois",
          ok: false,
          detail: "0 / 1 salarié(s)",
        },
      ],
      summary: {
        employerChargesCents: 8_900,
        netCents: 22_000,
      },
      missing: [
        {
          code: "SLIPS",
          label: "Bulletins du mois",
          detail: "0 / 1 salarié(s)",
          navTarget: "paie",
        },
      ],
      diff: {
        previousPeriodKey: "2026-10",
        deltaEmployerChargesCents: 450,
        deltaNetCents: 120,
      },
      preparedAt: "2026-12-01T10:05:00Z",
      createdAt: "2026-12-01T09:05:00Z",
      updatedAt: "2026-12-01T10:05:00Z",
    },
    {
      id: 3,
      kind: "is",
      periodKey: "2026-A4",
      periodFrom: "2026-10-01",
      periodTo: "2026-12-31",
      dueDate: "2026-12-15",
      status: "open",
      checklist: [
        {
          code: "IS_ESTIMATE",
          label: "Estimation IS PME simplifiée",
          ok: true,
          detail: "acompte proposé",
        },
      ],
      summary: {
        resultatCents: 567_500,
        estimatedIsCents: 85_125,
        suggestedAcompteCents: 21_281,
      },
      missing: [],
      diff: {
        previousPeriodKey: "2026-A3",
        deltaSuggestedAcompteCents: 1_200,
      },
      preparedAt: null,
      createdAt: "2026-12-01T09:10:00Z",
      updatedAt: "2026-12-01T09:10:00Z",
    },
    {
      id: 4,
      kind: "liasse",
      periodKey: "2026-liasse",
      periodFrom: "2026-01-01",
      periodTo: "2026-12-31",
      dueDate: "2027-05-15",
      status: "open",
      checklist: [
        {
          code: "RESULT",
          label: "Résultat comptable",
          ok: true,
        },
      ],
      summary: {
        resultatCents: 567_500,
        estimatedIsCents: 85_125,
      },
      missing: [],
      diff: {
        previousPeriodKey: "2025-liasse",
        deltaEstimatedIsCents: 5_000,
        deltaResultatCents: 20_000,
      },
      preparedAt: null,
      createdAt: "2026-12-01T09:12:00Z",
      updatedAt: "2026-12-01T09:12:00Z",
    },
    {
      id: 5,
      kind: "cfe",
      periodKey: "cfe-2026",
      periodFrom: "2026-01-01",
      periodTo: "2026-12-31",
      dueDate: "2026-12-15",
      status: "prepared",
      checklist: [
        {
          code: "AMOUNT",
          label: "Montant avis CFE",
          ok: false,
          detail: "à reporter depuis l’avis",
        },
      ],
      summary: { enabled: true },
      missing: [
        {
          code: "AMOUNT",
          label: "Montant avis CFE",
          detail: "à reporter depuis l’avis",
          navTarget: "tva",
        },
      ],
      diff: {
        previousPeriodKey: "cfe-2025",
        previousEnabled: true,
        currentEnabled: true,
      },
      preparedAt: "2026-12-01T10:20:00Z",
      createdAt: "2026-12-01T09:15:00Z",
      updatedAt: "2026-12-01T10:20:00Z",
    },
    {
      id: 6,
      kind: "cvae",
      periodKey: "cvae-2026-06",
      periodFrom: "2026-01-01",
      periodTo: "2026-06-30",
      dueDate: "2026-06-15",
      status: "open",
      checklist: [
        {
          code: "AMOUNT",
          label: "Montant CVAE",
          ok: false,
        },
      ],
      summary: { enabled: true },
      missing: [
        {
          code: "AMOUNT",
          label: "Montant CVAE",
          detail: "saisie manuelle HITL",
          navTarget: "tva",
        },
      ],
      diff: {
        previousPeriodKey: "cvae-2025-09",
        previousEnabled: false,
        currentEnabled: true,
      },
      preparedAt: null,
      createdAt: "2026-12-01T09:16:00Z",
      updatedAt: "2026-12-01T09:16:00Z",
    },
  ];
}
