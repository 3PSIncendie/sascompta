import { useEffect, useState } from "react";
import { OrganismSendJournalTable } from "./OrganismSendJournalTable";
import { api } from "../lib/api";
import { previewOrganismSendJournal } from "../lib/organismSend";
import { isTauriRuntime } from "../lib/updater";
import type { OrganismSendJournalEntry } from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

type Props = {
  /** Titre de section (Accueil / Agenda). */
  title?: string;
  limit?: number;
};

/**
 * Journal d’audit multi-canaux (PDP / TVA / DSN) — Phase D5 + filtre L4 F1.
 * Lecture seule ; les envois HITL restent sur Accueil dossiers ou écrans métier.
 */
export function OrganismSendJournalPanel({
  title = "Journal des envois organismes",
  limit = 40,
}: Props) {
  const [entries, setEntries] = useState<OrganismSendJournalEntry[]>([]);
  const [l4Entries, setL4Entries] = useState<OrganismSendJournalEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  async function load() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setEntries(previewOrganismSendJournal());
      setL4Entries([]);
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const [list, l4] = await Promise.all([
        api.listOrganismSendJournal(null),
        api.listL4ValidatingJournal("tva").catch(() => []),
      ]);
      setEntries(list);
      setL4Entries(l4);
    } catch (e) {
      setError(String(e));
      setEntries([]);
      setL4Entries([]);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  return (
    <div className="organism-journal-panel">
      <header className="page-head" style={{ marginBottom: "0.5rem" }}>
        <div>
          <h2 className="section-title" style={{ margin: 0 }}>
            {title}
          </h2>
          <p className="muted small">
            Audit trail L3/L4 — PDP, TVA EDI et DSN. Chaque ligne = confirmation
            humaine (HITL). Aucun envoi automatique (délégation L4 = config
            Ma SAS, F1).
          </p>
        </div>
      </header>
      {error && <p className="error-banner">{error}</p>}
      {l4Entries.length > 0 && (
        <p className="muted small" style={{ marginBottom: "0.5rem" }}>
          Validations qui débloquent L4 (TVA partner_ack) :{" "}
          {l4Entries
            .slice(0, 5)
            .map((e) => `#${e.id}`)
            .join(", ")}
          {l4Entries.length > 5 ? "…" : ""}
        </p>
      )}
      {loading && entries.length === 0 ? (
        <p className="muted">Chargement du journal…</p>
      ) : (
        <OrganismSendJournalTable
          entries={entries}
          showChannel
          emptyLabel="Aucun envoi organisme journalisé pour l’instant."
          limit={limit}
        />
      )}
      <div className="btn-row" style={{ marginTop: "0.5rem" }}>
        <button
          type="button"
          className="ghost"
          disabled={loading}
          onClick={() => void load()}
        >
          Rafraîchir le journal
        </button>
      </div>
    </div>
  );
}
