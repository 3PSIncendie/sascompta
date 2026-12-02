import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api } from "../lib/api";
import { formatDeclarationDiff } from "../lib/declarationDiffs";
import {
  clearPrepareContext,
  loadPrepareContext,
} from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import {
  phaseLabel,
  previewEinvoiceProfile,
  previewEinvoiceQueue,
  previewEreportingBatches,
  queueStatusLabel,
} from "../modules/billing/einvoice";
import type {
  DeclarationDossier,
  EinvoicePartyProfile,
  EinvoiceQueueItem,
  EreportingBatch,
  OrganismSendJournalEntry,
} from "../lib/types";
import { PageChrome } from "../components/PageChrome";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

export function EInvoiceScreen() {
  const prepared = loadPrepareContext("einvoice");
  const [profile, setProfile] = useState<EinvoicePartyProfile | null>(null);
  const [queue, setQueue] = useState<EinvoiceQueueItem[]>([]);
  const [batches, setBatches] = useState<EreportingBatch[]>([]);
  const [journal, setJournal] = useState<OrganismSendJournalEntry[]>([]);
  const [dossier, setDossier] = useState<DeclarationDossier | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [reportKind, setReportKind] = useState("payments");
  const [periodFrom, setPeriodFrom] = useState(
    prepared?.periodFrom ?? "2026-01-01",
  );
  const [periodTo, setPeriodTo] = useState(prepared?.periodTo ?? "2026-12-31");

  async function refresh() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setProfile(previewEinvoiceProfile());
      setQueue(previewEinvoiceQueue());
      setBatches(previewEreportingBatches());
      setJournal([]);
      return;
    }
    try {
      const [p, q, b, j] = await Promise.all([
        api.getEinvoiceProfile(),
        api.listEinvoiceQueue(),
        api.listEreportingBatches(),
        api.listOrganismSendJournal("pdp"),
      ]);
      setProfile(p);
      setQueue(q);
      setBatches(b);
      setJournal(j);
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    void refresh();
  }, []);

  useEffect(() => {
    let cancelled = false;
    async function bootDossier() {
      const ctx = loadPrepareContext("einvoice");
      if (!ctx) return;
      if (PREVIEW || !isTauriRuntime()) {
        if (!cancelled) {
          setDossier({
            id: ctx.dossierId,
            kind: "einvoice",
            periodKey: ctx.periodKey,
            periodFrom: ctx.periodFrom,
            periodTo: ctx.periodTo,
            dueDate: ctx.dueDate,
            status: ctx.status,
            checklist: [],
            summary: {},
            missing: [],
            createdAt: "",
            updatedAt: "",
          });
          setPeriodFrom(ctx.periodFrom);
          setPeriodTo(ctx.periodTo);
        }
        return;
      }
      try {
        const d =
          ctx.dossierId > 0
            ? await api.getDeclarationDossier(ctx.dossierId)
            : await api.prepareEinvoiceDossier({
                periodKey: ctx.periodKey,
                dueDate: ctx.dueDate,
              });
        if (!cancelled) {
          setDossier(d);
          setPeriodFrom(d.periodFrom);
          setPeriodTo(d.periodTo);
        }
      } catch (e) {
        if (!cancelled) setError(String(e));
      }
    }
    void bootDossier();
    return () => {
      cancelled = true;
    };
  }, []);

  async function refreshDossier() {
    if (!dossier || PREVIEW || !isTauriRuntime()) return;
    try {
      const d = await api.refreshEinvoiceDossier(dossier.periodKey);
      setDossier(d);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  const diffLabel = dossier ? formatDeclarationDiff(dossier) : null;

  async function onImport() {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        "Import aperçu — utilisez le desktop Tauri pour un fichier réel.",
      );
      return;
    }
    const path = await open({
      multiple: false,
      filters: [{ name: "E-facture", extensions: ["xml", "pdf"] }],
    });
    if (!path || Array.isArray(path)) return;
    setBusy(true);
    setError(null);
    try {
      const item = await api.importEinvoiceFile(path);
      setStatus(item.summary ?? `Import #${item.id} OK`);
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onPdpSubmit(id: number) {
    const mode = profile?.pdpConnectorMode || "local_stub";
    const ok = window.confirm(
      mode === "partner_outbox"
        ? "Confirmer l’envoi HITL vers l’outbox partenaire PDP ? Aucun appel réseau — un paquet local sera écrit."
        : "Confirmer la simulation PDP (local_stub) ? Aucun envoi réseau réel.",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setQueue((prev) =>
        prev.map((q) =>
          q.id === id
            ? {
                ...q,
                lifecycleStatus: mode === "partner_outbox" ? "sent" : "acked",
                attempts: q.attempts + 1,
                summary:
                  mode === "partner_outbox"
                    ? "PDP partner_outbox (aperçu)"
                    : "PDP local_stub ack (aperçu)",
              }
            : q,
        ),
      );
      setStatus("Connecteur PDP (aperçu) — aucun réseau.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const item = await api.pdpSubmit({ queueId: id, hitlConfirmed: true });
      setStatus(item.summary ?? "Soumission PDP enregistrée");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onPdpResult(id: number, outcome: "accepted" | "refused") {
    const ok = window.confirm(
      outcome === "accepted"
        ? "Enregistrer l’acceptation partenaire PDP (HITL) ?"
        : "Enregistrer le refus partenaire PDP (HITL) ?",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setQueue((prev) =>
        prev.map((q) =>
          q.id === id
            ? {
                ...q,
                lifecycleStatus: outcome === "accepted" ? "acked" : "refused",
                summary: `Résultat PDP ${outcome} (aperçu)`,
              }
            : q,
        ),
      );
      setStatus(`Résultat PDP ${outcome} (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const item = await api.pdpRecordResult({
        queueId: id,
        outcome,
        hitlConfirmed: true,
      });
      setStatus(item.summary ?? "Résultat PDP enregistré");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onEreporting() {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus("E-reporting aperçu — export JSON/CSV disponible en desktop.");
      return;
    }
    const path = await save({
      defaultPath: `ereporting-${reportKind}.json`,
      filters: [
        { name: "JSON", extensions: ["json"] },
        { name: "CSV", extensions: ["csv"] },
      ],
    });
    if (!path) return;
    setBusy(true);
    setError(null);
    try {
      const batch = await api.buildEreportingBatch({
        periodFrom,
        periodTo,
        kind: reportKind,
        destPath: path,
      });
      setStatus(
        `Lot #${batch.id} exporté (${batch.entryCount} ligne(s)) — brouillon local, pas de dépôt.`,
      );
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const outbound = queue.filter((q) => q.direction === "outbound");
  const inbound = queue.filter((q) => q.direction === "inbound");

  return (
    <PageChrome
      className="panel"
      header={
        <header className="panel-head">
          <div>
            <h1>E-facture</h1>
            <p className="muted">
              Factur-X local (CII BASIC + PDF) et connecteur PDP Phase D
              (local_stub ou partner_outbox) — aucun HTTP ; envoi = confirmation
              HITL.
            </p>
          </div>
          <div className="btn-row" style={{ marginTop: 0 }}>
            <button
              type="button"
              className="primary"
              disabled={busy}
              onClick={() => void onImport()}
            >
              Importer XML
            </button>
          </div>
        </header>
      }
    >
      {error ? <p className="error">{error}</p> : null}
      {status ? <p className="hint">{status}</p> : null}

      {dossier && (
        <section className="help-callout" aria-label="Dossier e-facture période">
          <strong>
            Dossier e-facture {dossier.periodKey}{" "}
            <span className="muted">
              ({dossier.periodFrom} → {dossier.periodTo}) · échéance{" "}
              {dossier.dueDate} · {dossier.status}
            </span>
          </strong>
          <p className="hint">
            Préparé localement — file outbound local_ready + brouillons
            e-reporting. Connecteur PDP / dépôt = HITL. Aucun envoi automatique.
          </p>
          <ul className="deadline-list" style={{ marginTop: "0.5rem" }}>
            {dossier.checklist.map((it) => (
              <li key={it.code} className={it.ok ? "ok" : "error"}>
                {it.ok ? "✓" : "✗"} {it.label}
                {it.detail ? ` — ${it.detail}` : ""}
              </li>
            ))}
          </ul>
          {dossier.missing.length > 0 && (
            <p className="error" style={{ marginTop: "0.5rem" }}>
              Points manquants :{" "}
              {dossier.missing.map((m) => m.label).join(" · ")}
            </p>
          )}
          {diffLabel && (
            <p className="hint" style={{ marginTop: "0.5rem" }}>
              {diffLabel}
            </p>
          )}
          <div className="btn-row" style={{ marginTop: "0.5rem" }}>
            <button
              type="button"
              className="ghost"
              onClick={() => void refreshDossier()}
            >
              Rafraîchir le dossier
            </button>
            <button
              type="button"
              className="ghost"
              onClick={() => {
                clearPrepareContext();
                setDossier(null);
              }}
            >
              Masquer le dossier
            </button>
          </div>
        </section>
      )}

      {profile ? (
        <section className="einvoice-profile-card">
          <h2 className="section-title">Profil société (aperçu)</h2>
          <p className="muted small">
            Modifiez le détail (obligation, PDP stub) dans{" "}
            <strong>Ma SAS</strong>.
          </p>
          <div className="meta-grid">
            <div className="meta-item">
              <span>Phase</span>
              <strong>{phaseLabel(profile.obligationPhase)}</strong>
            </div>
            <div className="meta-item">
              <span>SIRET / routing</span>
              <strong>
                {profile.siret || "—"} · {profile.routingId || "—"}
              </strong>
            </div>
            <div className="meta-item">
              <span>Connecteur PDP</span>
              <strong>
                {profile.pdpProvider || "non configuré"} ·{" "}
                {profile.pdpConnectorMode || "local_stub"}
                {profile.pdpTechId ? ` (${profile.pdpTechId})` : ""}
              </strong>
            </div>
            <div className="meta-item">
              <span>Calendrier indicatif</span>
              <strong>
                Réception {profile.obligationReceiveFrom || "—"} · Émission{" "}
                {profile.obligationEmitFrom || "—"}
              </strong>
            </div>
          </div>
        </section>
      ) : null}

      <h2 className="section-title">File outbound ({outbound.length})</h2>
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Id</th>
              <th>Facture</th>
              <th>Format</th>
              <th>Statut</th>
              <th>Résumé</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            {outbound.length === 0 ? (
              <tr>
                <td colSpan={6} className="muted">
                  Aucun export — utilisez « Factur-X » sur une facture émise.
                </td>
              </tr>
            ) : (
              outbound.map((q) => (
                <tr key={q.id}>
                  <td>#{q.id}</td>
                  <td>{q.invoiceId ?? "—"}</td>
                  <td>{q.format}</td>
                  <td>
                    <span
                      className={`pill-status status-ei-${q.lifecycleStatus}`}
                    >
                      {queueStatusLabel(q.lifecycleStatus)}
                    </span>
                  </td>
                  <td className="small">{q.summary}</td>
                  <td>
                    {q.lifecycleStatus === "queued" ||
                    q.lifecycleStatus === "local_ready" ||
                    q.lifecycleStatus === "error" ? (
                      <button
                        type="button"
                        className="ghost"
                        disabled={busy}
                        onClick={() => void onPdpSubmit(q.id)}
                      >
                        Envoyer PDP
                      </button>
                    ) : q.lifecycleStatus === "sent" ? (
                      <span className="btn-row">
                        <button
                          type="button"
                          className="ghost"
                          disabled={busy}
                          onClick={() => void onPdpResult(q.id, "accepted")}
                        >
                          Accepté
                        </button>
                        <button
                          type="button"
                          className="ghost"
                          disabled={busy}
                          onClick={() => void onPdpResult(q.id, "refused")}
                        >
                          Refusé
                        </button>
                      </span>
                    ) : (
                      <span className="muted">—</span>
                    )}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      <h2 className="section-title">File inbound ({inbound.length})</h2>
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Id</th>
              <th>Format</th>
              <th>ACH</th>
              <th>Statut</th>
              <th>Résumé</th>
            </tr>
          </thead>
          <tbody>
            {inbound.length === 0 ? (
              <tr>
                <td colSpan={5} className="muted">
                  Aucun import — déposez un XML CII / UBL / Factur-X.
                </td>
              </tr>
            ) : (
              inbound.map((q) => (
                <tr key={q.id}>
                  <td>#{q.id}</td>
                  <td>{q.format}</td>
                  <td>{q.entryId ? `#${q.entryId}` : "—"}</td>
                  <td>{queueStatusLabel(q.lifecycleStatus)}</td>
                  <td className="small">{q.summary}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      <h2 className="section-title">Journal envois PDP</h2>
      <p className="muted small">
        Audit trail L3 — chaque soumission / ack / refus HITL. Réutilisable pour
        TVA et DSN (Phase D3/D4).
      </p>
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Id</th>
              <th>Action</th>
              <th>Réf.</th>
              <th>Statut</th>
              <th>HITL</th>
              <th>Quand</th>
            </tr>
          </thead>
          <tbody>
            {journal.length === 0 ? (
              <tr>
                <td colSpan={6} className="muted">
                  Aucun envoi journalisé.
                </td>
              </tr>
            ) : (
              journal.slice(0, 30).map((j) => (
                <tr key={j.id}>
                  <td>#{j.id}</td>
                  <td>{j.action}</td>
                  <td>
                    {j.refKind} #{j.refId}
                  </td>
                  <td>{j.status}</td>
                  <td>{j.hitlConfirmed ? "oui" : "non"}</td>
                  <td className="small">{j.createdAt}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      <h2 className="section-title">E-reporting (brouillon)</h2>
      <div className="toolbar payment-bar">
        <label>
          Type
          <select
            value={reportKind}
            onChange={(e) => setReportKind(e.target.value)}
          >
            <option value="payments">Paiements</option>
            <option value="b2c">B2C</option>
            <option value="international">International</option>
          </select>
        </label>
        <label>
          Du
          <input
            type="date"
            value={periodFrom}
            onChange={(e) => setPeriodFrom(e.target.value)}
          />
        </label>
        <label>
          Au
          <input
            type="date"
            value={periodTo}
            onChange={(e) => setPeriodTo(e.target.value)}
          />
        </label>
        <button
          type="button"
          className="primary"
          disabled={busy}
          onClick={() => void onEreporting()}
        >
          Exporter JSON/CSV
        </button>
      </div>
      <p className="muted small">
        Export local uniquement — aucun dépôt PPF/PDP. Les dates d’obligation
        sont paramétrables et non juridiques.
      </p>
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Lot</th>
              <th>Période</th>
              <th>Type</th>
              <th>Statut</th>
              <th>Lignes</th>
            </tr>
          </thead>
          <tbody>
            {batches.length === 0 ? (
              <tr>
                <td colSpan={5} className="muted">
                  Aucun lot exporté.
                </td>
              </tr>
            ) : (
              batches.map((b) => (
                <tr key={b.id}>
                  <td>#{b.id}</td>
                  <td>
                    {b.periodFrom} → {b.periodTo}
                  </td>
                  <td>{b.kind}</td>
                  <td>{b.status}</td>
                  <td>{b.entryCount}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </PageChrome>
  );
}
