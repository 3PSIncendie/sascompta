import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { OrganismSendJournalTable } from "../components/OrganismSendJournalTable";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import { formatDeclarationDiff } from "../lib/declarationDiffs";
import { formatEuros } from "../lib/money";
import {
  confirmOrganismResult,
  confirmOrganismSubmit,
} from "../lib/organismSend";
import {
  clearPrepareContext,
  loadPrepareContext,
} from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import {
  confirmDsnEnrichedExport,
  DSN_SECTION_LABELS,
  parseDsnChecklistJson,
  previewDsnExportFallback,
} from "../modules/hr/dsn";
import {
  formatRateBp,
  PAYSLIP_STATUS_LABELS,
  parseRateToBp,
  rateBpToInput,
} from "../modules/hr/format";
import { previewPayslips, previewSocialRates } from "../modules/hr/preview";
import type {
  DeclarationDossier,
  DsnDepositProfile,
  DsnDepositRun,
  DsnExportPreview,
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
  const [dsnPreview, setDsnPreview] = useState<DsnExportPreview | null>(null);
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
  const [pasRateInput, setPasRateInput] = useState("");

  const selected = payslips.find((p) => p.id === selectedId) ?? null;

  useEffect(() => {
    setPasRateInput(rateBpToInput(selected?.pasRateBp));
  }, [selected?.id, selected?.pasRateBp]);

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
          if (ctx.intent === "send") {
            setStatus(
              "Dépôt depuis Accueil/Agenda — confirmez « Déposer DSN » ou Accepté/Refusé ci-dessous (HITL).",
            );
          }
        } catch (e) {
          if (!cancelled) setError(String(e));
        }
      } else {
        setPeriodYm(ctx.periodKey);
        if (ctx.intent === "send") {
          setStatus(
            "Dépôt depuis Accueil/Agenda — confirmez « Déposer DSN » ci-dessous (HITL).",
          );
        }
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
    if (!confirmOrganismSubmit("dsn", mode)) return;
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
    if (!confirmOrganismResult("dsn", outcome)) return;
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

  async function onRecalcPas(slip: Payslip) {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus("Aperçu : recalcul PAS simulé (HITL).");
        return;
      }
      const rateBp = parseRateToBp(pasRateInput);
      const p = await api.computePayslip(
        slip.employeeId,
        slip.periodYm,
        rateBp,
      );
      setStatus(
        `PAS ${p.employeeCode} : ${
          p.pasRateBp != null ? formatRateBp(p.pasRateBp) : "0 %"
        } → ${formatEuros(p.pasCents)} (brouillon, HITL)`,
      );
      setSelectedId(p.id);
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

  async function onPreviewDsn() {
    setBusy(true);
    setError(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setDsnPreview(previewDsnExportFallback(periodYm));
        setStatus("Aperçu : checklist DSN enrichie (navigateur) — aucun fichier écrit.");
        return;
      }
      const preview = await api.previewDsnExport(periodYm);
      setDsnPreview(preview);
      setStatus(
        preview.allBlockingOk
          ? `Checklist DSN ${periodYm} prête — relisez puis exportez (HITL).`
          : `Checklist DSN ${periodYm} : points bloquants à corriger avant export.`,
      );
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onExportDsn() {
    setError(null);
    setDsn(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        const preview = previewDsnExportFallback(periodYm);
        setDsnPreview(preview);
        if (!confirmDsnEnrichedExport(periodYm)) return;
        setStatus(
          "Aperçu : export DSN enrichi (JSON + CSV) — dépôt net-entreprises = connecteur HITL / M11.",
        );
        return;
      }
      // Charge / rafraîchit la checklist avant confirm HITL.
      const preview = await api.previewDsnExport(periodYm);
      setDsnPreview(preview);
      if (!confirmDsnEnrichedExport(periodYm)) return;
      setBusy(true);
      const path = await save({
        defaultPath: `dsn-assisted-${periodYm}.json`,
        filters: [
          { name: "JSON DSN enrichi", extensions: ["json"] },
          { name: "CSV", extensions: ["csv"] },
        ],
      });
      if (!path) return;
      const run = await api.exportDsnOriented(periodYm, path);
      setDsn(run);
      setStatus(
        `Export DSN enrichi enregistré — ${run.path ?? path} (+ CSV voisin). Aucun dépôt automatique.`,
      );
      if (dossier) {
        try {
          const d = await api.refreshSocialDossier(dossier.periodKey);
          setDossier(d);
        } catch {
          /* dossier optionnel */
        }
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  const checklist = dsnPreview?.checklist?.length
    ? dsnPreview.checklist
    : parseDsnChecklistJson(dsn?.checklistJson);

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
              écritures OD en brouillon. Export DSN enrichi assisté (M10) +
              connecteur dépôt HITL — aucun appel net-entreprises automatique.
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
            onClick={() => void onPreviewDsn()}
          >
            Checklist DSN
          </button>
          <button
            type="button"
            className="ghost"
            disabled={busy}
            onClick={() => void onExportDsn()}
          >
            Export DSN enrichi
          </button>
        </div>
        <p className="muted">
          Barème local versionné — à mettre à jour manuellement. Contrôle EC
          recommandé avant validation. L’export M10 prépare un paquet local
          (JSON + CSV) ; le dépôt organisme reste une confirmation séparée.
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
              {selected.status === "draft" && (
                <label className="field">
                  Taux PAS (%) — éditable HITL
                  <input
                    inputMode="decimal"
                    placeholder="ex. 3,5"
                    value={pasRateInput}
                    onChange={(e) => setPasRateInput(e.target.value)}
                  />
                  <small className="muted">
                    Prérempli depuis le défaut salarié à la génération ;
                    recalcul manuel, sans post ledger.
                  </small>
                </label>
              )}
              <div className="toolbar">
                {selected.status === "draft" && (
                  <>
                    <button
                      type="button"
                      className="ghost"
                      disabled={busy}
                      onClick={() => void onRecalcPas(selected)}
                    >
                      Recalculer PAS
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void onValidate(selected.id)}
                    >
                      Valider le bulletin
                    </button>
                  </>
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

        <section className="panel" aria-label="Export DSN enrichi assisté">
          <h2>DSN enrichi assisté (M10)</h2>
          <p>
            Paquet local aligné sur les concepts DSN (entreprise, établissement,
            individus, contrats, rémunérations, cotisations agrégées) +
            checklist. Pas un fichier émettable net-entreprises — le dépôt
            passe par le connecteur HITL du dossier social.
          </p>
          {dsnPreview && (
            <div className="stack" style={{ marginBottom: "0.75rem" }}>
              <p className="hint">
                {dsnPreview.organizationName} · SIREN {dsnPreview.siren}
                {dsnPreview.siret ? ` · SIRET ${dsnPreview.siret}` : ""} ·{" "}
                {dsnPreview.employeeCount} individu(s) ·{" "}
                {dsnPreview.contractCount} contrat(s) ·{" "}
                {dsnPreview.validatedCount}/{dsnPreview.payslipCount}{" "}
                bulletin(s) validé(s)
                {dsnPreview.allBlockingOk ? " · prêt export" : " · points à traiter"}
              </p>
              <p className="muted small">
                Sections : {Object.values(DSN_SECTION_LABELS).join(" · ")}
              </p>
              <p className="muted small">
                Totaux : brut {formatEuros(dsnPreview.grossCents)} · cotis. sal.{" "}
                {formatEuros(dsnPreview.employeeChargesCents)} · cotis. pat.{" "}
                {formatEuros(dsnPreview.employerChargesCents)} · net{" "}
                {formatEuros(dsnPreview.netCents)}
                {dsnPreview.pasCents > 0
                  ? ` · PAS ${formatEuros(dsnPreview.pasCents)}`
                  : ""}
              </p>
            </div>
          )}
          {checklist.length > 0 ? (
            <ul className="deadline-list">
              {checklist.map((c) => (
                <li key={c.code} className={c.ok ? "ok" : "error"}>
                  {c.ok ? "✓" : "✗"} {c.label}
                  {c.detail ? (
                    <span className="muted"> — {c.detail}</span>
                  ) : null}
                </li>
              ))}
            </ul>
          ) : (
            <p className="muted">
              Lancez « Checklist DSN » pour prévisualiser les contrôles, puis
              « Export DSN enrichi » (confirmation HITL, fichiers locaux
              uniquement).
            </p>
          )}
          {dsn?.path && (
            <p className="ok" style={{ marginTop: "0.5rem" }}>
              Dernier export : {dsn.path}
            </p>
          )}
        </section>
      </div>

      <section className="panel">
        <h2>Journal envois DSN</h2>
        <p className="muted small">
          Audit trail L3 — soumissions / ack / refus HITL (channel dsn).
        </p>
        <OrganismSendJournalTable
          entries={dsnJournal}
          emptyLabel="Aucun dépôt DSN journalisé."
        />
      </section>
    </PageChrome>
  );
}
