import { useEffect, useMemo, useState } from "react";
import { DeclarationDossiersPanel } from "./DeclarationDossiersPanel";
import {
  buildDeadlines,
  ca3PeriodForDue,
  deadlinePrepareLabel,
  deadlinePrepareNav,
  einvoicePeriodForDue,
  formatDueLabel,
  cfePeriodForDue,
  cvaePeriodForDue,
  isAcomptePeriodForDue,
  liassePeriodForFy,
  socialPeriodForDue,
  urgentDeadlines,
  type DeadlineItem,
} from "../lib/deadlines";
import {
  formatDeclarationDiff,
  matchDossierForDeadline,
  previewDeclarationDossiers,
} from "../lib/declarationDiffs";
import {
  dismissReminder,
  loadGuideProgress,
} from "../lib/guideProgress";
import { api } from "../lib/api";
import {
  confirmOrganismSubmit,
  deadlineSendLabel,
  isSendableDossierKind,
  organismChannelForDossierKind,
} from "../lib/organismSend";
import { savePrepareContext } from "../lib/prepareContext";
import { isTauriRuntime } from "../lib/updater";
import type { DeclarationDossier, NavId, WorkspaceInfo } from "../lib/types";
import { OrganismSendJournalPanel } from "./OrganismSendJournalPanel";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

function todayYmd(): string {
  const d = new Date();
  return [
    d.getFullYear(),
    String(d.getMonth() + 1).padStart(2, "0"),
    String(d.getDate()).padStart(2, "0"),
  ].join("-");
}

type Props = {
  workspace: WorkspaceInfo;
  variant?: "banner" | "panel";
  /** CTA « Préparer » → écran métier (agenda Phase B / dossier Phase C). */
  onNavigate?: (id: NavId) => void;
};

