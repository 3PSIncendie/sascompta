import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import logo3psi from "../assets/brand/3psi-logo.png";
import { DeclarationDossiersPanel } from "../components/DeclarationDossiersPanel";
import { L4MonthlyReviewPanel } from "../components/L4MonthlyReviewPanel";
import { OrganismSendJournalPanel } from "../components/OrganismSendJournalPanel";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import {
  homeKpiFilters,
  mergeHomeKpis,
  previewHomeKpis,
  type HomeKpis,
  type HomePeriod,
} from "../lib/homeKpis";
import { formatEuros } from "../lib/money";
import {
  acceptActionLabelFr,
  addDaysYmd,
  autonomyLabel,
  confidenceLabelFr,
  domainLabelFr,
  prioritizeProposals,
  previewProposalInbox,
  todayYmd,
  type AutonomyLevel,
  type Proposal,
  type ProposalInbox,
} from "../lib/proposals";
import { savePrepareContext } from "../lib/prepareContext";
import { reminderPdfDefaultFileName } from "../modules/billing/payments";
import { isTauriRuntime } from "../lib/updater";
import type {
  BankReconciliationSnapshot,
  NavId,
  WorkspaceInfo,
} from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

interface Props {
  workspace: WorkspaceInfo;
  onNavigate: (id: NavId) => void;
}

