/** Helpers UX Phase D5 — envois organismes HITL + journal lisible. */

import type { DeadlineKind } from "./deadlines";
import type { OrganismSendJournalEntry } from "./types";

export type OrganismChannel = "pdp" | "tva" | "dsn";
export type OrganismConnectorMode = "local_stub" | "partner_outbox" | string;

/** Dossiers période qui ont un canal d’envoi L3. */
export function isSendableDossierKind(kind: string): boolean {
  return kind === "ca3" || kind === "social" || kind === "einvoice";
}

export function organismChannelForDossierKind(
  kind: string,
): OrganismChannel | null {
  switch (kind) {
    case "ca3":
      return "tva";
    case "social":
      return "dsn";
    case "einvoice":
      return "pdp";
    default:
      return null;
  }
}

export function organismChannelLabel(channel: string): string {
  switch (channel) {
    case "pdp":
      return "PDP / e-facture";
    case "tva":
      return "TVA EDI";
    case "dsn":
      return "DSN";
    default:
      return channel;
  }
}

export function organismSendButtonLabel(kind: string): string {
  switch (kind) {
    case "ca3":
      return "Envoyer CA3";
    case "social":
      return "Déposer DSN";
    case "einvoice":
      return "Envoyer PDP";
    default:
      return "Envoyer";
  }
}

export function deadlineSendLabel(kind: DeadlineKind): string | null {
  switch (kind) {
    case "tva":
      return "Envoyer CA3";
    case "dsn":
      return "Déposer DSN";
    case "einvoice":
      return "Envoyer PDP";
    default:
      return null;
  }
}

export function organismActionLabel(action: string): string {
  switch (action) {
    case "submit":
      return "Soumission";
    case "ack_simulated":
      return "Ack simulé";
    case "partner_ack":
      return "Accepté partenaire";
    case "partner_refuse":
      return "Refus partenaire";
    case "l4_delegated_submit":
      return "Envoi délégué L4";
    default:
      return action;
  }
}

export function confirmOrganismSubmit(
  channel: OrganismChannel,
  mode: OrganismConnectorMode,
): boolean {
  const outbox = mode === "partner_outbox";
  let message: string;
  if (channel === "pdp") {
    message = outbox
      ? "Confirmer l’envoi HITL vers l’outbox partenaire PDP ? Aucun appel réseau — un paquet local sera écrit."
      : "Confirmer la simulation PDP (local_stub) ? Aucun envoi réseau réel.";
  } else if (channel === "tva") {
    message = outbox
      ? "Confirmer l’envoi HITL du dossier CA3 vers l’outbox partenaire EDI-TVA ? Aucun appel réseau."
      : "Confirmer la simulation TVA EDI (local_stub) pour ce dossier CA3 ? Aucun dépôt réel.";
  } else {
    message = outbox
      ? "Confirmer le dépôt HITL DSN vers l’outbox partenaire ? Aucun appel réseau."
      : "Confirmer la simulation dépôt DSN (local_stub) ? Aucun dépôt net-entreprises réel.";
  }
  return window.confirm(message);
}

export function confirmOrganismResult(
  channel: OrganismChannel,
  outcome: "accepted" | "refused",
): boolean {
  const label =
    channel === "pdp"
      ? "PDP"
      : channel === "tva"
        ? "TVA EDI"
        : "DSN";
  return window.confirm(
    outcome === "accepted"
      ? `Enregistrer l’acceptation partenaire ${label} (HITL) ?`
      : `Enregistrer le refus partenaire ${label} (HITL) ?`,
  );
}

/** Extrait un détail court depuis detail_json (periodKey, path, note…). */
export function formatJournalDetail(detailJson: string | null): string {
  if (!detailJson) return "—";
  try {
    const parsed = JSON.parse(detailJson) as Record<string, unknown>;
    const parts: string[] = [];
    const period =
      typeof parsed.periodKey === "string"
        ? parsed.periodKey
        : typeof parsed.period_key === "string"
          ? parsed.period_key
          : null;
    if (period) parts.push(period);
    const path =
      typeof parsed.payloadPath === "string"
        ? parsed.payloadPath
        : typeof parsed.payload_path === "string"
          ? parsed.payload_path
          : typeof parsed.outboxPath === "string"
            ? parsed.outboxPath
            : typeof parsed.outbox_path === "string"
              ? parsed.outbox_path
              : null;
    if (path) {
      const short = path.length > 48 ? `…${path.slice(-46)}` : path;
      parts.push(short);
    }
    const note =
      typeof parsed.note === "string"
        ? parsed.note
        : typeof parsed.summary === "string"
          ? parsed.summary
          : null;
    if (note && parts.length < 2) parts.push(note);
    if (parts.length === 0) {
      const raw = detailJson.trim();
      return raw.length > 64 ? `${raw.slice(0, 62)}…` : raw;
    }
    return parts.join(" · ");
  } catch {
    const raw = detailJson.trim();
    return raw.length > 64 ? `${raw.slice(0, 62)}…` : raw;
  }
}

export function previewOrganismSendJournal(): OrganismSendJournalEntry[] {
  return [
    {
      id: 3,
      channel: "dsn",
      action: "submit",
      refKind: "dsn_deposit_run",
      refId: 2,
      status: "sent",
      hitlConfirmed: true,
      provider: "local_stub",
      detailJson: JSON.stringify({ periodKey: "2026-11" }),
      createdAt: "2026-12-02T10:30:00Z",
    },
    {
      id: 2,
      channel: "tva",
      action: "ack_simulated",
      refKind: "tva_edi_run",
      refId: 1,
      status: "accepted",
      hitlConfirmed: true,
      provider: "local_stub",
      detailJson: JSON.stringify({ periodKey: "2026-11" }),
      createdAt: "2026-12-02T10:15:00Z",
    },
    {
      id: 1,
      channel: "pdp",
      action: "submit",
      refKind: "einvoice_queue",
      refId: 4,
      status: "sent",
      hitlConfirmed: true,
      provider: "partner_outbox",
      detailJson: JSON.stringify({
        payloadPath: "/tmp/sascompta-outbox/pdp/queue-4.json",
      }),
      createdAt: "2026-12-01T18:00:00Z",
    },
  ];
}
