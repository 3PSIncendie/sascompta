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
 * Journal d’audit multi-canaux (PDP / TVA / DSN) — Phase D5.
 * Lecture seule ; les envois HITL restent sur Accueil dossiers ou écrans métier.
 */
export function OrganismSendJournalPanel({
  title = "Journal des envois organismes",
  limit = 40,
}: Props) {
  const [entries, setEntries] = useState<OrganismSendJournalEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  async function load() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setEntries(previewOrganismSendJournal());
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const list = await api.listOrganismSendJournal(null);
      setEntries(list);
    } catch (e) {
      setError(String(e));
      setEntries([]);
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
            Audit trail L3 — PDP, TVA EDI et DSN. Chaque ligne = confirmation
            humaine (HITL). Aucun envoi automatique.
          </p>
        </div>
      </header>
      {error && <p className="error-banner">{error}</p>}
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
