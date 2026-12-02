import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import { formatDeclarationDiff } from "../lib/declarationDiffs";
import { formatEuros } from "../lib/money";
import {
  clearPrepareContext,
  loadPrepareContext,
} from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import {
  formatRateBp,
  PAYSLIP_STATUS_LABELS,
  parseRateToBp,
} from "../modules/hr/format";
import { previewPayslips, previewSocialRates } from "../modules/hr/preview";
import type {
  DeclarationDossier,
  DsnDepositProfile,
  DsnDepositRun,
  DsnExportRun,
  OrganismSendJournalEntry,
  Payslip,
  SocialRateTable,
} from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

export function PayrollScreen() {
  const prepared = loadPrepareContext("social");
  const [periodYm, setPeriodYm] = useState(prepared?.periodKey ?? "2026-03");
  const [payslips, setPayslips] = useState<Payslip[]>([]);
  const [rates, setRates] = useState<SocialRateTable[]>([]);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [dsn, setDsn] = useState<DsnExportRun | null>(null);
  const [dossier, setDossier] = useState<DeclarationDossier | null>(null);
  const [dsnProfile, setDsnProfile] = useState<DsnDepositProfile | null>(null);
  const [dsnRuns, setDsnRuns] = useState<DsnDepositRun[]>([]);
  const [dsnJournal, setDsnJournal] = useState<OrganismSendJournalEntry[]>([]);

  const [rateForm, setRateForm] = useState({
    validFrom: "2026-01-01",
    employeeRate: "22",
    employerRate: "42",
    label: "Barème agrégé",
  });

  const selected = payslips.find((p) => p.id === selectedId) ?? null;

  async function refreshConnector() {
    if (PREVIEW || !isTauriRuntime()) {
      setDsnProfile({
        organizationId: 1,
        provider: "StubDSN (aperçu)",
        connectorMode: "local_stub",
        outboxDir: null,
        techId: "DSN-DEMO",
        partnerRef: null,
      });
      setDsnRuns([]);
      setDsnJournal([]);
      return;
    }
    try {
      const [p, runs, journal] = await Promise.all([
        api.getDsnDepositProfile(),
        api.listDsnDepositRuns(),
        api.listOrganismSendJournal("dsn"),
      ]);
      setDsnProfile(p);
      setDsnRuns(runs);
      setDsnJournal(journal);
    } catch {
      /* connecteur optionnel */
    }
  }

  async function refresh() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      const slips = previewPayslips();
      setPayslips(slips);
      setRates(previewSocialRates());
      if (selectedId == null && slips[0]) setSelectedId(slips[0].id);
      await refreshConnector();
      return;
    }
    try {
      const [slips, social] = await Promise.all([
        api.listPayslips(periodYm),
        api.listSocialRates(),
      ]);
      setPayslips(slips);
      setRates(social);
      if (slips.length && !slips.some((p) => p.id === selectedId)) {
        setSelectedId(slips[0]?.id ?? null);
      }
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    let cancelled = false;
    async function bootDossier() {
      const ctx = loadPrepareContext("social");
      if (!ctx) return;
      if (!PREVIEW && isTauriRuntime()) {
        try {
          const d =
            ctx.dossierId > 0
              ? await api.getDeclarationDossier(ctx.dossierId)
              : await api.prepareSocialDossier({
                  periodKey: ctx.periodKey,
                  dueDate: ctx.dueDate,
                });
          if (cancelled) return;
          setDossier(d);
          setPeriodYm(d.periodKey);
        } catch (e) {
          if (!cancelled) setError(String(e));
        }
      } else {
        setPeriodYm(ctx.periodKey);
      }
    }
    void bootDossier();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [periodYm]);

  async function refreshDossier() {
    if (!dossier || PREVIEW || !isTauriRuntime()) return;
    try {
      const d = await api.refreshSocialDossier(dossier.periodKey);
      setDossier(d);
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    }
  }

  async function onDsnDepositSubmit() {
    if (!dossier) return;
    const mode = dsnProfile?.connectorMode || "local_stub";
    const ok = window.confirm(
      mode === "partner_outbox"
        ? "Confirmer le dépôt HITL DSN vers l’outbox partenaire ? Aucun appel réseau."
        : "Confirmer la simulation dépôt DSN (local_stub) ? Aucun dépôt net-entreprises réel.",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setStatus("Connecteur DSN (aperçu) — aucun réseau.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const run = await api.dsnDepositSubmit({
        dossierId: dossier.id,
        hitlConfirmed: true,
      });
      setStatus(run.summary ?? "Dépôt DSN enregistré");
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onDsnDepositResult(
    runId: number,
    outcome: "accepted" | "refused",
  ) {
    const ok = window.confirm(
      outcome === "accepted"
        ? "Enregistrer l’acceptation partenaire DSN (HITL) ?"
        : "Enregistrer le refus partenaire DSN (HITL) ?",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(`Résultat DSN ${outcome} (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const run = await api.dsnDepositRecordResult({
        runId,
        outcome,
        hitlConfirmed: true,
      });
      setStatus(run.summary ?? "Résultat DSN enregistré");
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onGenerate() {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus("Aperçu : bulletins simulés pour la période.");
        return;
      }
      const slips = await api.generatePeriodPayslips(periodYm);
      setStatus(`${slips.length} bulletin(s) calculé(s) pour ${periodYm}`);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onValidate(id: number) {
    setBusy(true);
    setError(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus("Aperçu : validation simulée.");
        return;
      }
      const p = await api.validatePayslip(id);
      setStatus(`Bulletin ${p.employeeCode} validé`);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onBuildOd(id: number) {
    setBusy(true);
    setError(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus("Aperçu : OD brouillon simulée (641 / 421 / 431 / 645).");
        return;
      }
      const entry = await api.buildPayslipEntryDraft(id);
      setStatus(`OD brouillon #${entry.id} générée — à valider dans Écritures`);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onSaveRates(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus("Aperçu : barème simulé.");
        return;
      }
      await api.upsertSocialRate(
        rateForm.validFrom,
        parseRateToBp(rateForm.employeeRate),
        parseRateToBp(rateForm.employerRate),
        rateForm.label,
      );
      setStatus("Barème enregistré");
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onExportDsn() {
    setBusy(true);
    setError(null);
    setDsn(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(
          "Aperçu : export DSN-oriented (CSV + checklist) — dépôt net-entreprises = M10/M11.",
        );
        return;
      }
      const path = await save({
        defaultPath: `dsn-oriented-${periodYm}.csv`,
        filters: [{ name: "CSV", extensions: ["csv"] }],
      });
      if (!path) return;
      const run = await api.exportDsnOriented(periodYm, path);
      setDsn(run);
      setStatus(`Export DSN-oriented enregistré — ${path}`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  let checklist: { code: string; ok: boolean; label: string }[] = [];
  if (dsn?.checklistJson) {
    try {
      checklist = JSON.parse(dsn.checklistJson) as typeof checklist;
    } catch {
      checklist = [];
    }
  }

  const diffLabel = dossier ? formatDeclarationDiff(dossier) : null;

  return (
    <PageChrome
      className="stack"
      header={
        <header className="page-head">
          <div>
            <p className="eyebrow">RH</p>
            <h1>Paie</h1>
            <p>
              Bulletins simplifiés (brut, cotisations agrégées, net), charges,
              écritures OD en brouillon.             Export DSN-oriented + connecteur dépôt HITL (Phase D4) — aucun
              appel net-entreprises automatique.
            </p>
          </div>
        </header>
      }
    >
      {error && <p className="error">{error}</p>}
      {status && <p className="ok">{status}</p>}

      {dossier && (
        <section className="help-callout" aria-label="Dossier social période">
          <strong>
            Dossier social {dossier.periodKey}{" "}
            <span className="muted">
              ({dossier.periodFrom} → {dossier.periodTo}) · échéance DSN{" "}
              {dossier.dueDate} · {dossier.status}
            </span>
          </strong>
          <p className="hint">
            Préparé localement — dépôt connecteur = confirmation HITL.
            {dsnProfile
              ? ` Mode ${dsnProfile.connectorMode}${
                  dsnProfile.provider ? ` · ${dsnProfile.provider}` : ""
                }.`
              : " Configurez le connecteur DSN dans Ma SAS."}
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
          {dsnRuns.find((r) => r.dossierId === dossier.id) && (
            <p className="hint" style={{ marginTop: "0.5rem" }}>
              {(() => {
                const run = dsnRuns.find((r) => r.dossierId === dossier.id)!;
                return `Dépôt DSN #${run.id} · ${run.status}${
                  run.summary ? ` — ${run.summary}` : ""
                }`;
              })()}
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
            {(() => {
              const run = dsnRuns.find((r) => r.dossierId === dossier.id);
              if (
                dossier.status === "prepared" &&
                (!run || run.status === "refused" || run.status === "error")
              ) {
                return (
                  <button
                    type="button"
                    className="primary"
                    disabled={busy}
                    onClick={() => void onDsnDepositSubmit()}
                  >
                    Déposer DSN
                  </button>
                );
              }
              if (run?.status === "sent") {
                return (
                  <>
                    <button
                      type="button"
                      className="ghost"
                      disabled={busy}
                      onClick={() => void onDsnDepositResult(run.id, "accepted")}
                    >
                      Accepté
                    </button>
                    <button
                      type="button"
                      className="ghost"
                      disabled={busy}
                      onClick={() => void onDsnDepositResult(run.id, "refused")}
                    >
                      Refusé
                    </button>
                  </>
                );
              }
              return null;
            })()}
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

      <section className="panel">
        <div className="toolbar">
          <label className="field inline">
            Période
            <input
              type="month"
              value={periodYm}
              onChange={(e) => setPeriodYm(e.target.value)}
            />
          </label>
          <button
            type="button"
            disabled={busy}
            onClick={() => void onGenerate()}
          >
            Calculer la période
          </button>
          <button
            type="button"
            className="ghost"
            disabled={busy}
            onClick={() => void onExportDsn()}
          >
            Export DSN-oriented
          </button>
        </div>
        <p className="muted">
          Barème local versionné — à mettre à jour manuellement. Contrôle EC
          recommandé avant validation.
        </p>
      </section>

      <div className="grid-2">
        <section className="panel">
          <h2>Bulletins {periodYm}</h2>
          <table>
            <thead>
              <tr>
                <th>Salarié</th>
                <th>Brut</th>
                <th>Net</th>
                <th>Statut</th>
                <th>OD</th>
              </tr>
            </thead>
            <tbody>
              {payslips.map((p) => (
                <tr
                  key={p.id}
                  className={selectedId === p.id ? "selected" : ""}
                  onClick={() => setSelectedId(p.id)}
                >
                  <td>
                    {p.employeeCode}
                    <br />
                    <small>{p.employeeName}</small>
                  </td>
                  <td>{formatEuros(p.grossCents)}</td>
                  <td>{formatEuros(p.netCents)}</td>
                  <td>{PAYSLIP_STATUS_LABELS[p.status] ?? p.status}</td>
                  <td>{p.entryId ? `#${p.entryId}` : "—"}</td>
                </tr>
              ))}
              {payslips.length === 0 && (
                <tr>
                  <td colSpan={5}>
                    Aucun bulletin — lancez le calcul de période.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </section>

        <section className="panel">
          <h2>Détail</h2>
          {!selected && <p className="muted">Sélectionnez un bulletin.</p>}
          {selected && (
            <div className="stack">
              <p>
                <strong>
                  {selected.employeeCode} — {selected.employeeName}
                </strong>
                <br />
                <small>
                  {selected.periodYm} ·{" "}
                  {PAYSLIP_STATUS_LABELS[selected.status] ?? selected.status}
                </small>
              </p>
              <table>
                <thead>
                  <tr>
                    <th>Ligne</th>
                    <th>Base</th>
                    <th>Taux</th>
                    <th>Salarié</th>
                    <th>Employeur</th>
                  </tr>
                </thead>
                <tbody>
                  {selected.lines.map((l) => (
                    <tr key={`${l.code}-${l.lineNo}`}>
                      <td>{l.label}</td>
                      <td>{formatEuros(l.baseCents)}</td>
                      <td>{l.rateBp ? formatRateBp(l.rateBp) : "—"}</td>
                      <td>{formatEuros(l.employeeCents)}</td>
                      <td>{formatEuros(l.employerCents)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p>
                Cotis. salariales {formatEuros(selected.employeeChargesCents)} ·
                Cotis. patronales {formatEuros(selected.employerChargesCents)}
                {selected.pasCents > 0
                  ? ` · PAS ${formatEuros(selected.pasCents)}`
                  : ""}
              </p>
              <div className="toolbar">
                {selected.status === "draft" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void onValidate(selected.id)}
                  >
                    Valider le bulletin
                  </button>
                )}
                {selected.status === "validated" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void onBuildOd(selected.id)}
                  >
                    Générer OD brouillon
                  </button>
                )}
              </div>
            </div>
          )}
        </section>
      </div>

      <div className="grid-2">
        <section className="panel">
          <h2>Barème cotisations</h2>
          <table>
            <thead>
              <tr>
                <th>Valide depuis</th>
                <th>Libellé</th>
                <th>Payload</th>
              </tr>
            </thead>
            <tbody>
              {rates.map((r) => (
                <tr key={r.id}>
                  <td>{r.validFrom}</td>
                  <td>{r.label}</td>
                  <td>
                    <code>{r.payloadJson}</code>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <form className="stack" onSubmit={(e) => void onSaveRates(e)}>
            <div className="grid-2">
              <label className="field">
                Valide depuis
                <input
                  type="date"
                  value={rateForm.validFrom}
                  onChange={(e) =>
                    setRateForm({ ...rateForm, validFrom: e.target.value })
                  }
                />
              </label>
              <label className="field">
                Libellé
                <input
                  value={rateForm.label}
                  onChange={(e) =>
                    setRateForm({ ...rateForm, label: e.target.value })
                  }
                />
              </label>
              <label className="field">
                Taux salarial %
                <input
                  value={rateForm.employeeRate}
                  onChange={(e) =>
                    setRateForm({ ...rateForm, employeeRate: e.target.value })
                  }
                />
              </label>
              <label className="field">
                Taux patronal %
                <input
                  value={rateForm.employerRate}
                  onChange={(e) =>
                    setRateForm({ ...rateForm, employerRate: e.target.value })
                  }
                />
              </label>
            </div>
            <button type="submit" disabled={busy}>
              Enregistrer le barème
            </button>
          </form>
        </section>

        <section className="panel">
          <h2>DSN-oriented</h2>
          <p>
            Fichier plat CSV aligné sur les champs clés + checklist de
            contrôles. Le dépôt réseau passe par le connecteur HITL (dossier
            social) — aucun appel net-entreprises automatique.
          </p>
          {checklist.length > 0 && (
            <ul>
              {checklist.map((c) => (
                <li key={c.code}>
                  {c.ok ? "✓" : "✗"} {c.label}
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>

      <section className="panel">
        <h2>Journal envois DSN</h2>
        <p className="muted small">
          Audit trail L3 — soumissions / ack / refus HITL (channel dsn).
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
              {dsnJournal.length === 0 ? (
                <tr>
                  <td colSpan={6} className="muted">
                    Aucun dépôt DSN journalisé.
                  </td>
                </tr>
              ) : (
                dsnJournal.slice(0, 30).map((j) => (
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
      </section>
    </PageChrome>
  );
}
