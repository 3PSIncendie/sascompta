import { useEffect, useState } from "react";
import { api } from "../lib/api";
import {
  activeDeclarationDossiers,
  collectMissingPieces,
  dossierKindLabel,
  dossierKindNav,
  formatDeclarationDiff,
  isNavId,
  previewDeclarationDossiers,
} from "../lib/declarationDiffs";
import { savePrepareContext } from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import type { DeclarationDossier, NavId } from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

type Props = {
  onNavigate: (id: NavId) => void;
  /** Compact = Accueil ; full = Agenda (avec checklist courte). */
  variant?: "home" | "agenda";
};

/**
 * Vue consolidée Phase C4 : diffs « depuis dernière déclaration »
 * + liste des pièces / points manquants (Accueil & Agenda).
 * Lecture seule + navigation HITL — aucun envoi.
 */
export function DeclarationDossiersPanel({
  onNavigate,
  variant = "home",
}: Props) {
  const [dossiers, setDossiers] = useState<DeclarationDossier[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<number | null>(null);

  async function load() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setDossiers(previewDeclarationDossiers());
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      // Ensure J−N puis lister (idempotent ; sync proposals le fait déjà).
      await Promise.all([
        api.ensureCa3Dossiers().catch(() => []),
        api.ensureSocialDossiers().catch(() => []),
        api.ensureClosingDossiers().catch(() => []),
        api.ensureEinvoiceDossiers().catch(() => []),
      ]);
      const list = await api.listDeclarationDossiers();
      setDossiers(activeDeclarationDossiers(list));
    } catch (e) {
      setError(String(e));
      setDossiers([]);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  async function openDossier(d: DeclarationDossier) {
    setBusyId(d.id);
    try {
      if (!PREVIEW && isTauriRuntime()) {
        const refreshed =
          d.kind === "ca3"
            ? await api.prepareCa3Dossier({ periodKey: d.periodKey })
            : d.kind === "social"
              ? await api.prepareSocialDossier({ periodKey: d.periodKey })
              : d.kind === "einvoice"
                ? await api.prepareEinvoiceDossier({ periodKey: d.periodKey })
                : await api.prepareClosingDossier({ periodKey: d.periodKey });
        savePrepareContext(refreshed);
      } else {
        savePrepareContext(d);
      }
      onNavigate(dossierKindNav(d.kind));
    } catch (e) {
      setError(String(e));
      onNavigate(dossierKindNav(d.kind));
    } finally {
      setBusyId(null);
    }
  }

  const active = activeDeclarationDossiers(dossiers);
  const missing = collectMissingPieces(active);

  if (loading && active.length === 0) {
    return (
      <p className="muted">
        Chargement des dossiers déclaratifs…
      </p>
    );
  }

  if (!loading && active.length === 0) {
    return (
      <p className="muted">
        Aucun dossier période dans la fenêtre J−N — les diffs et pièces
        manquantes apparaîtront à l’approche des échéances.
      </p>
    );
  }

  return (
    <div className="decl-dossiers">
      {error && <p className="error-banner">{error}</p>}

      <ul className="decl-dossiers-list">
        {active.map((d) => {
          const diffLabel = formatDeclarationDiff(d);
          return (
            <li key={`${d.kind}-${d.periodKey}`} className="decl-dossier-card">
              <div className="decl-dossier-top">
                <div>
                  <p className="decl-dossier-meta">
                    <span className="home-pill">
                      {dossierKindLabel(d.kind)}
                    </span>
                    <span className="muted">
                      {d.periodKey} · échéance {d.dueDate} · {d.status}
                    </span>
                  </p>
                  {diffLabel ? (
                    <p className="decl-diff">{diffLabel}</p>
                  ) : (
                    <p className="muted">
                      Pas encore de baseline précédente — le prochain
                      « préparer » servira de référence.
                    </p>
                  )}
                  {variant === "agenda" && d.checklist.length > 0 && (
                    <ul className="decl-checklist">
                      {d.checklist.slice(0, 4).map((it) => (
                        <li
                          key={it.code}
                          className={it.ok ? "ok" : "error"}
                        >
                          {it.ok ? "✓" : "✗"} {it.label}
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
                <button
                  type="button"
                  className="secondary"
                  disabled={busyId === d.id}
                  onClick={() => void openDossier(d)}
                >
                  Ouvrir
                </button>
              </div>
            </li>
          );
        })}
      </ul>

      {missing.length > 0 && (
        <div className="decl-missing" aria-label="Pièces manquantes">
          <h3 className="decl-missing-title">
            Pièces / points manquants ({missing.length})
          </h3>
          <ul className="decl-missing-list">
            {missing.map((m) => (
              <li key={`${m.dossierKind}-${m.periodKey}-${m.code}`}>
                <div>
                  <strong>{m.label}</strong>
                  <p className="muted">
                    {dossierKindLabel(m.dossierKind)} · {m.periodKey}
                    {m.detail ? ` — ${m.detail}` : ""}
                  </p>
                </div>
                {isNavId(m.navTarget) && (
                  <button
                    type="button"
                    className="ghost"
                    onClick={() => onNavigate(m.navTarget as NavId)}
                  >
                    Traiter
                  </button>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="btn-row" style={{ marginTop: "0.65rem" }}>
        <button
          type="button"
          className="ghost"
          disabled={loading || busyId !== null}
          onClick={() => void load()}
        >
          Rafraîchir les dossiers
        </button>
      </div>
    </div>
  );
}
