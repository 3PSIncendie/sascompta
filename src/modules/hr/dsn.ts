import type { ChecklistItem, DsnExportPreview } from "../../lib/types";

export const DSN_ASSISTED_SCHEMA = "sascompta.dsn.assisted.v1";

export const DSN_ASSISTED_DISCLAIMER =
  "Export DSN enrichi assisté (M10) — préparation locale. Aucun dépôt net-entreprises automatique.";

/** Sections DSN conceptuelles exposées dans le paquet assisté. */
export const DSN_SECTION_LABELS: Record<string, string> = {
  envoi: "Envoi (S10)",
  declaration: "Déclaration (S20)",
  entreprise: "Entreprise (S21.G00.06)",
  etablissement: "Établissement (S21.G00.11)",
  individus: "Individus (S21.G00.30)",
  contrats: "Contrats (S21.G00.40)",
  remunerations: "Rémunérations (S21.G00.51)",
  cotisations: "Cotisations agrégées (S21.G00.81)",
};

export function parseDsnChecklistJson(raw: string | null | undefined): ChecklistItem[] {
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as ChecklistItem[];
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

export function previewDsnExportFallback(periodYm: string): DsnExportPreview {
  return {
    periodYm,
    schema: DSN_ASSISTED_SCHEMA,
    disclaimer: DSN_ASSISTED_DISCLAIMER,
    checklist: [
      {
        code: "PERIOD",
        label: `Période de paie ${periodYm}`,
        ok: true,
        detail: "Aperçu navigateur",
      },
      {
        code: "DISCLAIMER",
        label: "Export assisté — aucun dépôt net-entreprises automatique",
        ok: true,
        detail: DSN_ASSISTED_DISCLAIMER,
      },
    ],
    allBlockingOk: false,
    employeeCount: 1,
    contractCount: 1,
    payslipCount: 1,
    validatedCount: 0,
    odCount: 0,
    grossCents: 280_000,
    employeeChargesCents: 61_600,
    employerChargesCents: 117_600,
    netCents: 218_400,
    pasCents: 0,
    organizationName: "Demo SAS (aperçu)",
    siren: "123456782",
    siret: "12345678200014",
  };
}

/** Confirm HITL avant écriture du paquet enrichi (jamais d’envoi organisme ici). */
export function confirmDsnEnrichedExport(periodYm: string): boolean {
  if (typeof window === "undefined" || typeof window.confirm !== "function") {
    return true;
  }
  return window.confirm(
    `Exporter le paquet DSN enrichi assisté pour ${periodYm} ?\n\n` +
      "Fichiers locaux JSON + CSV (concepts S10/S20/S21…). " +
      "Aucun dépôt net-entreprises — confirmation séparée pour le connecteur HITL.",
  );
}
