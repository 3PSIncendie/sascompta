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
import {
  confirmOrganismSubmit,
  isSendableDossierKind,
  organismChannelForDossierKind,
  organismSendButtonLabel,
} from "../lib/organismSend";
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
 * Vue consolidée Phase C4 / D5 : diffs, pièces manquantes,
 * ouverture dossier + CTA « Envoyer » HITL (CA3 / DSN / PDP).
 */
export function DeclarationDossiersPanel({
  onNavigate,
  variant = "home",
}: Props) {
  const [dossiers, setDossiers] = useState<DeclarationDossier[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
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
      await Promise.all([
        api.ensureCa3Dossiers().catch(() => []),
        api.ensureSocialDossiers().catch(() => []),
        api.ensureClosingDossiers().catch(() => []),
        api.ensureEinvoiceDossiers().catch(() => []),
        api.ensureIsDossiers().catch(() => []),
        api.ensureLiasseDossiers().catch(() => []),
        api.ensureCfeDossiers().catch(() => []),
        api.ensureCvaeDossiers().catch(() => []),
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
    setStatus(null);
    try {
      if (!PREVIEW && isTauriRuntime()) {
        const refreshed =
          d.kind === "ca3"
            ? await api.prepareCa3Dossier({ periodKey: d.periodKey })
            : d.kind === "social"
              ? await api.prepareSocialDossier({ periodKey: d.periodKey })
              : d.kind === "einvoice"
                ? await api.prepareEinvoiceDossier({ periodKey: d.periodKey })
                : d.kind === "is"
                  ? await api.prepareIsDossier({ periodKey: d.periodKey })
                  : d.kind === "liasse"
                    ? await api.prepareLiasseDossier({
                        periodKey: d.periodKey,
                      })
                    : d.kind === "cfe"
                      ? await api.prepareCfeDossier({
                          periodKey: d.periodKey,
                        })
                      : d.kind === "cvae"
                        ? await api.prepareCvaeDossier({
                            periodKey: d.periodKey,
                          })
                        : await api.prepareClosingDossier({
                            periodKey: d.periodKey,
                          });
        savePrepareContext(refreshed, "open");
      } else {
        savePrepareContext(d, "open");
      }
      onNavigate(dossierKindNav(d.kind));
    } catch (e) {
      setError(String(e));
      onNavigate(dossierKindNav(d.kind));
    } finally {
      setBusyId(null);
    }
  }

  /**
   * Envoi HITL depuis Accueil/Agenda :
   * - CA3 / DSN : confirm + submit API (puis ouvre l’écran pour Accepté/Refusé)
   * - PDP : ouvre E-facture avec intent=send (file par item)
   */
  async function sendDossier(d: DeclarationDossier) {
    if (!isSendableDossierKind(d.kind) || d.status !== "prepared") return;
    const channel = organismChannelForDossierKind(d.kind);
    if (!channel) return;

    setBusyId(d.id);
    setError(null);
    setStatus(null);
    try {
      let ready = d;
      if (!PREVIEW && isTauriRuntime()) {
        ready =
          d.kind === "ca3"
            ? await api.prepareCa3Dossier({ periodKey: d.periodKey })
            : d.kind === "social"
              ? await api.prepareSocialDossier({ periodKey: d.periodKey })
              : await api.prepareEinvoiceDossier({ periodKey: d.periodKey });
      }

      if (d.kind === "einvoice") {
        savePrepareContext(ready, "send");
        setStatus(
          "Ouvrez la file PDP et confirmez chaque envoi HITL (Accepté/Refusé ensuite).",
        );
        onNavigate("einvoice");
        return;
      }

      let mode = "local_stub";
      if (!PREVIEW && isTauriRuntime()) {
        if (channel === "tva") {
          const profile = await api.getTvaEdiProfile();
          mode = profile.connectorMode || "local_stub";
        } else {
          const profile = await api.getDsnDepositProfile();
          mode = profile.connectorMode || "local_stub";
        }
      }

      if (!confirmOrganismSubmit(channel, mode)) return;

      if (PREVIEW || !isTauriRuntime()) {
        savePrepareContext(ready, "send");
        setStatus(
          channel === "tva"
            ? "Envoi CA3 (aperçu) — aucun réseau."
            : "Dépôt DSN (aperçu) — aucun réseau.",
        );
        onNavigate(dossierKindNav(d.kind));
        return;
      }

      if (channel === "tva") {
        const run = await api.tvaEdiSubmit({
          dossierId: ready.id,
          hitlConfirmed: true,
        });
        setStatus(run.summary ?? "Soumission TVA EDI enregistrée");
      } else {
        const run = await api.dsnDepositSubmit({
          dossierId: ready.id,
          hitlConfirmed: true,
        });
        setStatus(run.summary ?? "Dépôt DSN enregistré");
      }
      savePrepareContext(ready, "send");
      await load();
      onNavigate(dossierKindNav(d.kind));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyId(null);
    }
  }

  const active = activeDeclarationDossiers(dossiers);
  const missing = collectMissingPieces(active);

  if (loading && active.length === 0) {
    return (
      <p className="muted">Chargement des dossiers déclaratifs…</p>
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
      {status && <p className="ok">{status}</p>}

      <ul className="decl-dossiers-list">
        {active.map((d) => {
          const diffLabel = formatDeclarationDiff(d);
          const canSend =
            isSendableDossierKind(d.kind) && d.status === "prepared";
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
                <div className="btn-row decl-dossier-actions">
                  <button
                    type="button"
                    className="secondary"
                    disabled={busyId === d.id}
                    onClick={() => void openDossier(d)}
                  >
                    Ouvrir
                  </button>
                  {canSend && (
                    <button
                      type="button"
                      className="primary"
                      disabled={busyId === d.id}
                      onClick={() => void sendDossier(d)}
                    >
                      {organismSendButtonLabel(d.kind)}
                    </button>
                  )}
                </div>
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