export function DeadlineReminders({
  workspace,
  variant = "panel",
  onNavigate,
}: Props) {
  const today = todayYmd();
  const [progress, setProgress] = useState(() =>
    loadGuideProgress(workspace.path),
  );
  const [busyId, setBusyId] = useState<string | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const [dossiers, setDossiers] = useState<DeclarationDossier[]>([]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      if (PREVIEW || !isTauriRuntime()) {
        if (!cancelled) setDossiers(previewDeclarationDossiers());
        return;
      }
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
        if (!cancelled) setDossiers(list);
      } catch {
        if (!cancelled) setDossiers([]);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [workspace.path]);

  const all = useMemo(
    () =>
      buildDeadlines({
        today,
        fiscalYearEnd: workspace.fiscalYear.endDate,
        vatRegime: workspace.organization.vatRegime,
        cfeEnabled: !!workspace.organization.cfeEnabled,
        cvaeEnabled: !!workspace.organization.cvaeEnabled,
      }),
    [
      today,
      workspace.fiscalYear.endDate,
      workspace.organization.vatRegime,
      workspace.organization.cfeEnabled,
      workspace.organization.cvaeEnabled,
    ],
  );

  const visible = all.filter(
    (i) => !progress.dismissedReminders.includes(i.id),
  );
  const urgent = urgentDeadlines(visible);

  function onDismiss(id: string) {
    setProgress(dismissReminder(workspace.path, id));
  }

  async function onPrepare(item: DeadlineItem) {
    if (!onNavigate) return;
    setBusyId(item.id);
    setFlash(null);
    try {
      if (item.kind === "tva" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareCa3Dossier({ dueDate: item.dueDate });
        savePrepareContext(dossier);
        const missing = dossier.missing.length;
        setFlash(
          missing > 0
            ? `Dossier CA3 ${dossier.periodKey} prêt — ${missing} point(s) à traiter.`
            : `Dossier CA3 ${dossier.periodKey} prêt.`,
        );
      } else if (item.kind === "tva" && (PREVIEW || !isTauriRuntime())) {
        const period = ca3PeriodForDue(
          item.dueDate,
          workspace.organization.vatRegime,
        );
        savePrepareContext({
          id: 0,
          kind: "ca3",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (item.kind === "dsn" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareSocialDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        const missing = dossier.missing.length;
        setFlash(
          missing > 0
            ? `Dossier social ${dossier.periodKey} prêt — ${missing} point(s) à traiter.`
            : `Dossier social ${dossier.periodKey} prêt.`,
        );
      } else if (item.kind === "dsn" && (PREVIEW || !isTauriRuntime())) {
        const period = socialPeriodForDue(item.dueDate);
        savePrepareContext({
          id: 0,
          kind: "social",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (
        (item.kind === "cloture" ||
          item.kind === "ag" ||
          item.kind === "depot") &&
        !PREVIEW &&
        isTauriRuntime()
      ) {
        const dossier = await api.prepareClosingDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        const missing = dossier.missing.length;
        setFlash(
          missing > 0
            ? `Dossier clôture ${dossier.periodKey} prêt — ${missing} point(s) à traiter.`
            : `Dossier clôture ${dossier.periodKey} prêt.`,
        );
      } else if (
        (item.kind === "cloture" ||
          item.kind === "ag" ||
          item.kind === "depot") &&
        (PREVIEW || !isTauriRuntime())
      ) {
        const fy = workspace.fiscalYear;
        savePrepareContext({
          id: 0,
          kind: "closing",
          periodKey: fy.label,
          periodFrom: fy.startDate,
          periodTo: fy.endDate,
          dueDate: item.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (item.kind === "einvoice" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareEinvoiceDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        const missing = dossier.missing.length;
        setFlash(
          missing > 0
            ? `Dossier e-facture ${dossier.periodKey} prêt — ${missing} point(s) à traiter.`
            : `Dossier e-facture ${dossier.periodKey} prêt (file local_ready + e-reporting brouillon).`,
        );
      } else if (item.kind === "einvoice" && (PREVIEW || !isTauriRuntime())) {
        const period = einvoicePeriodForDue(item.dueDate);
        savePrepareContext({
          id: 0,
          kind: "einvoice",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (item.kind === "is" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareIsDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        const missing = dossier.missing.length;
        setFlash(
          missing > 0
            ? `Dossier IS ${dossier.periodKey} prêt — ${missing} point(s) à traiter.`
            : `Dossier IS ${dossier.periodKey} prêt (estimation simplifiée).`,
        );
      } else if (item.kind === "is" && (PREVIEW || !isTauriRuntime())) {
        const period = isAcomptePeriodForDue(item.dueDate);
        savePrepareContext({
          id: 0,
          kind: "is",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (item.kind === "liasse" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareLiasseDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        const missing = dossier.missing.length;
        setFlash(
          missing > 0
            ? `Dossier liasse ${dossier.periodKey} prêt — ${missing} point(s) à traiter.`
            : `Dossier liasse ${dossier.periodKey} prêt (brouillon local).`,
        );
      } else if (item.kind === "liasse" && (PREVIEW || !isTauriRuntime())) {
        const fy = workspace.fiscalYear;
        const period = liassePeriodForFy({
          label: fy.label,
          startDate: fy.startDate,
          endDate: fy.endDate,
          dueDate: item.dueDate,
        });
        savePrepareContext({
          id: 0,
          kind: "liasse",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (item.kind === "cfe" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareCfeDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        setFlash(`Dossier CFE ${dossier.periodKey} prêt.`);
      } else if (item.kind === "cfe" && (PREVIEW || !isTauriRuntime())) {
        const period = cfePeriodForDue(item.dueDate);
        savePrepareContext({
          id: 0,
          kind: "cfe",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      } else if (item.kind === "cvae" && !PREVIEW && isTauriRuntime()) {
        const dossier = await api.prepareCvaeDossier({
          dueDate: item.dueDate,
        });
        savePrepareContext(dossier);
        setFlash(`Dossier CVAE ${dossier.periodKey} prêt.`);
      } else if (item.kind === "cvae" && (PREVIEW || !isTauriRuntime())) {
        const period = cvaePeriodForDue(item.dueDate);
        savePrepareContext({
          id: 0,
          kind: "cvae",
          periodKey: period.periodKey,
          periodFrom: period.periodFrom,
          periodTo: period.periodTo,
          dueDate: period.dueDate,
          status: "prepared",
          checklist: [],
          summary: {},
          missing: [],
          createdAt: "",
          updatedAt: "",
        });
      }
      onNavigate(deadlinePrepareNav(item.kind));
    } catch (e) {
      setFlash(String(e));
      // Fallback Phase B : ouvrir l’écran même si le dossier échoue.
      onNavigate(deadlinePrepareNav(item.kind));
    } finally {
      setBusyId(null);
    }
  }

  async function onSend(item: DeadlineItem, dossier: DeclarationDossier) {
    if (!onNavigate) return;
    if (!isSendableDossierKind(dossier.kind) || dossier.status !== "prepared") {
      return;
    }
    const channel = organismChannelForDossierKind(dossier.kind);
    if (!channel) return;

    setBusyId(item.id);
    setFlash(null);
    try {
      if (dossier.kind === "einvoice") {
        savePrepareContext(dossier, "send");
        setFlash(
          "File PDP — confirmez chaque envoi HITL sur l’écran E-facture.",
        );
        onNavigate("einvoice");
        return;
      }

      let mode = "local_stub";
      if (!PREVIEW && isTauriRuntime()) {
        if (channel === "tva") {
          mode =
            (await api.getTvaEdiProfile()).connectorMode || "local_stub";
        } else {
          mode =
            (await api.getDsnDepositProfile()).connectorMode || "local_stub";
        }
      }
      if (!confirmOrganismSubmit(channel, mode)) return;

      if (PREVIEW || !isTauriRuntime()) {
        savePrepareContext(dossier, "send");
        setFlash(
          channel === "tva"
            ? "Envoi CA3 (aperçu) — aucun réseau."
            : "Dépôt DSN (aperçu) — aucun réseau.",
        );
        onNavigate(deadlinePrepareNav(item.kind));
        return;
      }

      if (channel === "tva") {
        const run = await api.tvaEdiSubmit({
          dossierId: dossier.id,
          hitlConfirmed: true,
        });
        setFlash(run.summary ?? "Soumission TVA EDI enregistrée");
      } else {
        const run = await api.dsnDepositSubmit({
          dossierId: dossier.id,
          hitlConfirmed: true,
        });
        setFlash(run.summary ?? "Dépôt DSN enregistré");
      }
      savePrepareContext(dossier, "send");
      onNavigate(deadlinePrepareNav(item.kind));
    } catch (e) {
      setFlash(String(e));
    } finally {
      setBusyId(null);
    }
  }

  if (variant === "banner") {
    if (urgent.length === 0) return null;
    const top = urgent[0];
    return (
      <div className="deadline-banner" role="status">
        <div className="deadline-banner-copy">
          <strong>Rappel déclaration</strong>
          <span>
            {top.title} — {top.dueDate} ({formatDueLabel(today, top.dueDate)})
          </span>
        </div>
        <div className="deadline-banner-actions">
          {onNavigate && (
            <button
              type="button"
              className="secondary"
              disabled={busyId === top.id}
              onClick={() => void onPrepare(top)}
            >
              {deadlinePrepareLabel(top.kind)}
            </button>
          )}
          <button
            type="button"
            className="ghost"
            onClick={() => onDismiss(top.id)}
          >
            Masquer
          </button>
        </div>
      </div>
    );
  }

  return (
    <section className="deadline-panel" aria-label="Agenda des échéances">
      <header className="deadline-panel-head">
        <div>
          <h2>Agenda des échéances</h2>
          <p className="hint">
            Calendrier local indicatif (TVA, DSN, clôture, e-facture). «
            Préparer » génère le dossier ; « Envoyer » lance le dépôt HITL
            (CA3 / DSN) ou ouvre la file PDP. Aucun envoi automatique.
          </p>
        </div>
      </header>
      {flash && <p className="ok">{flash}</p>}
      <ol className="deadline-list">
        {visible.map((item) => {
          const dossier = matchDossierForDeadline(
            dossiers,
            item.kind,
            item.dueDate,
          );
          return (
            <DeadlineRow
              key={item.id}
              item={item}
              today={today}
              busy={busyId === item.id}
              dossier={dossier}
              onDismiss={() => onDismiss(item.id)}
              onPrepare={onNavigate ? () => void onPrepare(item) : undefined}
              onSend={
                onNavigate &&
                dossier &&
                isSendableDossierKind(dossier.kind) &&
                dossier.status === "prepared"
                  ? () => void onSend(item, dossier)
                  : undefined
              }
            />
          );
        })}
      </ol>
      {visible.length === 0 && (
        <p className="ok">Aucune échéance active — bravo.</p>
      )}
      {onNavigate && (
        <div className="decl-agenda-block">
          <h3>Diffs &amp; pièces manquantes</h3>
          <p className="hint">
            Vue consolidée des dossiers période J−N — Envoyer = HITL explicite.
          </p>
          <DeclarationDossiersPanel
            onNavigate={onNavigate}
            variant="agenda"
          />
        </div>
      )}
      <div className="decl-agenda-block" style={{ marginTop: "1rem" }}>
        <OrganismSendJournalPanel title="Journal des envois organismes" />
      </div>
    </section>
  );
}

function DeadlineRow({
  item,
  today,
  busy,
  dossier,
  onDismiss,
  onPrepare,
  onSend,
}: {
  item: DeadlineItem;
  today: string;
  busy?: boolean;
  dossier?: DeclarationDossier | null;
  onDismiss: () => void;
  onPrepare?: () => void;
  onSend?: () => void;
}) {
  const diffLabel = dossier ? formatDeclarationDiff(dossier) : null;
  const missingCount = dossier?.missing.length ?? 0;
  const sendLabel = deadlineSendLabel(item.kind);
  return (
    <li className={`deadline-item severity-${item.severity}`}>
      <div>
        <span className={`deadline-kind kind-${item.kind}`}>
          {labelKind(item.kind)}
        </span>
        <strong>{item.title}</strong>
        <p>{item.detail}</p>
        {dossier && (
          <p className="decl-row-teaser">
            {missingCount > 0
              ? `${missingCount} point(s) manquant(s)`
              : "Checklist OK"}
            {diffLabel ? ` · ${diffLabel}` : ""}
          </p>
        )}
      </div>
      <div className="deadline-meta">
        <time dateTime={item.dueDate}>{item.dueDate}</time>
        <span>{formatDueLabel(today, item.dueDate)}</span>
        {onPrepare && (
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={onPrepare}
          >
            {deadlinePrepareLabel(item.kind)}
          </button>
        )}
        {onSend && sendLabel && (
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={onSend}
          >
            {sendLabel}
          </button>
        )}
        <button type="button" className="ghost" onClick={onDismiss}>
          OK
        </button>
      </div>
    </li>
  );
}

function labelKind(kind: DeadlineItem["kind"]): string {
  switch (kind) {
    case "tva":
      return "TVA";
    case "dsn":
      return "DSN";
    case "cloture":
      return "Clôture";
    case "ag":
      return "AG";
    case "depot":
      return "Dépôt";
    case "einvoice":
      return "E-facture";
    case "is":
      return "IS";
    case "liasse":
      return "Liasse";
    case "cfe":
      return "CFE";
    case "cvae":
      return "CVAE";
  }
}

/** Pastille sidebar : nombre d’échéances urgentes. */
export function DeadlineBadge({ workspace }: { workspace: WorkspaceInfo }) {
  const today = todayYmd();
  const progress = loadGuideProgress(workspace.path);
  const count = urgentDeadlines(
    buildDeadlines({
      today,
      fiscalYearEnd: workspace.fiscalYear.endDate,
      vatRegime: workspace.organization.vatRegime,
      cfeEnabled: !!workspace.organization.cfeEnabled,
      cvaeEnabled: !!workspace.organization.cvaeEnabled,
    }).filter((i) => !progress.dismissedReminders.includes(i.id)),
  ).length;
  if (count === 0) return null;
  return <span className="nav-badge">{count}</span>;
}
