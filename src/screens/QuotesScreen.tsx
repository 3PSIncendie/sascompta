import { useEffect, useMemo, useRef, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { BillingDocumentPreview } from "../components/BillingDocumentPreview";
import { BillingLinesEditor } from "../components/BillingLinesEditor";
import { ThirdPartySelect } from "../components/ThirdPartySelect";
import { api } from "../lib/api";
import { formatEuros, parseEurosToCents } from "../lib/money";
import { isTauriRuntime } from "../lib/updater";
import {
  buildBillingDocumentPreview,
  draftPreviewNumber,
} from "../modules/billing/documentPreview";
import {
  BILLING_VAT_MODE_OPTIONS,
  buildCreateInput,
  defaultBillingVatModeForOrg,
  emptyDraftLine,
  emptyDraftLineForVatMode,
  isQuoteEditable,
  previewQuotes,
  QUOTE_STATUS_LABELS,
  quoteSourceHint,
  quoteToDraftLines,
  summarizeQuoteLines,
  syncDraftLinesToVatMode,
  vatCodesForBillingMode,
  type DraftLine,
} from "../modules/billing/quotes";
import { previewNumber } from "../modules/billing/sequences";
import { excludeWorkspaceSelfCustomers } from "../modules/tax/thirdParty";
import type {
  BillingVatMode,
  NavId,
  Organization,
  Quote,
  QuoteStatus,
  ThirdParty,
  VatCode,
} from "../lib/types";
import { PageChrome } from "../components/PageChrome";

type Mode = "list" | "edit";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");
const PREVIEW_EDIT =
  PREVIEW &&
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("quoteEdit") === "1";

function statusLabel(status: string): string {
  return QUOTE_STATUS_LABELS[status as QuoteStatus] ?? status;
}

export function QuotesScreen({
  organization,
  onNavigate,
}: {
  organization: Organization;
  onNavigate?: (id: NavId) => void;
}) {
  const [quotes, setQuotes] = useState<Quote[]>([]);
  const [customers, setCustomers] = useState<ThirdParty[]>([]);
  const [vatCodes, setVatCodes] = useState<VatCode[]>([]);
  const [mode, setMode] = useState<Mode>(PREVIEW_EDIT ? "edit" : "list");
  const [editingId, setEditingId] = useState<number | null>(null);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const detailPanelRef = useRef<HTMLElement | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [thirdPartyId, setThirdPartyId] = useState<number>(0);
  const [issueDate, setIssueDate] = useState("2026-03-15");
  const [validUntil, setValidUntil] = useState("2026-04-15");
  const [vatMode, setVatMode] = useState<BillingVatMode>("normale");
  const [notes, setNotes] = useState("");
  const [lines, setLines] = useState<DraftLine[]>([emptyDraftLine()]);

  const totals = useMemo(
    () =>
      summarizeQuoteLines(
        lines.map((l) => ({
          label: l.label,
          quantityMilli: Math.max(
            1,
            Math.round(
              (Number(String(l.quantity).replace(",", ".")) || 0) * 1000,
            ),
          ),
          unit: l.unit,
          unitPriceCents: parseEurosToCents(l.unitPriceEuros),
          vatRateBp: l.vatRateBp,
          vatCode: l.vatCode,
          accountNumber: l.accountNumber,
        })),
        vatMode,
      ),
    [lines, vatMode],
  );

  const collectedCodes = useMemo(
    () => vatCodesForBillingMode(vatMode, vatCodes),
    [vatCodes, vatMode],
  );

  async function refresh() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setQuotes(previewQuotes());
      setCustomers([
        {
          id: 3,
          code: "C001",
          name: "Client Gamma",
          kind: "customer",
          accountNumber: "411",
          active: true,
          siret: "12345678200045",
          email: "contact@gamma.fr",
        },
        {
          id: 4,
          code: "C002",
          name: "Client Delta",
          kind: "customer",
          accountNumber: "411",
          active: true,
        },
      ]);
      setVatCodes([
        {
          code: "T20C",
          label: "TVA 20% collectée",
          rateBp: 2000,
          direction: "collected",
          active: true,
        },
        {
          code: "T10C",
          label: "TVA 10% collectée",
          rateBp: 1000,
          direction: "collected",
          active: true,
        },
        {
          code: "T20R",
          label: "Autoliquidation 20%",
          rateBp: 2000,
          direction: "reverse",
          active: true,
        },
        {
          code: "TEX",
          label: "Exonéré",
          rateBp: 0,
          direction: "exempt",
          active: true,
        },
      ]);
      return;
    }
    try {
      const [q, tiers, codes] = await Promise.all([
        api.listQuotes(),
        api.listThirdParties(),
        api.listVatCodes(),
      ]);
      setQuotes(q);
      setCustomers(
        excludeWorkspaceSelfCustomers(tiers, organization).filter(
          (t) => t.kind === "customer" && t.active,
        ),
      );
      setVatCodes(codes.filter((c) => c.active));
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    void refresh();
  }, []);

  /** Quand le catalogue TVA arrive, aligne les codes hors régime (création précoce). */
  useEffect(() => {
    if (mode !== "edit" || !vatCodes.length) return;
    setLines((prev) => {
      const next = syncDraftLinesToVatMode(prev, vatMode, vatCodes);
      const unchanged = next.every(
        (l, i) =>
          l.vatCode === prev[i]?.vatCode && l.vatRateBp === prev[i]?.vatRateBp,
      );
      return unchanged ? prev : next;
    });
  }, [vatCodes, mode, vatMode]);

  /** Mode `?quoteEdit=1` : préremplit client + ligne démo pour l’aperçu live. */
  useEffect(() => {
    if (!PREVIEW_EDIT || customers.length === 0) return;
    if (thirdPartyId) return;
    setThirdPartyId(customers[0]!.id);
    setIssueDate("2026-03-15");
    setValidUntil("2026-04-15");
    setNotes("Installation détection incendie — atelier");
    const line = emptyDraftLine(2000, "T20C");
    line.label = "Centrale détection addressable";
    line.description =
      "Fourniture centrale + boucles adressables\nMise en service incluse";
    line.quantity = "1";
    line.unit = "u";
    line.unitPriceEuros = "2500,00";
    line.accountNumber = "707";
    setLines([line]);
  }, [customers, thirdPartyId]);

  function startCreate() {
    const mode = defaultBillingVatModeForOrg(organization.vatRegime);
    setEditingId(null);
    setThirdPartyId(customers[0]?.id ?? 0);
    setIssueDate(new Date().toISOString().slice(0, 10));
    setValidUntil("");
    setVatMode(mode);
    setNotes("");
    setLines([emptyDraftLineForVatMode(mode, vatCodes)]);
    setMode("edit");
    setStatus(null);
    setError(null);
  }

  function startEdit(q: Quote) {
    const mode = (q.vatMode as BillingVatMode) || "normale";
    const draft = quoteToDraftLines(q);
    setEditingId(q.id);
    setThirdPartyId(q.thirdPartyId);
    setIssueDate(q.issueDate);
    setValidUntil(q.validUntil ?? "");
    setVatMode(mode);
    setNotes(q.notes ?? "");
    setLines(
      draft.length
        ? syncDraftLinesToVatMode(draft, mode, vatCodes)
        : [emptyDraftLineForVatMode(mode, vatCodes)],
    );
    setMode("edit");
    setStatus(null);
    setError(null);
  }

  function onVatModeChange(mode: BillingVatMode) {
    setVatMode(mode);
    setLines((prev) => syncDraftLinesToVatMode(prev, mode, vatCodes));
  }

  async function onSave(e: React.FormEvent) {
    e.preventDefault();
    if (!thirdPartyId) {
      setError("Choisissez un client.");
      return;
    }
    const input = buildCreateInput({
      thirdPartyId,
      issueDate,
      validUntil,
      vatMode,
      notes,
      lines,
      parseEuros: parseEurosToCents,
    });
    if (!input.lines.length) {
      setError("Ajoutez au moins une ligne.");
      return;
    }
    if (PREVIEW || !isTauriRuntime()) {
      const fake: Quote = {
        id: editingId ?? Date.now(),
        number: editingId
          ? (quotes.find((q) => q.id === editingId)?.number ??
            "2026-03-PREVIEW")
          : previewNumber(
              "DEV",
              (issueDate || "2026-03-01").slice(0, 4),
              (issueDate || "2026-03-01").slice(5, 7),
              quotes.length + 1,
            ),
        thirdPartyId,
        thirdPartyCode:
          customers.find((c) => c.id === thirdPartyId)?.code ?? "Cxxx",
        thirdPartyName:
          customers.find((c) => c.id === thirdPartyId)?.name ?? "Client",
        status: editingId
          ? (quotes.find((q) => q.id === editingId)?.status ?? "draft")
          : "draft",
        issueDate,
        validUntil: validUntil || null,
        currency: "EUR",
        htCents: totals.htCents,
        vatCents: totals.vatCents,
        ttcCents: totals.ttcCents,
        vatMode,
        notes: notes || null,
        legalMentions: input.legalMentions ?? null,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        lines: input.lines.map((l, i) => ({
          id: i + 1,
          quoteId: editingId ?? 0,
          lineNo: i + 1,
          label: l.label,
          quantityMilli: l.quantityMilli,
          unit: l.unit,
          unitPriceCents: l.unitPriceCents,
          htCents: l.htCents ?? 0,
          vatRateBp: l.vatRateBp,
          vatCode: l.vatCode ?? null,
          accountNumber: l.accountNumber,
        })),
      };
      setQuotes((prev) => {
        const others = prev.filter((q) => q.id !== fake.id);
        return [fake, ...others];
      });
      setStatus(`Devis ${fake.number} enregistré (aperçu).`);
      setMode("list");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const saved = editingId
        ? await api.updateQuote(editingId, input)
        : await api.createQuote(input);
      setStatus(`Devis ${saved.number} enregistré.`);
      setMode("list");
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function changeStatus(id: number, next: string) {
    if (PREVIEW || !isTauriRuntime()) {
      setQuotes((prev) =>
        prev.map((q) => (q.id === id ? { ...q, status: next } : q)),
      );
      setStatus(`Statut → ${statusLabel(next)} (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const q = await api.setQuoteStatus(id, next);
      setStatus(`Devis ${q.number} : ${statusLabel(q.status)}.`);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onDelete(id: number) {
    if (PREVIEW || !isTauriRuntime()) {
      setQuotes((prev) => prev.filter((q) => q.id !== id));
      return;
    }
    setBusy(true);
    try {
      await api.deleteQuote(id);
      setStatus("Devis brouillon supprimé.");
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onPdf(q: Quote) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        `PDF devis ${q.number} — disponible dans l’application bureau (enregistrement fichier).`,
      );
      return;
    }
    const path = await save({
      defaultPath: `${q.number}.pdf`,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!path) return;
    setBusy(true);
    setError(null);
    try {
      await api.exportQuotePdf(q.id, String(path));
      setStatus(`PDF devis enregistré : ${path}`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onConvert(q: Quote) {
    if (PREVIEW || !isTauriRuntime()) {
      setQuotes((prev) =>
        prev.map((x) => (x.id === q.id ? { ...x, status: "invoiced" } : x)),
      );
      setStatus(
        `Facture brouillon créée depuis ${q.number} (aperçu) — ouvrez Factures pour émettre.`,
      );
      onNavigate?.("factures");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const inv = await api.convertQuoteToInvoice(q.id);
      setStatus(
        `Facture brouillon #${inv.id} créée depuis ${q.number} — émettez-la dans Factures (VTE auto).`,
      );
      await refresh();
      onNavigate?.("factures");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  function onCustomerCreated(tier: ThirdParty) {
    setCustomers((prev) =>
      prev.some((c) => c.id === tier.id) ? prev : [...prev, tier],
    );
    setThirdPartyId(tier.id);
  }

  const selectedCustomer = useMemo(
    () => customers.find((c) => c.id === thirdPartyId) ?? null,
    [customers, thirdPartyId],
  );

  const existingNumber = useMemo(() => {
    if (editingId == null) return null;
    return quotes.find((q) => q.id === editingId)?.number ?? null;
  }, [editingId, quotes]);

  const livePreview = useMemo(
    () =>
      buildBillingDocumentPreview({
        docKind: "quote",
        title: "Devis",
        number: draftPreviewNumber("DEV", issueDate, existingNumber),
        issueDate,
        secondaryDate: validUntil,
        secondaryDateLabel: "Date d'expiration",
        org: organization,
        client: selectedCustomer,
        vatMode,
        notes,
        lines,
      }),
    [
      existingNumber,
      issueDate,
      lines,
      notes,
      organization,
      selectedCustomer,
      validUntil,
      vatMode,
    ],
  );

  const selectedQuote = useMemo(
    () => quotes.find((q) => q.id === selectedId) ?? null,
    [quotes, selectedId],
  );

  useEffect(() => {
    if (selectedId != null && !quotes.some((q) => q.id === selectedId)) {
      setSelectedId(null);
    }
  }, [quotes, selectedId]);

  function selectQuoteRow(id: number) {
    setSelectedId(id);
  }

  useEffect(() => {
    if (selectedId == null) return;
    detailPanelRef.current?.scrollIntoView({
      behavior: "smooth",
      block: "nearest",
    });
  }, [selectedId]);

  const selectedListPreview = useMemo(() => {
    if (!selectedQuote) return null;
    const party =
      customers.find((c) => c.id === selectedQuote.thirdPartyId) ??
      ({
        id: selectedQuote.thirdPartyId,
        code: selectedQuote.thirdPartyCode,
        name: selectedQuote.thirdPartyName,
        kind: "customer" as const,
        accountNumber: "411",
        active: true,
      } satisfies ThirdParty);
    const draft = quoteToDraftLines(selectedQuote);
    return buildBillingDocumentPreview({
      docKind: "quote",
      title: "Devis",
      number: draftPreviewNumber(
        "DEV",
        selectedQuote.issueDate,
        selectedQuote.number,
      ),
      issueDate: selectedQuote.issueDate,
      secondaryDate: selectedQuote.validUntil ?? "",
      secondaryDateLabel: "Date d'expiration",
      org: organization,
      client: party,
      vatMode: selectedQuote.vatMode || "normale",
      notes: selectedQuote.notes ?? "",
      lines: draft.length ? draft : [emptyDraftLine()],
    });
  }, [customers, organization, selectedQuote]);

  if (mode === "edit") {
    return (
      <PageChrome
        className="panel"
        header={
          <header className="panel-head">
            <div>
              <h1>{editingId ? "Modifier le devis" : "Nouveau devis"}</h1>
              <p className="muted">
                Saisie à gauche, aperçu PDF live à droite — totaux et mentions
                se mettent à jour au fil de la saisie.
              </p>
            </div>
            <button
              type="button"
              className="ghost"
              onClick={() => setMode("list")}
            >
              Retour liste
            </button>
          </header>
        }
      >
        {error ? <p className="error">{error}</p> : null}

        <div className="billing-edit-split">
          <form
            className="stack gap billing-edit-form"
            onSubmit={(e) => {
              // Ignore bubbled submit from a nested dialog form (webview reload risk).
              if (e.target !== e.currentTarget) {
                e.preventDefault();
                e.stopPropagation();
                return;
              }
              void onSave(e);
            }}
          >
            <div className="split-2">
              <div className="field">
                <span className="field-caption">Client</span>
                <ThirdPartySelect
                  value={thirdPartyId || null}
                  onChange={(id) => setThirdPartyId(id ?? 0)}
                  tiers={customers}
                  onCreated={onCustomerCreated}
                  kind="customer"
                  required
                  emptyLabel="Choisir…"
                  organization={organization}
                />
              </div>
              <label className="field">
                Régime TVA
                <select
                  value={vatMode}
                  onChange={(e) =>
                    onVatModeChange(e.target.value as BillingVatMode)
                  }
                >
                  {BILLING_VAT_MODE_OPTIONS.map((o) => (
                    <option key={o.id} value={o.id}>
                      {o.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Date
                <input
                  type="date"
                  value={issueDate}
                  onChange={(e) => setIssueDate(e.target.value)}
                  required
                />
              </label>
              <label>
                Valable jusqu’au
                <input
                  type="date"
                  value={validUntil}
                  onChange={(e) => setValidUntil(e.target.value)}
                />
              </label>
            </div>

            <p className="hint">
              {BILLING_VAT_MODE_OPTIONS.find((o) => o.id === vatMode)?.help}
            </p>

            <BillingLinesEditor
              lines={lines}
              onChange={setLines}
              vatCodes={collectedCodes}
              vatMode={vatMode}
            />

            <label>
              Notes
              <textarea
                rows={2}
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
              />
            </label>

            <div className="summary-strip">
              <span>
                HT <strong>{formatEuros(totals.htCents)}</strong>
              </span>
              <span>
                TVA <strong>{formatEuros(totals.vatCents)}</strong>
              </span>
              <span>
                TTC <strong>{formatEuros(totals.ttcCents)}</strong>
              </span>
            </div>

            <div className="btn-row">
              <button type="submit" className="primary" disabled={busy}>
                Enregistrer
              </button>
            </div>
          </form>

          <BillingDocumentPreview
            model={livePreview}
            label="Aperçu live du devis"
          />
        </div>
      </PageChrome>
    );
  }

  return (
    <PageChrome
      className="panel"
      header={
        <header className="panel-head">
          <div>
            <h1>Devis</h1>
            <p className="muted">
              Parcours : PDF → valider → transformer en facture → encaisser →
              compta (VTE / BQ).
            </p>
          </div>
          <button type="button" className="primary" onClick={startCreate}>
            Nouveau devis
          </button>
        </header>
      }
    >
      <ol className="flow-steps" aria-label="Parcours devis">
        <li>
          <strong>1. PDF</strong> — imprimer / archiver
        </li>
        <li>
          <strong>2. Valider</strong> — statut accepté
        </li>
        <li>
          <strong>3. Facture</strong> — conversion sans re-saisie
        </li>
        <li>
          <strong>4. Compta</strong> — émission VTE puis encaissement BQ
        </li>
      </ol>

      {error ? <p className="error">{error}</p> : null}
      {status ? <p className="hint">{status}</p> : null}

      {!selectedQuote ? (
        <p className="muted billing-list-hint">
          Cliquez un devis pour ouvrir l’aperçu et les actions.
        </p>
      ) : null}

      <div
        className={`billing-list-layout${selectedQuote ? " has-selection" : ""}`}
      >
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>N°</th>
                <th>Date</th>
                <th>Client</th>
                <th>Statut</th>
                <th className="num">HT</th>
                <th className="num">TTC</th>
              </tr>
            </thead>
            <tbody>
              {quotes.length === 0 ? (
                <tr>
                  <td colSpan={6} className="muted">
                    Aucun devis — créez votre première proposition.
                  </td>
                </tr>
              ) : (
                quotes.map((q) => (
                  <tr
                    key={q.id}
                    className={`is-clickable${selectedId === q.id ? " selected" : ""}`}
                    tabIndex={0}
                    aria-selected={selectedId === q.id}
                    onClick={() => selectQuoteRow(q.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        selectQuoteRow(q.id);
                      }
                    }}
                  >
                    <td>
                      {q.number}
                      {quoteSourceHint(q.source) ? (
                        <span
                          className="muted"
                          title="Devis importé depuis Import docs"
                        >
                          {" "}
                          · {quoteSourceHint(q.source)}
                        </span>
                      ) : null}
                    </td>
                    <td>{q.issueDate}</td>
                    <td>
                      {q.thirdPartyCode} — {q.thirdPartyName}
                    </td>
                    <td>
                      <span className={`pill-status status-${q.status}`}>
                        {statusLabel(q.status)}
                      </span>
                    </td>
                    <td className="num">{formatEuros(q.htCents)}</td>
                    <td className="num">{formatEuros(q.ttcCents)}</td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>

        {selectedQuote ? (
          <section
            ref={detailPanelRef}
            className="billing-list-detail"
            aria-label={`Détail devis ${selectedQuote.number}`}
          >
            <div className="billing-list-detail-main">
              <header className="billing-list-detail-head">
                <h2>{selectedQuote.number}</h2>
                <ul className="billing-list-detail-meta">
                  <li>
                    <strong>Client</strong> {selectedQuote.thirdPartyCode} —{" "}
                    {selectedQuote.thirdPartyName}
                  </li>
                  <li>
                    <strong>Date</strong> {selectedQuote.issueDate}
                  </li>
                  {selectedQuote.validUntil ? (
                    <li>
                      <strong>Validité</strong> {selectedQuote.validUntil}
                    </li>
                  ) : null}
                  <li>
                    <strong>Statut</strong>{" "}
                    <span
                      className={`pill-status status-${selectedQuote.status}`}
                    >
                      {statusLabel(selectedQuote.status)}
                    </span>
                  </li>
                  <li>
                    <strong>HT</strong> {formatEuros(selectedQuote.htCents)}
                  </li>
                  <li>
                    <strong>TTC</strong> {formatEuros(selectedQuote.ttcCents)}
                  </li>
                </ul>
              </header>

              <div className="billing-list-detail-actions">
                <p className="muted small" style={{ margin: 0 }}>
                  Actions à mener
                </p>
                <div className="btn-row tight">
                  {isQuoteEditable(selectedQuote.status) && (
                    <button
                      type="button"
                      className="ghost"
                      onClick={() => startEdit(selectedQuote)}
                    >
                      Éditer
                    </button>
                  )}
                  <button
                    type="button"
                    className="secondary"
                    disabled={busy}
                    onClick={() => void onPdf(selectedQuote)}
                    title="Enregistrer le devis en PDF"
                  >
                    Imprimer PDF
                  </button>
                  {selectedQuote.status === "draft" && (
                    <button
                      type="button"
                      className="ghost"
                      disabled={busy}
                      onClick={() => void changeStatus(selectedQuote.id, "sent")}
                    >
                      Marquer envoyé
                    </button>
                  )}
                  {(selectedQuote.status === "draft" ||
                    selectedQuote.status === "sent") && (
                    <button
                      type="button"
                      className="primary"
                      disabled={busy}
                      onClick={() =>
                        void changeStatus(selectedQuote.id, "accepted")
                      }
                      title="Passe le devis en statut Accepté (validé)"
                    >
                      Valider
                    </button>
                  )}
                  {selectedQuote.status === "accepted" && (
                    <button
                      type="button"
                      className="primary"
                      disabled={busy}
                      onClick={() => void onConvert(selectedQuote)}
                      title="Crée une facture brouillon et ouvre Factures"
                    >
                      Transformer en facture
                    </button>
                  )}
                  {selectedQuote.status === "invoiced" && (
                    <button
                      type="button"
                      className="ghost"
                      onClick={() => onNavigate?.("factures")}
                    >
                      Voir factures
                    </button>
                  )}
                  {selectedQuote.status === "draft" && (
                    <button
                      type="button"
                      className="ghost"
                      disabled={busy}
                      onClick={() => void onDelete(selectedQuote.id)}
                    >
                      Suppr.
                    </button>
                  )}
                </div>
              </div>
            </div>

            {selectedListPreview ? (
              <BillingDocumentPreview
                model={selectedListPreview}
                label="Aperçu du devis sélectionné"
                badge="Aperçu"
                hint="Document sélectionné — une page A4"
              />
            ) : null}
          </section>
        ) : null}
      </div>
    </PageChrome>
  );
}
