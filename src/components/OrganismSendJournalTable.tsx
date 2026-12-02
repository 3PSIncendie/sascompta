import {
  formatJournalDetail,
  organismActionLabel,
  organismChannelLabel,
} from "../lib/organismSend";
import type { OrganismSendJournalEntry } from "../lib/types";

type Props = {
  entries: OrganismSendJournalEntry[];
  /** Affiche la colonne Canal (Accueil / Agenda multi-canaux). */
  showChannel?: boolean;
  emptyLabel?: string;
  limit?: number;
};

export function OrganismSendJournalTable({
  entries,
  showChannel = false,
  emptyLabel = "Aucun envoi journalisé.",
  limit = 30,
}: Props) {
  const rows = entries.slice(0, limit);
  const cols = showChannel ? 8 : 7;

  return (
    <div className="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Id</th>
            {showChannel && <th>Canal</th>}
            <th>Action</th>
            <th>Réf.</th>
            <th>Statut</th>
            <th>HITL</th>
            <th>Détail</th>
            <th>Quand</th>
          </tr>
        </thead>
        <tbody>
          {rows.length === 0 ? (
            <tr>
              <td colSpan={cols} className="muted">
                {emptyLabel}
              </td>
            </tr>
          ) : (
            rows.map((j) => (
              <tr key={j.id}>
                <td>#{j.id}</td>
                {showChannel && (
                  <td>{organismChannelLabel(j.channel)}</td>
                )}
                <td title={j.action}>{organismActionLabel(j.action)}</td>
                <td>
                  {j.refKind} #{j.refId}
                </td>
                <td>{j.status}</td>
                <td>{j.hitlConfirmed ? "oui" : "non"}</td>
                <td className="small" title={j.detailJson ?? undefined}>
                  {formatJournalDetail(j.detailJson)}
                  {j.provider ? (
                    <span className="muted"> · {j.provider}</span>
                  ) : null}
                </td>
                <td className="small">{j.createdAt}</td>
              </tr>
            ))
          )}
        </tbody>
      </table>
    </div>
  );
}
