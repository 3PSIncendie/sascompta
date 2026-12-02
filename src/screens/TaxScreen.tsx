import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { LabelWithHelp } from "../components/FieldHelp";
import { NewThirdPartyModal } from "../components/NewThirdPartyModal";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import { formatDeclarationDiff } from "../lib/declarationDiffs";
import { formatEuros, formatRateBp } from "../lib/money";
import {
  clearPrepareContext,
  loadPrepareContext,
} from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import type {
  AuxBalanceReport,
  DeclarationDossier,
  OrganismSendJournalEntry,
  ThirdParty,
  TvaEdiProfile,
  TvaEdiRun,
  VatCode,
  VatReport,
} from "../lib/types";

type Tab = "ca3" | "aux" | "codes" | "tiers";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

function directionLabel(direction: string): string {
  switch (direction) {
    case "collected":
      return "collectée";
    case "deductible":
      return "déductible";
    case "exempt":
      return "exonéré";
    case "reverse":
      return "autoliquidation";
    default:
      return direction;
  }
}

function defaultYearRange(): { from: string; to: string } {
  const y = new Date().getFullYear();
  return { from: `${y}-01-01`, to: `${y}-12-31` };
}

export function TaxScreen() {
  const prepared = loadPrepareContext("ca3");
  const defaults = defaultYearRange();
  const [tab, setTab] = useState<Tab>("ca3");
  const [fromDate, setFromDate] = useState(
    prepared?.periodFrom ?? defaults.from,
  );
  const [toDate, setToDate] = useState(prepared?.periodTo ?? defaults.to);
  const [vat, setVat] = useState<VatReport | null>(null);
  const [aux, setAux] = useState<AuxBalanceReport | null>(null);
  const [codes, setCodes] = useState<VatCode[]>([]);
  const [tiers, setTiers] = useState<ThirdParty[]>([]);
  const [dossier, setDossier] = useState<DeclarationDossier | null>(null);
  const [tvaProfile, setTvaProfile] = useState<TvaEdiProfile | null>(null);
  const [tvaRuns, setTvaRuns] = useState<TvaEdiRun[]>([]);
  const [tvaJournal, setTvaJournal] = useState<OrganismSendJournalEntry[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);

  async function refreshConnector() {
    if (PREVIEW || !isTauriRuntime()) {
      setTvaProfile({
        organizationId: 1,
        provider: "StubEDI (aperçu)",
        connectorMode: "local_stub",
        outboxDir: null,
        techId: "EDI-DEMO",
        partnerRef: null,
      });
      setTvaRuns([]);
      setTvaJournal([]);
      return;
    }
    try {
      const [p, runs, journal] = await Promise.all([
        api.getTvaEdiProfile(),
        api.listTvaEdiRuns(),
        api.listOrganismSendJournal("tva"),
      ]);
      setTvaProfile(p);
      setTvaRuns(runs);
      setTvaJournal(journal);
    } catch {
      /* connecteur optionnel */
    }
  }

  async function refresh() {
    setError(null);
    try {
      const [v, a, c, t] = await Promise.all([
        api.vatReport(fromDate, toDate),
        api.auxiliaryBalance(fromDate, toDate),
        api.listVatCodes(),
        api.listThirdParties(),
      ]);
      setVat(v);
      setAux(a);
      setCodes(c);
      setTiers(t);
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    let cancelled = false;
    async function boot() {
      const ctx = loadPrepareContext("ca3");
      if (ctx && !PREVIEW && isTauriRuntime()) {
        try {
          const d =
            ctx.dossierId > 0
              ? await api.getDeclarationDossier(ctx.dossierId)
              : await api.prepareCa3Dossier({
                  periodKey: ctx.periodKey,
                  dueDate: ctx.dueDate,
                });
          if (cancelled) return;
          setDossier(d);
          setFromDate(d.periodFrom);
          setToDate(d.periodTo);
          setTab("ca3");
        } catch (e) {
          if (!cancelled) setError(String(e));
        }
      } else if (ctx) {
        setFromDate(ctx.periodFrom);
        setToDate(ctx.periodTo);
        setTab("ca3");
      }
    }
    void boot();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fromDate, toDate]);

  async function exportVat() {
    const path = await save({
      defaultPath: `tva-ca3-${fromDate}_${toDate}.csv`,
      filters: [{ name: "CSV", extensions: ["csv"] }],
    });
    if (!path) return;
    try {
      await api.exportVatCsv(fromDate, toDate, String(path));
    } catch (e) {
      setError(String(e));
    }
  }

  async function exportAux() {
    const path = await save({
      defaultPath: "balance-auxiliaire-demo.csv",
      filters: [{ name: "CSV", extensions: ["csv"] }],
    });
    if (!path) return;
    try {
      await api.exportAuxCsv(fromDate, toDate, String(path));
    } catch (e) {
      setError(String(e));
    }
  }

  async function refreshDossier() {
    if (!dossier || PREVIEW || !isTauriRuntime()) return;
    try {
      const d = await api.refreshCa3Dossier(dossier.periodKey);
      setDossier(d);
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    }
  }

  async function onTvaEdiSubmit() {
    if (!dossier) return;
    const mode = tvaProfile?.connectorMode || "local_stub";
    const ok = window.confirm(
      mode === "partner_outbox"
        ? "Confirmer l’envoi HITL du dossier CA3 vers l’outbox partenaire EDI-TVA ? Aucun appel réseau."
        : "Confirmer la simulation TVA EDI (local_stub) pour ce dossier CA3 ? Aucun dépôt réel.",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setStatus("Connecteur TVA EDI (aperçu) — aucun réseau.");
      return;
    }
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const run = await api.tvaEdiSubmit({
        dossierId: dossier.id,
        hitlConfirmed: true,
      });
      setStatus(run.summary ?? "Soumission TVA EDI enregistrée");
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onTvaEdiResult(
    runId: number,
    outcome: "accepted" | "refused",
  ) {
    const ok = window.confirm(
      outcome === "accepted"
        ? "Enregistrer l’acceptation partenaire TVA EDI (HITL) ?"
        : "Enregistrer le refus partenaire TVA EDI (HITL) ?",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(`Résultat TVA EDI ${outcome} (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const run = await api.tvaEdiRecordResult({
        runId,
        outcome,
        hitlConfirmed: true,
      });
      setStatus(run.summary ?? "Résultat TVA EDI enregistré");
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const diffLabel = dossier ? formatDeclarationDiff(dossier) : null;
  const dossierRun = dossier
    ? tvaRuns.find((r) => r.dossierId === dossier.id)
    : undefined;

  return (
    <PageChrome
      className="panel"
      header={
        <header className="panel-head">
          <div>
            <h1>TVA &amp; tiers</h1>
            <p>
              Codes TVA, ventilation, balance auxiliaire et{" "}
              <LabelWithHelp topic="ca3">brouillon CA3</LabelWithHelp>.
            </p>
          </div>
        </header>
      }
    >
      <aside className="help-callout">
        <strong>Rappel</strong>
        <p>
          SasCompta prépare un brouillon (y compris{" "}
          <LabelWithHelp topic="autoliquidationBtp">
            autoliquidation BTP
          </LabelWithHelp>
          ). Le dépôt officiel passe par un connecteur EDI/partenaire HITL (ou
          impôts.gouv). Aucun envoi réseau automatique.
        </p>
      </aside>

      {status && <div className="ok-banner">{status}</div>}

      {dossier && (
        <section className="help-callout" aria-label="Dossier CA3 période">
          <strong>
            Dossier CA3 {dossier.periodKey}{" "}
            <span className="muted">
              ({dossier.periodFrom} → {dossier.periodTo}) · échéance{" "}
              {dossier.dueDate} · {dossier.status}
            </span>
          </strong>
          <p className="hint">
            Préparé localement — envoi connecteur = confirmation HITL.
            {tvaProfile
              ? ` Mode ${tvaProfile.connectorMode}${
                  tvaProfile.provider ? ` · ${tvaProfile.provider}` : ""
                }.`
              : " Configurez le connecteur TVA EDI dans Ma SAS."}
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
              Pièces / points manquants :{" "}
              {dossier.missing.map((m) => m.label).join(" · ")}
            </p>
          )}
          {diffLabel && (
            <p className="hint" style={{ marginTop: "0.5rem" }}>
              {diffLabel}
            </p>
          )}
          {dossierRun && (
            <p className="hint" style={{ marginTop: "0.5rem" }}>
              Envoi TVA EDI #{dossierRun.id} · {dossierRun.status}
              {dossierRun.summary ? ` — ${dossierRun.summary}` : ""}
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
            {dossier.status === "prepared" &&
              (!dossierRun ||
                dossierRun.status === "refused" ||
                dossierRun.status === "error") && (
                <button
                  type="button"
                  className="primary"
                  disabled={busy}
                  onClick={() => void onTvaEdiSubmit()}
                >
                  Envoyer CA3 (EDI)
                </button>
              )}
            {dossierRun?.status === "sent" && (
              <>
                <button
                  type="button"
                  className="ghost"
                  disabled={busy}
                  onClick={() => void onTvaEdiResult(dossierRun.id, "accepted")}
                >
                  Accepté
                </button>
                <button
                  type="button"
                  className="ghost"
                  disabled={busy}
                  onClick={() => void onTvaEdiResult(dossierRun.id, "refused")}
                >
                  Refusé
                </button>
              </>
            )}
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

      <div className="tabs">
        {(
          [
            ["ca3", "Brouillon CA3"],
            ["aux", "Balance auxiliaire"],
            ["codes", "Codes TVA"],
            ["tiers", "Tiers"],
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            className={tab === id ? "active" : ""}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="toolbar">
        <label>
          Du
          <input
            type="date"
            value={fromDate}
            onChange={(e) => setFromDate(e.target.value)}
          />
        </label>
        <label>
          Au
          <input
            type="date"
            value={toDate}
            onChange={(e) => setToDate(e.target.value)}
          />
        </label>
        <button
          type="button"
          className="primary"
          onClick={() => void refresh()}
        >
          Actualiser
        </button>
      </div>

      {error && <div className="error">{error}</div>}

      {tab === "ca3" && vat && (
        <>
          <div className="summary-strip">
            <span>
              Collectée <strong>{formatEuros(vat.collectedCents)}</strong>
            </span>
            <span>
              Déductible <strong>{formatEuros(vat.deductibleCents)}</strong>
            </span>
            <span>
              Net à payer <strong>{formatEuros(vat.netCents)}</strong>
            </span>
            <button
              type="button"
              className="ghost"
              onClick={() => void exportVat()}
            >
              Export CSV
            </button>
          </div>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Code</th>
                  <th>Libellé</th>
                  <th>Sens</th>
                  <th>Taux</th>
                  <th className="num">Base HT</th>
                  <th className="num">TVA</th>
                </tr>
              </thead>
              <tbody>
                {vat.lines.map((l) => (
                  <tr key={l.code}>
                    <td>{l.code}</td>
                    <td>{l.label}</td>
                    <td>{directionLabel(l.direction)}</td>
                    <td>{formatRateBp(l.rateBp)}</td>
                    <td className="num">{formatEuros(l.baseCents)}</td>
                    <td className="num">{formatEuros(l.vatCents)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          <h2 className="section-title">Journal envois TVA EDI</h2>
          <p className="muted small">
            Audit trail L3 — soumissions / ack / refus HITL (channel tva).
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
                {tvaJournal.length === 0 ? (
                  <tr>
                    <td colSpan={6} className="muted">
                      Aucun envoi TVA journalisé.
                    </td>
                  </tr>
                ) : (
                  tvaJournal.slice(0, 30).map((j) => (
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
        </>
      )}

      {tab === "aux" && aux && (
        <>
          <div className="btn-row" style={{ marginBottom: "0.75rem" }}>
            <button
              type="button"
              className="ghost"
              onClick={() => void exportAux()}
            >
              Export CSV
            </button>
          </div>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Compte</th>
                  <th>Libellé</th>
                  <th>Auxiliaire</th>
                  <th>Libellé auxiliaire</th>
                  <th className="num">Débit</th>
                  <th className="num">Crédit</th>
                  <th className="num">Solde D</th>
                  <th className="num">Solde C</th>
                </tr>
              </thead>
              <tbody>
                {aux.rows.map((r) => (
                  <tr key={`${r.accountNumber}-${r.auxCode}`}>
                    <td>{r.accountNumber}</td>
                    <td>{r.accountLabel}</td>
                    <td>{r.auxCode}</td>
                    <td>{r.auxLabel}</td>
                    <td className="num">{formatEuros(r.debitCents)}</td>
                    <td className="num">{formatEuros(r.creditCents)}</td>
                    <td className="num">{formatEuros(r.soldeDebitCents)}</td>
                    <td className="num">{formatEuros(r.soldeCreditCents)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}

      {tab === "codes" && (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Code</th>
                <th>Libellé</th>
                <th>Taux</th>
                <th>Sens</th>
              </tr>
            </thead>
            <tbody>
              {codes.map((c) => (
                <tr key={c.code}>
                  <td>{c.code}</td>
                  <td>{c.label}</td>
                  <td>{formatRateBp(c.rateBp)}</td>
                  <td>{directionLabel(c.direction)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {tab === "tiers" && (
        <>
          <div className="toolbar">
            <button
              type="button"
              className="primary"
              onClick={() => setCreateOpen(true)}
            >
              Nouveau tiers
            </button>
            <span className="muted small">
              Même formulaire que sur devis / factures (SIRET, adresse, e-mail).
            </span>
          </div>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Code</th>
                  <th>Nom</th>
                  <th>Type</th>
                  <th>Compte</th>
                  <th>SIRET</th>
                  <th>E-mail</th>
                </tr>
              </thead>
              <tbody>
                {tiers.map((t) => (
                  <tr key={t.id}>
                    <td>{t.code}</td>
                    <td>{t.name}</td>
                    <td>{t.kind === "supplier" ? "Fournisseur" : "Client"}</td>
                    <td>{t.accountNumber}</td>
                    <td>{t.siret || "—"}</td>
                    <td>{t.email || "—"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <NewThirdPartyModal
            open={createOpen}
            onClose={() => setCreateOpen(false)}
            onCreated={() => {
              void refresh();
            }}
            existing={tiers}
            defaultKind="customer"
            allowAnyKind
          />
        </>
      )}
    </PageChrome>
  );
}