export function HomeScreen({ workspace, onNavigate }: Props) {
  const [period, setPeriod] = useState<HomePeriod>(
    () => homeKpiFilters(workspace.fiscalYear).period,
  );
  const [kpis, setKpis] = useState<HomeKpis | null>(null);
  const [inbox, setInbox] = useState<ProposalInbox | null>(null);
  const [bankSnap, setBankSnap] = useState<BankReconciliationSnapshot | null>(
    null,
  );
  const [error, setError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<number | null>(null);
  const [dismissId, setDismissId] = useState<number | null>(null);
  const [dismissReason, setDismissReason] = useState("");
  const [expandedId, setExpandedId] = useState<number | null>(null);

  async function refreshInbox() {
    if (PREVIEW || !isTauriRuntime()) {
      setInbox(previewProposalInbox());
      return;
    }
    const next = await api.syncProposals();
    setInbox(next);
  }

  useEffect(() => {
    let cancelled = false;
    const {
      period: nextPeriod,
      month,
      fyToDate,
    } = homeKpiFilters(workspace.fiscalYear);
    setPeriod(nextPeriod);

    async function load() {
      setLoading(true);
      setError(null);
      if (PREVIEW || !isTauriRuntime()) {
        if (!cancelled) {
          setKpis(previewHomeKpis());
          setInbox(previewProposalInbox());
          setBankSnap({
            bankAccount: "512",
            ledgerDebitCents: 0,
            ledgerCreditCents: 0,
            ledgerBalanceCents: 0,
            pendingBankImports: 1,
            openMatchCandidates: 1,
            sepaRunsCount: 0,
            notes: "Aperçu — file banque.",
          });
          setLoading(false);
        }
        return;
      }
      try {
        const [monthPack, fyPack, nextInbox, snap] = await Promise.all([
          api.annualStatements(month),
          api.annualStatements(fyToDate),
          api.syncProposals(),
          api.bankReconciliationSnapshot().catch(() => null),
        ]);
        if (!cancelled) {
          setKpis(mergeHomeKpis(monthPack, fyPack));
          setInbox(nextInbox);
          setBankSnap(snap);
        }
      } catch (e) {
        if (!cancelled) {
          setKpis(null);
          setInbox(null);
          setBankSnap(null);
          setError(String(e));
        }
      } finally {
        if (!cancelled) setLoading(false);
      }
    }

    void load();
    return () => {
      cancelled = true;
    };
  }, [workspace.fiscalYear, workspace.path]);

  const org = workspace.organization;
  const autonomy = (inbox?.autonomyLevel ?? "L1") as AutonomyLevel | string;
  const priority = prioritizeProposals(inbox?.proposals ?? [], 7);
  const canAccept = autonomy !== "L0";

  async function onAccept(p: Proposal) {
    setActionError(null);
    setStatus(null);
    setBusyId(p.id);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(
          p.type === "issue_reminder"
            ? `Aperçu : « ${p.title} » proposerait d’enregistrer le PDF relance (pas d’email).`
            : `Aperçu : « ${p.title} » serait acceptée.`,
        );
        return;
      }

      // Relance Accueil : même PDF local que Relances, puis marque « envoyée ».
      // Annuler la boîte de dialogue = ne pas accepter (HITL, pas d’email).
      if (p.type === "issue_reminder") {
        const reminderId = Number(
          p.payload?.reminderId ?? p.impact?.reminderId,
        );
        if (!Number.isFinite(reminderId) || reminderId <= 0) {
          throw new Error("Proposition relance sans reminderId");
        }
        const level = Number(p.payload?.level ?? p.impact?.level ?? 7);
        const invoiceId = Number(
          p.payload?.invoiceId ?? p.impact?.invoiceId ?? reminderId,
        );
        const invoiceNumber =
          (typeof p.payload?.invoiceNumber === "string" &&
            p.payload.invoiceNumber) ||
          (typeof p.impact?.invoiceNumber === "string" &&
            p.impact.invoiceNumber) ||
          null;
        const path = await save({
          defaultPath: reminderPdfDefaultFileName({
            level: Number.isFinite(level) ? level : 7,
            invoiceNumber,
            invoiceId: Number.isFinite(invoiceId) ? invoiceId : reminderId,
          }),
          filters: [{ name: "PDF", extensions: ["pdf"] }],
        });
        if (!path) {
          setStatus("PDF relance annulé — proposition toujours ouverte.");
          return;
        }
        await api.exportReminderPdf(reminderId, String(path));
        await api.acceptProposal(p.id);
        setStatus(
          `PDF relance enregistré : ${path} — marquée envoyée (pas d’email).`,
        );
        await refreshInbox();
        return;
      }

      await api.acceptProposal(p.id);
      const prepareTypes = new Set([
        "prepare_ca3",
        "prepare_dsn",
        "close_checklist",
        "einvoice_queue",
        "prepare_is",
        "prepare_liasse",
        "prepare_cfe",
        "prepare_cvae",
      ]);
      if (prepareTypes.has(p.type)) {
        const due =
          (p.payload?.dueDate as string | undefined) ??
          (p.impact?.dueDate as string | undefined);
        const periodKey = p.payload?.periodKey as string | undefined;
        try {
          const input = {
            dueDate: due ?? null,
            periodKey: periodKey ?? null,
          };
          const dossier =
            p.type === "prepare_ca3"
              ? await api.prepareCa3Dossier(input)
              : p.type === "prepare_dsn"
                ? await api.prepareSocialDossier(input)
                : p.type === "einvoice_queue"
                  ? await api.prepareEinvoiceDossier(input)
                  : p.type === "prepare_is"
                    ? await api.prepareIsDossier(input)
                    : p.type === "prepare_liasse"
                      ? await api.prepareLiasseDossier(input)
                      : p.type === "prepare_cfe"
                        ? await api.prepareCfeDossier(input)
                        : p.type === "prepare_cvae"
                          ? await api.prepareCvaeDossier(input)
                          : await api.prepareClosingDossier(input);
          savePrepareContext(dossier);
          const labels: Record<string, string> = {
            prepare_ca3: `Dossier CA3 ${dossier.periodKey} préparé — ouvrez TVA pour relire.`,
            prepare_dsn: `Dossier social ${dossier.periodKey} préparé — ouvrez Paie pour checklist / export DSN enrichi.`,
            einvoice_queue: `Dossier e-facture ${dossier.periodKey} préparé — file local_ready + e-reporting brouillon.`,
            prepare_is: `Dossier IS ${dossier.periodKey} préparé — estimation simplifiée (HITL).`,
            prepare_liasse: `Dossier liasse ${dossier.periodKey} préparé — brouillon local.`,
            prepare_cfe: `Dossier CFE ${dossier.periodKey} préparé — montant avis = HITL.`,
            prepare_cvae: `Dossier CVAE ${dossier.periodKey} préparé — paiement HITL.`,
            close_checklist: `Dossier clôture ${dossier.periodKey} préparé — ouvrez Clôture pour relire.`,
          };
          setStatus(labels[p.type] ?? `Accepté : ${p.title}`);
        } catch {
          setStatus(`Accepté : ${p.title}`);
        }
      } else {
        setStatus(`Accepté : ${p.title}`);
      }
      await refreshInbox();
    } catch (e) {
      setActionError(String(e));
    } finally {
      setBusyId(null);
    }
  }

  async function onSnooze(p: Proposal, days: number) {
    setActionError(null);
    setStatus(null);
    setBusyId(p.id);
    try {
      const until = addDaysYmd(todayYmd(), days);
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(`Aperçu : reporté au ${until}.`);
        return;
      }
      await api.snoozeProposal(p.id, until);
      setStatus(`Reporté au ${until} : ${p.title}`);
      await refreshInbox();
    } catch (e) {
      setActionError(String(e));
    } finally {
      setBusyId(null);
    }
  }

  async function onDismiss(p: Proposal) {
    const reason = dismissReason.trim();
    if (!reason) {
      setActionError("Indiquez un motif pour ignorer.");
      return;
    }
    setActionError(null);
    setStatus(null);
    setBusyId(p.id);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(`Aperçu : ignoré (${reason}).`);
        setDismissId(null);
        setDismissReason("");
        return;
      }
      await api.dismissProposal(p.id, reason);
      setStatus(`Ignoré : ${p.title}`);
      setDismissId(null);
      setDismissReason("");
      await refreshInbox();
    } catch (e) {
      setActionError(String(e));
    } finally {
      setBusyId(null);
    }
  }

  async function onModify(p: Proposal) {
    if (
      (p.type === "prepare_ca3" ||
        p.type === "prepare_dsn" ||
        p.type === "close_checklist" ||
        p.type === "einvoice_queue") &&
      !PREVIEW &&
      isTauriRuntime()
    ) {
      try {
        const due =
          (p.payload?.dueDate as string | undefined) ??
          (p.impact?.dueDate as string | undefined);
        const periodKey = p.payload?.periodKey as string | undefined;
        const dossier =
          p.type === "prepare_ca3"
            ? await api.prepareCa3Dossier({
                dueDate: due ?? null,
                periodKey: periodKey ?? null,
              })
            : p.type === "prepare_dsn"
              ? await api.prepareSocialDossier({
                  dueDate: due ?? null,
                  periodKey: periodKey ?? null,
                })
              : p.type === "einvoice_queue"
                ? await api.prepareEinvoiceDossier({
                    dueDate: due ?? null,
                    periodKey: periodKey ?? null,
                  })
                : await api.prepareClosingDossier({
                    dueDate: due ?? null,
                    periodKey: periodKey ?? null,
                  });
        savePrepareContext(dossier);
      } catch {
        /* navigation fallback below */
      }
    }
    const nav = p.navTarget as NavId | null;
    if (nav) onNavigate(nav);
  }

  return (
    <PageChrome
      className="stack home-layout"
      header={
        <section className="panel home-hero" aria-label="Présentation société">
          <div className="home-hero-brand">
            <img
              className="home-hero-logo"
              src={logo3psi}
              alt={`Logo ${org.name}`}
              width={160}
              height={160}
            />
            <div className="home-hero-copy">
              <p className="eyebrow">Accueil — comptable privé</p>
              <h1 className="home-hero-title">{org.name}</h1>
              <p className="home-hero-sub">
                {org.legalForm}
                {org.siren ? ` · SIREN ${org.siren}` : ""}
                {" · "}
                Exercice {period.fyLabel}
                {workspace.fiscalYear.status === "open" ? " (ouvert)" : ""}
                {" · "}
                Autonomie {autonomyLabel(String(autonomy))}
              </p>
            </div>
          </div>
          <div className="home-hero-actions">
            <button
              type="button"
              className="primary"
              onClick={() => onNavigate("cerveau")}
            >
              Hector
            </button>
            <button type="button" onClick={() => onNavigate("ma-sas")}>
              Ma SAS
            </button>
            <button
              type="button"
              className="ghost"
              onClick={() => onNavigate("guide")}
            >
              Parcours guidé
            </button>
            <button
              type="button"
              className="ghost"
              onClick={() => onNavigate("import-docs")}
            >
              Import docs
            </button>
          </div>
        </section>
      }
    >
      {error && <p className="error-banner">{error}</p>}
      {actionError && <p className="error-banner">{actionError}</p>}
      {status && <p className="ok-banner">{status}</p>}
      {inbox && inbox.autoAppliedCount > 0 && (
        <p className="ok-banner">
          L2 a appliqué automatiquement {inbox.autoAppliedCount} action(s) à
          faible risque.
        </p>
      )}

      <section className="panel home-inbox" aria-label="À traiter">
        <header className="page-head">
          <div>
            <h2>À traiter</h2>
            <p className="muted">
              File unifiée : imports en revue, posts VTE, relances, échéances et
              anomalies. Pour un import comptable, Accepter = poster (HITL), pas
              un brouillon. Proposition Hector « purge non-comptable » =
              suppression + anti-réimport (zéro ledger). Confirmer &amp; poster
              · Purger non-comptable · Modifier · Reporter · Ignorer (motivé).
              {autonomy === "L0"
                ? " Mode Observateur : consultation seule."
                : ""}
            </p>
          </div>
          <button
            type="button"
            className="ghost"
            disabled={loading || busyId !== null}
            onClick={() => void refreshInbox().catch((e) => setError(String(e)))}
          >
            Rafraîchir
          </button>
        </header>

        {loading && !inbox && (
          <p className="muted">Chargement de l’inbox…</p>
        )}

        {inbox && priority.length === 0 && (
          <p className="home-inbox-empty">
            Rien d’urgent — vous pouvez passer la semaine sans ouvrir les
            Journaux. Surveillez les prochaines échéances ci-dessous.
          </p>
        )}

        {priority.length > 0 && (
          <ul className="home-proposal-list">
            {priority.map((p) => {
              const openDetail = expandedId === p.id;
              return (
                <li
                  key={p.id}
                  className={`home-proposal home-proposal--${p.confidence}`}
                >
                  <div className="home-proposal-top">
                    <div>
                      <p className="home-proposal-meta">
                        <span className="home-pill">{domainLabelFr(p.domain)}</span>
                        <span
                          className={`home-pill home-pill--conf-${p.confidence}`}
                        >
                          Confiance {confidenceLabelFr(String(p.confidence))}
                        </span>
                        <span className="muted">{p.provenance}</span>
                      </p>
                      <h3>{p.title}</h3>
                      <p>{p.rationale}</p>
                    </div>
                  </div>

                  {openDetail && (
                    <div className="home-proposal-detail">
                      {p.rationaleDetail && <p>{p.rationaleDetail}</p>}
                      {p.riskIfIgnored && (
                        <p className="home-proposal-risk">
                          Si vous ignorez : {p.riskIfIgnored}
                        </p>
                      )}
                      <pre className="home-proposal-impact">
                        {JSON.stringify(p.impact, null, 2)}
                      </pre>
                    </div>
                  )}

                  <div className="home-proposal-actions">
                    <button
                      type="button"
                      className="primary"
                      disabled={!canAccept || busyId === p.id}
                      onClick={() => void onAccept(p)}
                    >
                      {acceptActionLabelFr(p)}
                    </button>
                    <button
                      type="button"
                      className="ghost"
                      disabled={!p.navTarget || busyId === p.id}
                      onClick={() => void onModify(p)}
                    >
                      Modifier
                    </button>
                    <button
                      type="button"
                      className="ghost"
                      disabled={busyId === p.id}
                      onClick={() => void onSnooze(p, 7)}
                    >
                      Reporter 7 j
                    </button>
                    {p.domain === "deadline" ? null : (
                      <button
                        type="button"
                        className="ghost"
                        disabled={busyId === p.id}
                        onClick={() => {
                          setDismissId(p.id);
                          setDismissReason("");
                        }}
                      >
                        Ignorer…
                      </button>
                    )}
                    <button
                      type="button"
                      className="ghost"
                      onClick={() =>
                        setExpandedId(openDetail ? null : p.id)
                      }
                    >
                      {openDetail ? "Masquer" : "Détail"}
                    </button>
                  </div>

                  {dismissId === p.id && (
                    <div className="home-dismiss-row">
                      <input
                        value={dismissReason}
                        onChange={(e) => setDismissReason(e.target.value)}
                        placeholder="Motif (obligatoire)"
                        aria-label="Motif d’ignorance"
                      />
                      <button
                        type="button"
                        className="primary"
                        disabled={busyId === p.id}
                        onClick={() => void onDismiss(p)}
                      >
                        Confirmer l’ignorance
                      </button>
                      <button
                        type="button"
                        className="ghost"
                        onClick={() => setDismissId(null)}
                      >
                        Annuler
                      </button>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </section>

      <section
        className="panel"
        aria-label="Diffs et pièces manquantes déclaratives"
      >
        <header className="page-head">
          <div>
            <h2>Diffs &amp; pièces manquantes</h2>
            <p className="muted">
              Depuis la dernière déclaration préparée (CA3, IS / liasse, CFE /
              CVAE, social, clôture, e-facture) — Ouvrir ou Envoyer (HITL).
              Aucun envoi automatique.
            </p>
          </div>
        </header>
        <DeclarationDossiersPanel onNavigate={onNavigate} variant="home" />
      </section>

      {bankSnap &&
        (bankSnap.pendingBankImports > 0 ||
          bankSnap.openMatchCandidates > 0 ||
          (bankSnap.openBalanceEcarts ?? 0) > 0 ||
          bankSnap.sepaRunsCount > 0) && (
          <section className="panel" aria-label="Banque — file à traiter">
            <header className="page-head">
              <div>
                <h2>Banque</h2>
                <p className="muted">
                  Instantané 512, lettrage et écarts solde — SEPA toujours HITL.
                </p>
              </div>
              <button type="button" onClick={() => onNavigate("banque")}>
                Ouvrir Banque
              </button>
            </header>
            <ul className="plain-list">
              <li>
                Relevés en revue : <strong>{bankSnap.pendingBankImports}</strong>
              </li>
              <li>
                Candidats de lettrage :{" "}
                <strong>{bankSnap.openMatchCandidates}</strong>
              </li>
              <li>
                Écarts solde relevé :{" "}
                <strong>{bankSnap.openBalanceEcarts ?? 0}</strong>
                {bankSnap.primaryBalanceEcartCents != null
                  ? ` (${formatEuros(bankSnap.primaryBalanceEcartCents)})`
                  : ""}
              </li>
              <li>
                Exports SEPA : <strong>{bankSnap.sepaRunsCount}</strong>
              </li>
            </ul>
          </section>
        )}

      <section className="panel" aria-label="Revue L4 mensuelle">
        <L4MonthlyReviewPanel />
      </section>

      <section
        className="panel"
        aria-label="Journal des envois organismes"
      >
        <OrganismSendJournalPanel />
      </section>

      <div className="home-split">
        <section className="panel" aria-label="Prochaines échéances">
          <header className="page-head">
            <div>
              <h2>Prochaines échéances</h2>
              <p className="muted">
                Calendrier local (TVA, IS, CFE/CVAE, AG, dépôt). Les plus
                proches apparaissent aussi dans « À traiter ».
              </p>
            </div>
          </header>
          <DeadlineMini
            proposals={inbox?.proposals ?? []}
            onNavigate={onNavigate}
          />
        </section>

        <section className="panel" aria-label="Santé du ledger">
          <header className="page-head">
            <div>
              <h2>Santé du ledger</h2>
              <p className="muted">
                Partie double et drafts vs posts — tolérance zéro sur
                l’intégrité.
              </p>
            </div>
          </header>
          {inbox?.health ? (
            <ul className="home-health-list">
              <li>
                <span>Bilan (écart actif−passif)</span>
                <strong
                  className={
                    inbox.health.bilanEcartCents === 0 ? "ok" : "danger"
                  }
                >
                  {inbox.health.bilanEcartCents === 0
                    ? "Équilibré"
                    : formatEuros(inbox.health.bilanEcartCents)}
                </strong>
              </li>
              <li>
                <span>Écritures validées</span>
                <strong>{inbox.health.postedCount}</strong>
              </li>
              <li>
                <span>Brouillons</span>
                <strong>{inbox.health.draftCount}</strong>
              </li>
              <li>
                <span>Imports en revue</span>
                <strong>{inbox.health.pendingImports}</strong>
              </li>
              <li>
                <span>Autonomie</span>
                <strong>
                  <button
                    type="button"
                    className="linkish"
                    onClick={() => onNavigate("ma-sas")}
                  >
                    {autonomyLabel(String(autonomy))}
                  </button>
                </strong>
              </li>
            </ul>
          ) : (
            <p className="muted">Santé indisponible.</p>
          )}
        </section>
      </div>

      <section className="panel" aria-label="Chiffres clés du mois">
        <header className="page-head">
          <div>
            <h2>Chiffres clés du mois</h2>
            <p className="muted">
              Du {formatFrDate(period.monthFrom)} au{" "}
              {formatFrDate(period.monthTo)} — écritures validées uniquement.
            </p>
          </div>
        </header>

        {loading && !kpis && (
          <p className="muted">Chargement des indicateurs…</p>
        )}

        {kpis && (
          <div className="home-kpi-grid" role="list">
            <KpiCard
              label="Chiffre d’affaires"
              hint="Produits du mois"
              value={kpis.caCents}
              tone="brand"
            />
            <KpiCard
              label="Charges"
              hint="Charges du mois"
              value={kpis.chargesCents}
              tone="neutral"
            />
            <KpiCard
              label="Résultat"
              hint="Produits − charges"
              value={kpis.resultatCents}
              tone={kpis.resultatCents >= 0 ? "ok" : "danger"}
            />
            <KpiCard
              label="Trésorerie"
              hint="Banque + caisse"
              value={kpis.tresorerieCents}
              tone="accent"
            />
          </div>
        )}
      </section>
    </PageChrome>
  );
}

function DeadlineMini({
  proposals,
  onNavigate,
}: {
  proposals: Proposal[];
  onNavigate: (id: NavId) => void;
}) {
  const deadlines = proposals
    .filter((p) => p.domain === "deadline")
    .slice(0, 5);
  if (deadlines.length === 0) {
    return (
      <p className="muted">
        Aucune échéance proche — le calendrier se met à jour à chaque
        rafraîchissement.
      </p>
    );
  }
  return (
    <ul className="home-deadline-list">
      {deadlines.map((p) => {
        const due =
          typeof p.impact.dueDate === "string" ? p.impact.dueDate : "—";
        const sev =
          typeof p.impact.severity === "string" ? p.impact.severity : "info";
        return (
          <li key={p.id} className={`home-deadline home-deadline--${sev}`}>
            <div>
              <strong>{p.title}</strong>
              <p className="muted">Échéance {due}</p>
            </div>
            {p.navTarget && (
              <button
                type="button"
                className="ghost"
                onClick={() => onNavigate(p.navTarget as NavId)}
              >
                Ouvrir
              </button>
            )}
          </li>
        );
      })}
    </ul>
  );
}

function KpiCard({
  label,
  hint,
  value,
  tone,
}: {
  label: string;
  hint: string;
  value: number;
  tone: "brand" | "accent" | "ok" | "danger" | "neutral";
}) {
  return (
    <article className={`home-kpi home-kpi--${tone}`} role="listitem">
      <p className="home-kpi-label">{label}</p>
      <p className="home-kpi-value">{formatEuros(value)}</p>
      <p className="home-kpi-hint">{hint}</p>
    </article>
  );
}

function formatFrDate(ymd: string): string {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Intl.DateTimeFormat("fr-FR", {
    day: "numeric",
    month: "long",
    year: "numeric",
  }).format(new Date(y, m - 1, d));
}
