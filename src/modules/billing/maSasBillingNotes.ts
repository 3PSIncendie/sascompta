import type { Organization, WorkspaceInfo } from "../../lib/types";

/**
 * Applique la note permanente « conditions de facturation » sur le workspace
 * après un Enregistrer de la fiche société (aperçu / chemin mémoire).
 */
export function workspaceWithBillingNotes(
  workspace: WorkspaceInfo,
  organizationPatch: Partial<Organization>,
  billingNotes: string,
): WorkspaceInfo {
  return {
    ...workspace,
    organization: {
      ...workspace.organization,
      ...organizationPatch,
      invoiceBillingNotes: billingNotes.trim() || null,
    },
  };
}
