/** Contexte 1-clic « préparer » dossier période → écran métier (Phase C). */

import type { DeclarationDossier } from "./types";

const KEY = "sascompta.prepareDossier";

export type PrepareDossierIntent = "open" | "send";

export type PrepareDossierContext = {
  kind: string;
  periodKey: string;
  periodFrom: string;
  periodTo: string;
  dueDate: string;
  dossierId: number;
  status: string;
  /** D5 : ouvrir l’écran métier déjà positionné sur l’envoi HITL. */
  intent?: PrepareDossierIntent;
};

export function savePrepareContext(
  dossier: DeclarationDossier,
  intent: PrepareDossierIntent = "open",
): PrepareDossierContext {
  const ctx: PrepareDossierContext = {
    kind: dossier.kind,
    periodKey: dossier.periodKey,
    periodFrom: dossier.periodFrom,
    periodTo: dossier.periodTo,
    dueDate: dossier.dueDate,
    dossierId: dossier.id,
    status: dossier.status,
    intent,
  };
  try {
    sessionStorage.setItem(KEY, JSON.stringify(ctx));
  } catch {
    /* ignore quota / private mode */
  }
  return ctx;
}

export function loadPrepareContext(
  kind?: string,
): PrepareDossierContext | null {
  try {
    const raw = sessionStorage.getItem(KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as PrepareDossierContext;
    if (kind && parsed.kind !== kind) return null;
    if (!parsed.periodFrom || !parsed.periodTo) return null;
    return parsed;
  } catch {
    return null;
  }
}

export function clearPrepareContext() {
  try {
    sessionStorage.removeItem(KEY);
  } catch {
    /* ignore */
  }
}
