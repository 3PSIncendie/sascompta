import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { LabelWithHelp } from "../components/FieldHelp";
import { NewThirdPartyModal } from "../components/NewThirdPartyModal";
import { OrganismSendJournalTable } from "../components/OrganismSendJournalTable";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import { formatDeclarationDiff } from "../lib/declarationDiffs";
import {
  liasseDueForFyEnd,
  nextCfeDue,
  nextCvaeDue,
  nextIsAcompteDue,
} from "../lib/deadlines";
import { formatEuros, formatRateBp } from "../lib/money";
import {
  confirmOrganismResult,
  confirmOrganismSubmit,
} from "../lib/organismSend";
import {
  clearPrepareContext,
  loadPrepareContext,
} from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import { excludeWorkspaceSelfCustomers } from "../modules/tax/thirdParty";
import type {
  AuxBalanceReport,
  DeclarationDossier,
  Organization,
  OrganismSendJournalEntry,
  ThirdParty,
  TvaEdiProfile,
  TvaEdiRun,
  VatCode,
  VatReport,
} from "../lib/types";

type Tab = "ca3" | "is" | "aux" | "codes" | "tiers";

function summaryCents(
  summary: Record<string, unknown> | null | undefined,
  key: string,
): number | null {
  if (!summary) return null;
  const v = summary[key];
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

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

export function TaxScreen({
  organization = null,
}: {
  organization?: Organization | null;
}) {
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
  const [editingTier, setEditingTier] = useState<ThirdParty | null>(null);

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
      setTiers(excludeWorkspaceSelfCustomers(t, organization));
      await refreshConnector();
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    let cancelled = false;
    async function boot() {
      const ctxIs = loadPrepareContext("is");
      const ctxLiasse = loadPrepareContext("liasse");
      const ctxCfe = loadPrepareContext("cfe");
      const ctxCvae = loadPrepareContext("cvae");
      const ctxCa3 = loadPrepareContext("ca3");
      const ctx = ctxIs ?? ctxLiasse ?? ctxCfe ?? ctxCvae ?? ctxCa3;
      if (!ctx) return;

      const fiscalTab =
        ctx.kind === "is" ||
        ctx.kind === "liasse" ||
        ctx.kind === "cfe" ||
        ctx.kind === "cvae";

      if (!PREVIEW && isTauriRuntime()) {
        try {
          let d: DeclarationDossier;
          if (ctx.dossierId > 0) {
            d = await api.getDeclarationDossier(ctx.dossierId);
          } else if (ctx.kind === "is") {
            d = await api.prepareIsDossier({
              periodKey: ctx.periodKey,
              dueDate: ctx.dueDate,
            });
          } else if (ctx.kind === "liasse") {
            d = await api.prepareLiasseDossier({
              periodKey: ctx.periodKey,
              dueDate: ctx.dueDate,
            });
          } else if (ctx.kind === "cfe") {
            d = await api.prepareCfeDossier({
              periodKey: ctx.periodKey,
              dueDate: ctx.dueDate,
            });
          } else if (ctx.kind === "cvae") {
            d = await api.prepareCvaeDossier({
              periodKey: ctx.periodKey,
              dueDate: ctx.dueDate,
            });
          } else {
            d = await api.prepareCa3Dossier({
              periodKey: ctx.periodKey,
              dueDate: ctx.dueDate,
            });
          }
          if (cancelled) return;
          setDossier(d);
          setFromDate(d.periodFrom);
          setToDate(d.periodTo);
          setTab(fiscalTab ? "is" : "ca3");
          if (ctx.intent === "send" && d.kind === "ca3") {
            setStatus(
              "Envoi depuis Accueil/Agenda — confirmez « Envoyer CA3 (EDI) » ou Accepté/Refusé ci-dessous (HITL).",
            );
          } else if (fiscalTab) {
            setStatus(
              "Dossier fiscal local — paiement / dépôt = HITL hors app.",
            );
          }
        } catch (e) {
          if (!cancelled) setError(String(e));
        }
      } else {
        setFromDate(ctx.periodFrom);
        setToDate(ctx.periodTo);
        setTab(fiscalTab ? "is" : "ca3");
        if (ctx.intent === "send" && ctx.kind === "ca3") {
          setStatus(
            "Envoi depuis Accueil/Agenda — confirmez « Envoyer CA3 (EDI) » ci-dessous (HITL).",
          );
        }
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
      const d =
        dossier.kind === "is"
          ? await api.refreshIsDossier(dossier.periodKey)
          : dossier.kind === "liasse"
            ? await api.refreshLiasseDossier(dossier.periodKey)
            : dossier.kind === "cfe"
              ? await api.refreshCfeDossier(dossier.periodKey)
              : dossier.kind === "cvae"
                ? await api.refreshCvaeDossier(dossier.periodKey)
                : await api.refreshCa3Dossier(dossier.periodKey);
      setDossier(d);
      if (d.kind === "ca3") await refreshConnector();
    } catch (e) {
      setError(String(e));
    }
  }

  async function prepareLocalTax(kind: "cfe" | "cvae") {
    const today = new Date();
    const todayYmd = [
      today.getFullYear(),
      String(today.getMonth() + 1).padStart(2, "0"),
      String(today.getDate()).padStart(2, "0"),
    ].join("-");
    const dueDate =
      kind === "cfe" ? nextCfeDue(todayYmd) : nextCvaeDue(todayYmd);

    if (PREVIEW || !isTauriRuntime()) {
      setStatus(`Dossier ${kind.toUpperCase()} (aperçu) — échéance ${dueDate}.`);
      setTab("is");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const d =
        kind === "cfe"
          ? await api.prepareCfeDossier({ dueDate })
          : await api.prepareCvaeDossier({ dueDate });
      setDossier(d);
      setFromDate(d.periodFrom);
      setToDate(d.periodTo);
      setTab("is");
      setStatus(`Dossier ${kind.toUpperCase()} ${d.periodKey} préparé.`);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function prepareIsNow(kind: "is" | "liasse") {
    const today = new Date();
    const todayYmd = [
      today.getFullYear(),
      String(today.getMonth() + 1).padStart(2, "0"),
      String(today.getDate()).padStart(2, "0"),
    ].join("-");
    const dueDate =
      kind === "is"
        ? nextIsAcompteDue(todayYmd)
        : liasseDueForFyEnd(toDate.slice(0, 4) + "-12-31");

    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        kind === "is"
          ? `Dossier IS (aperçu) — échéance ${dueDate}.`
          : `Dossier liasse (aperçu) — échéance ${dueDate}.`,
      );
      setTab("is");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const d =
        kind === "is"
          ? await api.prepareIsDossier({ dueDate })
          : await api.prepareLiasseDossier({ dueDate });
      setDossier(d);
      setFromDate(d.periodFrom);
      setToDate(d.periodTo);
      setTab("is");
      setStatus(
        kind === "is"
          ? `Dossier IS ${d.periodKey} préparé (estimation PME simplifiée).`
          : `Dossier liasse ${d.periodKey} préparé (brouillon local).`,
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onTvaEdiSubmit() {
    if (!dossier) return;
    const mode = tvaProfile?.connectorMode || "local_stub";
    if (!confirmOrganismSubmit("tva", mode)) return;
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
    if (!confirmOrganismResult("tva", outcome)) return;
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
            <h1>TVA &amp; fiscal</h1>
            <p>
              Codes TVA,{" "}
              <LabelWithHelp topic="ca3">brouillon CA3</LabelWithHelp>, acomptes
              IS / liasse (estimation simplifiée) et balance auxiliaire.
            </p>
          </div>
        </header>
      }
    >
      <aside className="help-callout">
        <strong>Rappel</strong>
        <p>
          SasCompta prépare des brouillons (CA3, IS simplifié, liasse-oriented —
          y compris{" "}
          <LabelWithHelp topic="autoliquidationBtp">
            autoliquidation BTP
          </LabelWithHelp>
          ). Dépôt / paiement officiel = HITL (EDI partenaire ou impôts.gouv).
          Aucun envoi ni prélèvement automatique.
        </p>
      </aside>

      {status && <div className="ok-banner">{status}</div>}

      {dossier && (
        <section
          className="help-callout"
          aria-label={
            dossier.kind === "is"
              ? "Dossier acompte IS"
              : dossier.kind === "liasse"
                ? "Dossier liasse"
                : dossier.kind === "cfe"
                  ? "Dossier CFE"
                  : dossier.kind === "cvae"
                    ? "Dossier CVAE"
                    : "Dossier CA3 période"
          }
        >
          <strong>
            {dossier.kind === "is"
              ? "Dossier IS"
              : dossier.kind === "liasse"
                ? "Dossier liasse"
                : dossier.kind === "cfe"
                  ? "Dossier CFE"
                  : dossier.kind === "cvae"
                    ? "Dossier CVAE"
                    : "Dossier CA3"}{" "}
            {dossier.periodKey}{" "}
            <span className="muted">
              ({dossier.periodFrom} → {dossier.periodTo}) · échéance{" "}
              {dossier.dueDate} · {dossier.status}
            </span>
          </strong>
          <p className="hint">
            {dossier.kind === "ca3" ? (
              <>
                Préparé localement — envoi connecteur = confirmation HITL.
                {tvaProfile
                  ? ` Mode ${tvaProfile.connectorMode}${
                      tvaProfile.provider ? ` · ${tvaProfile.provider}` : ""
                    }.`
                  : " Configurez le connecteur TVA EDI dans Ma SAS."}
              </>
            ) : dossier.kind === "cfe" || dossier.kind === "cvae" ? (
              <>
                Brouillon local — reportez le montant de l’avis DGFiP. Paiement =
                HITL hors app. Activez CFE/CVAE dans Ma SAS pour l’agenda.
              </>
            ) : (
              <>
                Brouillon local (résultat comptable → IS PME 15&nbsp;%/25&nbsp;%).
                Pas de télédéclaration ni paiement automatique.
              </>
            )}
          </p>
          {(dossier.kind === "is" || dossier.kind === "liasse") && (
            <p className="hint" style={{ marginTop: "0.35rem" }}>
              {(() => {
                const res = summaryCents(
                  dossier.summary as Record<string, unknown>,
                  "resultatCents",
                );
                const est = summaryCents(
                  dossier.summary as Record<string, unknown>,
                  "estimatedIsCents",
                );
                const ac = summaryCents(
                  dossier.summary as Record<string, unknown>,
                  "suggestedAcompteCents",
                );
                const parts: string[] = [];
                if (res !== null) parts.push(`Résultat ${formatEuros(res)}`);
                if (est !== null) parts.push(`IS estimé ${formatEuros(est)}`);
                if (ac !== null && dossier.kind === "is") {
                  parts.push(`Acompte proposé ${formatEuros(ac)}`);
                }
                return parts.join(" · ") || "Agrégats en cours de calcul.";
              })()}
            </p>
          )}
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
          {dossier.kind === "ca3" && dossierRun && (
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
            {dossier.kind === "ca3" &&
              dossier.status === "prepared" &&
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
            {dossier.kind === "ca3" && dossierRun?.status === "sent" && (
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
            ["is", "IS / liasse"],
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

      {tab !== "is" && (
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
      )}

      {error && <div className="error">{error}</div>}

      {tab === "is" && (
        <section className="help-callout" aria-label="IS et liasse">
          <strong>IS, liasse, CFE &amp; CVAE (brouillon)</strong>
          <p className="hint">
            IS : estimation locale sur le résultat comptable (PME 15&nbsp;% /
            25&nbsp;%). CFE / CVAE : dossiers locaux si activés dans Ma SAS —
            reportez l’avis, pas de calcul auto. Paiement / dépôt = HITL.
          </p>
          <div className="btn-row" style={{ marginTop: "0.75rem" }}>
            <button
              type="button"
              className="primary"
              disabled={busy}
              onClick={() => void prepareIsNow("is")}
            >
              Préparer acompte IS
            </button>
            <button
              type="button"
              className="ghost"
              disabled={busy}
              onClick={() => void prepareIsNow("liasse")}
            >
              Préparer liasse
            </button>
            <button
              type="button"
              className="ghost"
              disabled={busy}
              onClick={() => void prepareLocalTax("cfe")}
            >
              Préparer CFE
            </button>
            <button
              type="button"
              className="ghost"
              disabled={busy}
              onClick={() => void prepareLocalTax("cvae")}
            >
              Préparer CVAE
            </button>
          </div>
        </section>
      )}

      {tab === "ca3" && vat && (
        <>
          <div className="summary-strip">
            <span>
              Collectée (44571){" "}
              <strong>{formatEuros(vat.collectedCents)}</strong>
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
          <OrganismSendJournalTable
            entries={tvaJournal}
            emptyLabel="Aucun envoi TVA journalisé."
          />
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
              onClick={() => {
                setEditingTier(null);
                setCreateOpen(true);
              }}
            >
              Nouveau tiers
            </button>
            <span className="muted small">
              Clients / fournisseurs : SIRET, adresse, e-mail, IBAN/BIC (SEPA
              HITL).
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
                  <th>IBAN</th>
                  <th>BIC</th>
                  <th></th>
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
                    <td className="mono">{t.iban || "—"}</td>
                    <td className="mono">{t.bic || "—"}</td>
                    <td>
                      <button
                        type="button"
                        className="ghost"
                        onClick={() => {
                          setEditingTier(t);
                          setCreateOpen(true);
                        }}
                      >
                        Modifier
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <NewThirdPartyModal
            open={createOpen}
            onClose={() => {
              setCreateOpen(false);
              setEditingTier(null);
            }}
            onCreated={() => {
              void refresh();
            }}
            onUpdated={() => {
              void refresh();
            }}
            existing={tiers}
            defaultKind="customer"
            allowAnyKind
            editing={editingTier}
            organization={organization}
          />
        </>
      )}
    </PageChrome>
  );
}
