import { useEffect, useMemo, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { BillingDocumentPreview } from "../components/BillingDocumentPreview";
import { BillingLinesEditor } from "../components/BillingLinesEditor";
import { ImportDocumentPreview } from "../components/ImportDocumentPreview";
import { api } from "../lib/api";
import {
  previewDocumentImports,
  type DocumentImport,
} from "../lib/documentImport";
import { formatEuros, parseEurosToCents } from "../lib/money";
import { isTauriRuntime } from "../lib/updater";
import {
  buildBillingDocumentPreview,
  draftPreviewNumber,
  invoiceTitleForKind,
} from "../modules/billing/documentPreview";
import {
  BILLING_VAT_MODE_OPTIONS,
  defaultBillingVatModeForOrg,
  emptyDraftLine,
  emptyDraftLineForVatMode,
  syncDraftLinesToVatMode,
  vatCodesForBillingMode,
  type DraftLine,
} from "../modules/billing/quotes";
import {
  buildInvoiceCreateInput,
  canEditImportedInvoice,
  canUnvalidateInvoice,
  defaultAccountForKind,
  defaultInvoiceDueDate,
  filterInvoicesForExercice,
  invoiceSourceHint,
  invoiceToDraftLines,
  isImportedInvoice,
  kindLabel,
  needsImportedInvoiceLedgerConfirm,
  previewInvoices,
  statusLabel,
  summarizeInvoiceDraft,
} from "../modules/billing/invoices";
import {
  INVOICE_NOTES_MODE_OPTIONS,
  initialInvoiceNotesMode,
  notesForInvoiceEditor,
  permanentInvoiceNotes,
  permanentNotesUpdate,
  type InvoiceNotesMode,
} from "../modules/billing/invoiceNotes";
import { previewNumber } from "../modules/billing/sequences";
import {
  DEFAULT_FACTORING_FEE_ACCOUNT,
  factoringNetCents,
  normalizeBankRef,
  PAYMENT_METHODS,
} from "../modules/billing/payments";
import { LabelWithHelp } from "../components/FieldHelp";
import { ThirdPartySelect } from "../components/ThirdPartySelect";
import { excludeWorkspaceSelfCustomers } from "../modules/tax/thirdParty";
import type {
  BillingVatMode,
  FiscalYear,
  Invoice,
  InvoiceKind,
  NavId,
  Organization,
  ThirdParty,
  VatCode,
} from "../lib/types";
import { PageChrome } from "../components/PageChrome";

type Mode = "list" | "edit" | "piece";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");
const PREVIEW_EDIT =
  PREVIEW &&
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("invoiceEdit") === "1";

export function InvoicesScreen({
  organization,
  fiscalYear,
  onOrganizationChange,
  onNavigate,
}: {
  organization: Organization;
  fiscalYear: FiscalYear;
  onOrganizationChange?: (organization: Organization) => void;
  onNavigate?: (id: NavId) => void;
}) {
  const [invoices, setInvoices] = useState<Invoice[]>([]);
  const [customers, setCustomers] = useState<ThirdParty[]>([]);
  const [vatCodes, setVatCodes] = useState<VatCode[]>([]);
  const [fiscalYears, setFiscalYears] = useState<FiscalYear[]>([fiscalYear]);
  const [selectedFyId, setSelectedFyId] = useState(fiscalYear.id);
  const [mode, setMode] = useState<Mode>(PREVIEW_EDIT ? "edit" : "list");
  const [editingId, setEditingId] = useState<number | null>(null);
  const [pieceDoc, setPieceDoc] = useState<DocumentImport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [kind, setKind] = useState<InvoiceKind>("standard");
  const [thirdPartyId, setThirdPartyId] = useState(0);
  const [parentInvoiceId, setParentInvoiceId] = useState<number | null>(null);
  const [issueDate, setIssueDate] = useState("2026-04-01");
  const [dueDate, setDueDate] = useState(() =>
    defaultInvoiceDueDate("2026-04-01"),
  );
  const [serviceDate, setServiceDate] = useState("");
  const [vatMode, setVatMode] = useState<BillingVatMode>("normale");
  const [notes, setNotes] = useState("");
  const [notesMode, setNotesMode] = useState<InvoiceNotesMode>("permanent");
  const [purchaseOrderNumber, setPurchaseOrderNumber] = useState("");
  const [lines, setLines] = useState<DraftLine[]>([
    emptyDraftLine(2000, "T20C"),
  ]);
  const [depositHt, setDepositHt] = useState("500.00");
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const detailPanelRef = useRef<HTMLElement | null>(null);
  const [payInvoiceId, setPayInvoiceId] = useState<number | null>(null);
  const [payAmount, setPayAmount] = useState("");
  const [payMethod, setPayMethod] = useState("virement");
  const [payDate, setPayDate] = useState(() =>
    new Date().toISOString().slice(0, 10),
  );
  const [payRef, setPayRef] = useState("");
  const [factorInvoiceId, setFactorInvoiceId] = useState<number | null>(null);
  const [factorAmount, setFactorAmount] = useState("");
  const [factorFee, setFactorFee] = useState("0.00");
  const [factorFeeAccount, setFactorFeeAccount] = useState(
    DEFAULT_FACTORING_FEE_ACCOUNT,
  );
  const [factorDate, setFactorDate] = useState(() =>
    new Date().toISOString().slice(0, 10),
  );
  const [factorRef, setFactorRef] = useState("");

  const totals = useMemo(
    () => summarizeInvoiceDraft(lines, vatMode, parseEurosToCents),
    [lines, vatMode],
  );

  const collectedCodes = useMemo(
    () => vatCodesForBillingMode(vatMode, vatCodes),
    [vatCodes, vatMode],
  );

  const selectedFy = useMemo(
    () => fiscalYears.find((y) => y.id === selectedFyId) ?? fiscalYear,
    [fiscalYear, fiscalYears, selectedFyId],
  );

  const isCurrentExercice = selectedFy.id === fiscalYear.id;

  async function refresh(fyId = selectedFyId) {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      const previewYears: FiscalYear[] = [
        {
          id: 1,
          label: "2026",
          startDate: "2026-01-01",
          endDate: "2026-12-31",
          status: "open",
        },
        {
          id: 2,
          label: "2024",
          startDate: "2024-01-01",
          endDate: "2024-12-31",
          status: "open",
        },
      ];
      setFiscalYears(previewYears);
      const fy =
        previewYears.find((y) => y.id === fyId) ??
        previewYears[0] ??
        fiscalYear;
      setInvoices(filterInvoicesForExercice(previewInvoices(), fy));
      setCustomers([
        {
          id: 3,
          code: "C001",
          name: "Client Gamma",
          kind: "customer",
          accountNumber: "411",
          active: true,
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
      const [inv, tiers, codes, years] = await Promise.all([
        api.listInvoices(fyId),
        api.listThirdParties(),
        api.listVatCodes(),
        api.listFiscalYears(),
      ]);
      const sorted = [...years].sort((a, b) =>
        b.startDate.localeCompare(a.startDate),
      );
      setFiscalYears(sorted.length ? sorted : [fiscalYear]);
      setInvoices(inv);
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
    setSelectedFyId(fiscalYear.id);
  }, [fiscalYear.id]);

  useEffect(() => {
    void refresh(selectedFyId);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reload on exercice switch
  }, [selectedFyId]);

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

  /** Mode `?invoiceEdit=1` : préremplit client + ligne démo pour l’aperçu live. */
  useEffect(() => {
    if (!PREVIEW_EDIT || customers.length === 0) return;
    if (thirdPartyId) return;
    setThirdPartyId(customers[0]!.id);
    setIssueDate("2026-04-01");
    setDueDate(defaultInvoiceDueDate("2026-04-01"));
    setNotes(permanentInvoiceNotes(organization) || "Prestation démonstration");
    setNotesMode("permanent");
    const line = emptyDraftLine(2000, "T20C");
    line.label = "Prestation";
    line.description = "Intervention sur site";
    line.quantity = "1";
    line.unit = "u";
    line.unitPriceEuros = "1500,00";
    line.accountNumber = defaultAccountForKind(kind);
    setLines([line]);
  }, [customers, thirdPartyId, kind, organization]);

  function startCreate(k: InvoiceKind = "standard") {
    const mode = defaultBillingVatModeForOrg(organization.vatRegime);
    const permanent = permanentInvoiceNotes(organization);
    setEditingId(null);
    setKind(k);
    setThirdPartyId(customers[0]?.id ?? 0);
    setParentInvoiceId(null);
    const today = new Date().toISOString().slice(0, 10);
    setIssueDate(today);
    setDueDate(defaultInvoiceDueDate(today));
    setServiceDate("");
    setVatMode(mode);
    setNotes(permanent);
    setNotesMode("permanent");
    setPurchaseOrderNumber("");
    setLines([
      emptyDraftLineForVatMode(mode, vatCodes, defaultAccountForKind(k)),
    ]);
    setMode("edit");
    setStatus(null);
    setError(null);
  }

  function previewPieceDoc(inv: Invoice): DocumentImport {
    const fromPreview = previewDocumentImports().find(
      (d) => d.id === inv.documentImportId,
    );
    if (fromPreview) return { ...fromPreview, status: "confirmed" };
    return {
      id: inv.documentImportId ?? inv.id,
      docType: "customer_invoice",
      sourceFileName: inv.number
        ? `${inv.number}.pdf`
        : `import-${inv.id}.pdf`,
      storedPath: `/preview/imports/invoice-${inv.id}.pdf`,
      mimeType: "application/pdf",
      extractionMethod: "preview",
      extraction: {
        issueDate: inv.issueDate,
        invoiceNumber: inv.number,
        notes: "Aperçu navigateur — pièce réelle dans l’app desktop.",
      },
      confidence: 1,
      status: "confirmed",
      entryId: inv.entryId,
      invoiceId: inv.id,
      createdAt: inv.createdAt,
      confirmedAt: inv.updatedAt,
    };
  }

  async function startPiece(inv: Invoice) {
    if (!canEditImportedInvoice(inv)) {
      setError("Cette facture n’a pas de pièce importée modifiable.");
      return;
    }
    const mode = (inv.vatMode as BillingVatMode) || "normale";
    const draft = invoiceToDraftLines(inv);
    setEditingId(inv.id);
    setKind(
      inv.kind === "credit_note" ? "credit_note" : "standard",
    );
    setThirdPartyId(inv.thirdPartyId);
    setParentInvoiceId(inv.parentInvoiceId);
    setIssueDate(inv.issueDate);
    setDueDate(inv.dueDate ?? "");
    setServiceDate(inv.serviceDate ?? "");
    setVatMode(mode);
    setNotes(inv.notes ?? "");
    setPurchaseOrderNumber(inv.purchaseOrderNumber ?? "");
    setLines(
      draft.length
        ? syncDraftLinesToVatMode(draft, mode, vatCodes)
        : [
            emptyDraftLineForVatMode(
              mode,
              vatCodes,
              defaultAccountForKind(
                inv.kind === "credit_note" ? "credit_note" : "standard",
              ),
            ),
          ],
    );
    setMode("piece");
    setStatus(null);
    setError(null);
    setPieceDoc(null);
    if (PREVIEW || !isTauriRuntime()) {
      setPieceDoc(previewPieceDoc(inv));
      return;
    }
    if (inv.documentImportId == null) {
      // Import sans fichier lié : panneau correction quand même (pas d’aperçu).
      return;
    }
    setBusy(true);
    try {
      const doc = await api.getDocumentImport(inv.documentImportId);
      setPieceDoc(doc);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  function startEdit(inv: Invoice) {
    // Imports : même layout que la revue Import — correction complète (y compris payée).
    if (canEditImportedInvoice(inv)) {
      void startPiece(inv);
      return;
    }
    if (inv.status !== "draft") {
      setError("Seuls les brouillons sont éditables.");
      return;
    }
    const mode = (inv.vatMode as BillingVatMode) || "normale";
    const draft = invoiceToDraftLines(inv);
    const permanent = permanentInvoiceNotes(organization);
    // Snapshot facture, sinon texte de base société (conditions Bibby / permanente).
    const editorNotes = notesForInvoiceEditor(inv.notes, permanent);
    setEditingId(inv.id);
    setKind((inv.kind as InvoiceKind) || "standard");
    setThirdPartyId(inv.thirdPartyId);
    setParentInvoiceId(inv.parentInvoiceId);
    setIssueDate(inv.issueDate);
    setDueDate(inv.dueDate ?? "");
    setServiceDate(inv.serviceDate ?? "");
    setVatMode(mode);
    setNotes(editorNotes);
    setNotesMode(initialInvoiceNotesMode(editorNotes, permanent));
    setPurchaseOrderNumber(inv.purchaseOrderNumber ?? "");
    setPieceDoc(null);
    setLines(
      draft.length
        ? syncDraftLinesToVatMode(draft, mode, vatCodes)
        : [
            emptyDraftLineForVatMode(
              mode,
              vatCodes,
              defaultAccountForKind((inv.kind as InvoiceKind) || "standard"),
            ),
          ],
    );
    setMode("edit");
    setStatus(null);
    setError(null);
  }

  async function persistImportedCorrection(confirmLedgerResync: boolean) {
    if (editingId == null) return;
    if (!thirdPartyId) {
      setError("Choisissez un client.");
      return;
    }
    const next = issueDate.trim();
    if (!next) {
      setError(
        "Indiquez la date figurant sur la facture / pièce (pas la date d’import).",
      );
      return;
    }
    const input = buildInvoiceCreateInput({
      kind: kind === "credit_note" ? "credit_note" : "standard",
      thirdPartyId,
      parentInvoiceId,
      issueDate: next,
      dueDate,
      serviceDate,
      vatMode,
      notes,
      purchaseOrderNumber,
      lines,
      parseEuros: parseEurosToCents,
    });
    if (!input.lines.length) {
      setError("Ajoutez au moins une ligne.");
      return;
    }
    if (PREVIEW || !isTauriRuntime()) {
      const ht = input.lines.reduce((s, l) => s + (l.htCents ?? 0), 0);
      const vat =
        vatMode === "normale"
          ? input.lines.reduce(
              (s, l) =>
                s +
                Math.round(((l.htCents ?? 0) * (l.vatRateBp || 0)) / 10_000),
              0,
            )
          : 0;
      const ttc = ht + vat;
      setInvoices((prev) =>
        prev.map((x) => {
          if (x.id !== editingId) return x;
          const party = customers.find((c) => c.id === thirdPartyId);
          const paid = x.paidCents;
          const status =
            paid <= 0
              ? x.status
              : paid >= ttc
                ? "paid"
                : "partially_paid";
          return {
            ...x,
            kind: input.kind,
            thirdPartyId,
            thirdPartyCode: party?.code ?? x.thirdPartyCode,
            thirdPartyName: party?.name ?? x.thirdPartyName,
            issueDate: next,
            dueDate:
              dueDate.trim() ||
              (!x.dueDate || x.dueDate === defaultInvoiceDueDate(x.issueDate)
                ? defaultInvoiceDueDate(next)
                : x.dueDate),
            serviceDate: serviceDate.trim() || null,
            htCents: ht,
            vatCents: vat,
            ttcCents: ttc,
            vatMode,
            vatCode: input.lines[0]?.vatCode ?? x.vatCode,
            notes: notes.trim() || null,
            status,
            updatedAt: new Date().toISOString(),
            lines: x.lines.map((line, i) => {
              const src = input.lines[i] ?? input.lines[0];
              if (!src) return line;
              return {
                ...line,
                label: src.label,
                htCents: src.htCents ?? line.htCents,
                unitPriceCents: src.unitPriceCents,
                vatRateBp: src.vatRateBp,
                vatCode: src.vatCode ?? null,
                accountNumber: src.accountNumber,
              };
            }),
          };
        }),
      );
      setStatus(
        confirmLedgerResync
          ? "Correction import enregistrée + resync VTE (aperçu)."
          : "Correction facture importée enregistrée (aperçu).",
      );
      setMode("list");
      setPieceDoc(null);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const saved = await api.updateImportedInvoice(
        editingId,
        input,
        confirmLedgerResync,
      );
      setStatus(
        `Import corrigé → ${saved.number ?? `#${saved.id}`} · ${formatEuros(saved.ttcCents)} TTC${
          saved.entryId ? ` · VTE #${saved.entryId}` : ""
        }.`,
      );
      setMode("list");
      setPieceDoc(null);
      await refresh();
    } catch (err) {
      if (!confirmLedgerResync && needsImportedInvoiceLedgerConfirm(err)) {
        const ok = window.confirm(
          "La VTE liée est déjà postée. Confirmer la contrepassation et le re-post d’une nouvelle VTE à partir des montants corrigés ? (aucune modification silencieuse des soldes)",
        );
        if (ok) {
          await persistImportedCorrection(true);
          return;
        }
        setError(
          "Correction annulée — la VTE postée n’a pas été modifiée (intégrité comptable).",
        );
      } else {
        setError(String(err));
      }
    } finally {
      setBusy(false);
    }
  }

  async function onSaveImportedPiece(e: React.FormEvent) {
    e.preventDefault();
    await persistImportedCorrection(false);
  }

  function onVatModeChange(mode: BillingVatMode) {
    setVatMode(mode);
    setLines((prev) => syncDraftLinesToVatMode(prev, mode, vatCodes));
  }

  async function persistPermanentNotesIfNeeded() {
    const next = permanentNotesUpdate(
      notesMode,
      notes,
      permanentInvoiceNotes(organization),
    );
    if (next === undefined) return;
    if (PREVIEW || !isTauriRuntime()) {
      onOrganizationChange?.({
        ...organization,
        invoiceBillingNotes: next,
      });
      return;
    }
    const updated = await api.setInvoiceBillingNotes(next);
    onOrganizationChange?.(updated);
  }

  async function onSave(e: React.FormEvent) {
    e.preventDefault();
    if (!thirdPartyId) {
      setError("Choisissez un client.");
      return;
    }
    const input = buildInvoiceCreateInput({
      kind,
      thirdPartyId,
      parentInvoiceId,
      issueDate,
      dueDate,
      serviceDate,
      vatMode,
      notes,
      purchaseOrderNumber,
      lines,
      parseEuros: parseEurosToCents,
    });
    if (!input.lines.length) {
      setError("Ajoutez au moins une ligne.");
      return;
    }
    if (PREVIEW || !isTauriRuntime()) {
      try {
        await persistPermanentNotesIfNeeded();
      } catch (err) {
        setError(String(err));
        return;
      }
      const fake: Invoice = {
        id: editingId ?? Date.now(),
        number: null,
        kind,
        thirdPartyId,
        thirdPartyCode:
          customers.find((c) => c.id === thirdPartyId)?.code ?? "Cxxx",
        thirdPartyName:
          customers.find((c) => c.id === thirdPartyId)?.name ?? "Client",
        quoteId: null,
        parentInvoiceId,
        status: "draft",
        issueDate,
        dueDate: dueDate || null,
        serviceDate: serviceDate || null,
        htCents: totals.htCents,
        vatCents: totals.vatCents,
        ttcCents: totals.ttcCents,
        paidCents: 0,
        vatMode,
        vatCode: input.lines[0]?.vatCode ?? null,
        einvoiceProfile: "none",
        einvoiceStatus: "local_only",
        entryId: null,
        pdfPath: null,
        facturxPath: null,
        notes: notes.trim() || null,
        legalMentions: input.legalMentions ?? null,
        purchaseOrderNumber: purchaseOrderNumber.trim() || null,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        lines: input.lines.map((l, i) => ({
          id: i + 1,
          invoiceId: editingId ?? 0,
          lineNo: i + 1,
          label: l.label,
          quantityMilli: l.quantityMilli,
          unit: l.unit,
          unitPriceCents: l.unitPriceCents,
          htCents: l.htCents ?? 0,
          vatRateBp: l.vatRateBp,
          vatCode: l.vatCode ?? null,
          accountNumber: l.accountNumber,
          analyticCode: null,
        })),
      };
      setInvoices((prev) => {
        const others = prev.filter((x) => x.id !== fake.id);
        return [fake, ...others];
      });
      setStatus("Facture brouillon enregistrée (aperçu).");
      setMode("list");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await persistPermanentNotesIfNeeded();
      const saved = editingId
        ? await api.updateInvoice(editingId, input)
        : await api.createInvoice(input);
      setStatus(`${kindLabel(saved.kind)} brouillon #${saved.id} enregistrée.`);
      setMode("list");
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onIssue(inv: Invoice) {
    if (PREVIEW || !isTauriRuntime()) {
      const issue = inv.issueDate || "2026-04-01";
      const num =
        inv.number ??
        previewNumber("FACT", issue.slice(0, 4), issue.slice(5, 7), inv.id);
      setInvoices((prev) =>
        prev.map((x) =>
          x.id === inv.id
            ? { ...x, status: "issued", number: num, entryId: 99 }
            : x,
        ),
      );
      setStatus(`Émise ${num} + brouillon VTE (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const issued = await api.issueInvoice(inv.id);
      setStatus(
        `${issued.number} émise — brouillon VTE #${issued.entryId ?? "?"} créé. Validez-le pour passer en compta.`,
      );
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onUnvalidate(inv: Invoice) {
    const label = inv.number ?? `#${inv.id}`;
    const ok = window.confirm(
      `Dévalider ${label} ?\n\n` +
        "• Remise en brouillon éditable (numéro conservé)\n" +
        "• VTE brouillon : supprimée\n" +
        "• VTE déjà validée : contrepassée (écriture inverse en FEC)\n" +
        "• Refusé s’il existe un encaissement ou un acompte/avoir lié",
    );
    if (!ok) return;
    if (PREVIEW || !isTauriRuntime()) {
      setInvoices((prev) =>
        prev.map((x) =>
          x.id === inv.id ? { ...x, status: "draft", entryId: null } : x,
        ),
      );
      setStatus(`${label} dévalidée (aperçu) — numéro conservé.`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const back = await api.unvalidateInvoice(inv.id);
      setStatus(
        `${back.number ?? label} dévalidée — brouillon éditable (numéro conservé). Réémettez après correction.`,
      );
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onRebuildVte(inv: Invoice) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus("Régénération du brouillon VTE (aperçu).");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const entry = await api.buildInvoiceEntryDraft(inv.id);
      setStatus(
        `Brouillon VTE #${entry.id} prêt (${entry.journalCode}). Validez pour poster en compta.`,
      );
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onCreditNote(inv: Invoice) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(`Avoir brouillon créé sur ${inv.number ?? inv.id} (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const cn = await api.createCreditNote(inv.id);
      setStatus(`Avoir brouillon #${cn.id} créé.`);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  function openPayment(inv: Invoice) {
    const due = Math.max(0, inv.ttcCents - inv.paidCents);
    setFactorInvoiceId(null);
    setPayInvoiceId(inv.id);
    setPayAmount((due / 100).toFixed(2));
    setPayMethod("virement");
    setPayDate(new Date().toISOString().slice(0, 10));
    setPayRef("");
    setError(null);
  }

  function openFactoring(inv: Invoice) {
    const due = Math.max(0, inv.ttcCents - inv.paidCents);
    setPayInvoiceId(null);
    setFactorInvoiceId(inv.id);
    setFactorAmount((due / 100).toFixed(2));
    setFactorFee("0.00");
    setFactorFeeAccount(DEFAULT_FACTORING_FEE_ACCOUNT);
    setFactorDate(new Date().toISOString().slice(0, 10));
    setFactorRef("");
    setError(null);
  }

  async function onRecordFactoring() {
    if (factorInvoiceId == null) return;
    const amount = parseEurosToCents(factorAmount);
    const fee = parseEurosToCents(factorFee);
    if (amount <= 0) {
      setError("Montant cédé invalide.");
      return;
    }
    if (fee < 0) {
      setError("Commission invalide.");
      return;
    }
    if (fee >= amount) {
      setError(
        "La commission doit être strictement inférieure au montant cédé.",
      );
      return;
    }
    const feeAccount = factorFeeAccount.trim() || DEFAULT_FACTORING_FEE_ACCOUNT;
    const net = factoringNetCents(amount, fee);
    if (PREVIEW || !isTauriRuntime()) {
      setInvoices((prev) =>
        prev.map((x) => {
          if (x.id !== factorInvoiceId) return x;
          const paid = x.paidCents + amount;
          return {
            ...x,
            paidCents: paid,
            status: paid >= x.ttcCents ? "paid" : "partially_paid",
          };
        }),
      );
      setStatus(
        `Affacturage ${formatEuros(amount)} (net ${formatEuros(net)}, commission ${formatEuros(fee)}) — OD 467/411 + BQ (aperçu).`,
      );
      setFactorInvoiceId(null);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const p = await api.recordFactoring({
        invoiceId: factorInvoiceId,
        paidOn: factorDate,
        amountCents: amount,
        feeCents: fee,
        feeAccount,
        bankRef: normalizeBankRef(factorRef),
      });
      setStatus(
        `Affacturage ${formatEuros(amount)} — OD #${p.cessionEntryId ?? "?"} (467/411) + BQ #${p.entryId ?? "?"} (512/${feeAccount}/467), lettrage ${p.lettre ?? "—"}.`,
      );
      setFactorInvoiceId(null);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onRecordPayment() {
    if (payInvoiceId == null) return;
    const amount = parseEurosToCents(payAmount);
    if (amount <= 0) {
      setError("Montant d'encaissement invalide.");
      return;
    }
    if (PREVIEW || !isTauriRuntime()) {
      setInvoices((prev) =>
        prev.map((x) => {
          if (x.id !== payInvoiceId) return x;
          const paid = x.paidCents + amount;
          return {
            ...x,
            paidCents: paid,
            status: paid >= x.ttcCents ? "paid" : "partially_paid",
          };
        }),
      );
      setStatus(
        `Encaissement ${formatEuros(amount)} — BQ postée + lettrage soft (aperçu).`,
      );
      setPayInvoiceId(null);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const p = await api.recordPayment({
        invoiceId: payInvoiceId,
        paidOn: payDate,
        amountCents: amount,
        method: payMethod,
        bankRef: normalizeBankRef(payRef),
      });
      const refBit = p.bankRef ? ` · réf. ${p.bankRef}` : "";
      setStatus(
        `Encaissement #${p.id} — BQ postée #${p.entryId ?? "?"}${refBit} · lettrage ${p.lettre ?? "—"} (Grand livre / FEC à jour).`,
      );
      setPayInvoiceId(null);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onDeposit(inv: Invoice) {
    const ht = parseEurosToCents(depositHt);
    if (ht <= 0) {
      setError("Montant d'acompte invalide.");
      return;
    }
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(`Acompte ${formatEuros(ht)} HT créé (aperçu).`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const dep = await api.createDepositInvoice(inv.id, ht, 2000, "T20C");
      setStatus(
        `Acompte brouillon #${dep.id} (${formatEuros(dep.htCents)} HT).`,
      );
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onPdf(inv: Invoice) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus("Export PDF disponible dans l’application bureau.");
      return;
    }
    const path = await save({
      defaultPath: `${inv.number ?? `facture-${inv.id}`}.pdf`,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!path) return;
    try {
      await api.exportInvoicePdf(inv.id, String(path));
      setStatus(`PDF exporté : ${path}`);
    } catch (err) {
      setError(String(err));
    }
  }

  async function onFacturx(inv: Invoice) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        "Factur-X BASIC (XML CII + PDF) — disponible en bureau ; file E-facture.",
      );
      return;
    }
    const dest = await open({
      directory: true,
      multiple: false,
      title: "Dossier d’export Factur-X",
    });
    if (!dest || Array.isArray(dest)) return;
    setBusy(true);
    setError(null);
    try {
      const q = await api.exportFacturx(inv.id, String(dest));
      setStatus(
        `Factur-X file #${q.id} — ${q.summary ?? "XML+PDF locaux (pas de dépôt réseau)"}`,
      );
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function onDelete(id: number) {
    if (PREVIEW || !isTauriRuntime()) {
      setInvoices((prev) => prev.filter((x) => x.id !== id));
      return;
    }
    setBusy(true);
    try {
      await api.deleteInvoice(id);
      setStatus("Brouillon supprimé.");
      await refresh();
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
    return invoices.find((i) => i.id === editingId)?.number ?? null;
  }, [editingId, invoices]);

  const livePreview = useMemo(() => {
    const extraMeta: { label: string; value: string }[] = [];
    if (purchaseOrderNumber.trim()) {
      extraMeta.push({
        label: "Numéro de bon de commande",
        value: purchaseOrderNumber.trim(),
      });
    }
    if (parentInvoiceId != null) {
      extraMeta.push({ label: "Document lié", value: `#${parentInvoiceId}` });
    }
    return buildBillingDocumentPreview({
      docKind: "invoice",
      title: invoiceTitleForKind(kind),
      number: draftPreviewNumber("FACT", issueDate, existingNumber),
      issueDate,
      secondaryDate: dueDate,
      secondaryDateLabel: "Date d'échéance",
      org: organization,
      client: selectedCustomer,
      vatMode,
      notes,
      lines,
      extraMeta: extraMeta.length ? extraMeta : undefined,
    });
  }, [
    dueDate,
    existingNumber,
    issueDate,
    kind,
    lines,
    notes,
    organization,
    parentInvoiceId,
    purchaseOrderNumber,
    selectedCustomer,
    vatMode,
  ]);

  async function onPostEntry(entryId: number, journalHint: string) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        `Validation ${journalHint} #${entryId} (aperçu) — en bureau : passage en compta.`,
      );
      onNavigate?.("ecritures");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const current = await api.getEntry(entryId);
      if (current.status === "posted") {
        setStatus(
          `${journalHint} #${entryId} déjà en compta (${current.ecritureNum ?? "postée"}).`,
        );
        return;
      }
      const e = await api.postEntry(entryId);
      setStatus(
        `Écriture ${e.journalCode} ${e.ecritureNum ?? `#${e.id}`} validée en compta.`,
      );
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  const selectedInvoice = useMemo(
    () => invoices.find((i) => i.id === selectedId) ?? null,
    [invoices, selectedId],
  );

  useEffect(() => {
    if (selectedId != null && !invoices.some((i) => i.id === selectedId)) {
      setSelectedId(null);
    }
  }, [invoices, selectedId]);

  function selectInvoiceRow(id: number) {
    setSelectedId(id);
  }

  useEffect(() => {
    if (selectedId == null) return;
    // After commit: detail panel is mounted beside/above the list (not below the fold).
    detailPanelRef.current?.scrollIntoView({
      behavior: "smooth",
      block: "nearest",
    });
  }, [selectedId]);

  const selectedListPreview = useMemo(() => {
    if (!selectedInvoice) return null;
    const party =
      customers.find((c) => c.id === selectedInvoice.thirdPartyId) ??
      ({
        id: selectedInvoice.thirdPartyId,
        code: selectedInvoice.thirdPartyCode,
        name: selectedInvoice.thirdPartyName,
        kind: "customer" as const,
        accountNumber: "411",
        active: true,
      } satisfies ThirdParty);
    const draft = invoiceToDraftLines(selectedInvoice);
    const extraMeta: { label: string; value: string }[] = [];
    if (selectedInvoice.purchaseOrderNumber?.trim()) {
      extraMeta.push({
        label: "Numéro de bon de commande",
        value: selectedInvoice.purchaseOrderNumber.trim(),
      });
    }
    if (selectedInvoice.parentInvoiceId != null) {
      extraMeta.push({
        label: "Document lié",
        value: `#${selectedInvoice.parentInvoiceId}`,
      });
    }
    return buildBillingDocumentPreview({
      docKind: "invoice",
      title: invoiceTitleForKind(selectedInvoice.kind),
      number: draftPreviewNumber(
        "FACT",
        selectedInvoice.issueDate,
        selectedInvoice.number,
      ),
      issueDate: selectedInvoice.issueDate,
      secondaryDate: selectedInvoice.dueDate ?? "",
      secondaryDateLabel: "Date d'échéance",
      org: organization,
      client: party,
      vatMode: selectedInvoice.vatMode || "normale",
      notes: selectedInvoice.notes ?? "",
      lines: draft.length
        ? draft
        : [emptyDraftLine(0, selectedInvoice.vatCode ?? "T20C")],
      extraMeta: extraMeta.length ? extraMeta : undefined,
    });
  }, [customers, organization, selectedInvoice]);

  const pieceInvoice =
    mode === "piece" && editingId != null
      ? invoices.find((i) => i.id === editingId) ?? null
      : null;

  if (mode === "piece" && pieceInvoice) {
    return (
      <PageChrome
        className="panel invoice-piece-screen"
        header={
          <header className="panel-head">
            <div>
              <h1>
                Pièce — {pieceInvoice.number ?? `brouillon #${pieceInvoice.id}`}
              </h1>
              <p className="muted">
                Même mise en page que l’Import : aperçu à gauche, correction
                (client, montants/TVA, dates, classification) à droite — y
                compris si la facture est payée.
              </p>
            </div>
            <button
              type="button"
              className="ghost"
              onClick={() => {
                setMode("list");
                setPieceDoc(null);
              }}
            >
              Retour liste
            </button>
          </header>
        }
      >
        {error ? <p className="error">{error}</p> : null}

        <section
          className="document-import-review invoice-piece-review"
          aria-label="Aperçu pièce et correction import"
        >
          <header className="document-import-review-head">
            <h2>Facture importée</h2>
            <p className="muted">
              {kindLabel(pieceInvoice.kind)} · {statusLabel(pieceInvoice.status)}{" "}
              · {pieceInvoice.thirdPartyCode} — {pieceInvoice.thirdPartyName}
              {pieceInvoice.entryId ? (
                <>
                  {" "}
                  · VTE #{pieceInvoice.entryId}
                </>
              ) : null}
              {pieceInvoice.paidCents > 0 ? (
                <> · encaissé {formatEuros(pieceInvoice.paidCents)}</>
              ) : null}
            </p>
            <p className="hint-banner">
              Corrigez les erreurs d’import (tiers, HT/TVA, date, régime,
              compte). Si une VTE est déjà postée, une confirmation demandera
              contrepassation + re-post — jamais de mute silencieux des soldes.
            </p>
          </header>

          <div className="document-import-review-body">
            <div className="document-import-review-split">
              {pieceDoc ? (
                <ImportDocumentPreview
                  doc={pieceDoc}
                  previewMode={PREVIEW || !isTauriRuntime()}
                />
              ) : (
                <aside
                  className="import-doc-preview"
                  aria-label="Aperçu du document importé"
                >
                  <header className="import-doc-preview-head">
                    <strong>Document</strong>
                  </header>
                  <div className="import-doc-preview-frame">
                    <p className="muted import-doc-preview-placeholder">
                      {busy
                        ? "Chargement de l’aperçu…"
                        : "Aucune pièce liée ou fichier introuvable."}
                    </p>
                  </div>
                </aside>
              )}

              <div className="document-import-review-fields">
                <form
                  className="form-grid"
                  onSubmit={(e) => {
                    void onSaveImportedPiece(e);
                  }}
                >
                  <label>
                    N° pièce
                    <input
                      value={pieceInvoice.number ?? ""}
                      disabled
                      readOnly
                    />
                  </label>
                  <label>
                    Classification
                    <select
                      value={kind === "credit_note" ? "credit_note" : "standard"}
                      onChange={(e) => {
                        const k =
                          e.target.value === "credit_note"
                            ? "credit_note"
                            : "standard";
                        setKind(k);
                        setLines((prev) =>
                          prev.map((l) => ({
                            ...l,
                            accountNumber:
                              l.accountNumber.trim() ||
                              defaultAccountForKind(k),
                          })),
                        );
                      }}
                    >
                      <option value="standard">Facture</option>
                      <option value="credit_note">Avoir</option>
                    </select>
                  </label>
                  <label>
                    Date facture / pièce
                    <input
                      type="date"
                      value={issueDate}
                      onChange={(e) => {
                        const next = e.target.value;
                        setIssueDate(next);
                        if (
                          !dueDate ||
                          dueDate === defaultInvoiceDueDate(issueDate)
                        ) {
                          setDueDate(defaultInvoiceDueDate(next));
                        }
                      }}
                      required
                    />
                    <span className="field-hint">
                      Date de comptabilisation = date sur la pièce (pas la date
                      d’import).
                    </span>
                  </label>
                  <label>
                    Échéance
                    <input
                      type="date"
                      value={dueDate}
                      onChange={(e) => setDueDate(e.target.value)}
                    />
                  </label>
                  <div className="field span-2">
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
                  <label>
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
                    Code TVA
                    <select
                      value={lines[0]?.vatCode ?? ""}
                      onChange={(e) => {
                        const code = e.target.value;
                        const vc = collectedCodes.find((c) => c.code === code);
                        setLines((prev) => {
                          if (!prev.length) return prev;
                          const [first, ...rest] = prev;
                          return [
                            {
                              ...first,
                              vatCode: code,
                              vatRateBp: vc?.rateBp ?? first.vatRateBp,
                            },
                            ...rest,
                          ];
                        });
                      }}
                    >
                      {collectedCodes.map((c) => (
                        <option key={c.code} value={c.code}>
                          {c.code} — {c.label}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="span-2">
                    Libellé ligne
                    <input
                      value={lines[0]?.label ?? ""}
                      onChange={(e) => {
                        const label = e.target.value;
                        setLines((prev) => {
                          if (!prev.length) return prev;
                          const [first, ...rest] = prev;
                          return [{ ...first, label }, ...rest];
                        });
                      }}
                      required
                    />
                  </label>
                  <label>
                    Montant HT (€)
                    <input
                      value={lines[0]?.unitPriceEuros ?? ""}
                      onChange={(e) => {
                        const unitPriceEuros = e.target.value;
                        setLines((prev) => {
                          if (!prev.length) return prev;
                          const [first, ...rest] = prev;
                          return [
                            {
                              ...first,
                              unitPriceEuros,
                              quantity: first.quantity || "1",
                            },
                            ...rest,
                          ];
                        });
                      }}
                      required
                    />
                  </label>
                  <label>
                    Compte produit
                    <input
                      value={lines[0]?.accountNumber ?? ""}
                      onChange={(e) => {
                        const accountNumber = e.target.value;
                        setLines((prev) => {
                          if (!prev.length) return prev;
                          const [first, ...rest] = prev;
                          return [{ ...first, accountNumber }, ...rest];
                        });
                      }}
                    />
                  </label>
                  <label>
                    TVA calculée
                    <input
                      value={formatEuros(totals.vatCents)}
                      disabled
                      readOnly
                    />
                  </label>
                  <label>
                    TTC
                    <input
                      value={formatEuros(totals.ttcCents)}
                      disabled
                      readOnly
                    />
                  </label>
                  <label className="span-2">
                    Notes
                    <input
                      value={notes}
                      onChange={(e) => setNotes(e.target.value)}
                    />
                  </label>

                  <footer className="document-import-review-actions span-2">
                    <div className="btn-row">
                      <button
                        type="submit"
                        className="primary"
                        disabled={
                          busy || !issueDate.trim() || !thirdPartyId
                        }
                      >
                        Enregistrer la correction
                      </button>
                      <button
                        type="button"
                        className="ghost"
                        onClick={() => {
                          setMode("list");
                          setPieceDoc(null);
                        }}
                      >
                        Annuler
                      </button>
                    </div>
                  </footer>
                </form>
              </div>
            </div>
          </div>
        </section>
      </PageChrome>
    );
  }

  if (mode === "edit") {
    return (
      <PageChrome
        className="panel"
        header={
          <header className="panel-head">
            <div>
              <h1>
                {editingId
                  ? `Modifier — ${kindLabel(kind)}`
                  : `Nouveau — ${kindLabel(kind)}`}
              </h1>
              <p className="muted">
                Saisie à gauche, aperçu PDF live à droite — le numéro définitif
                est réservé à l’émission (brouillon VTE).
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
              <label className="field">
                Type
                <select
                  value={kind}
                  onChange={(e) => {
                    const k = e.target.value as InvoiceKind;
                    setKind(k);
                    setLines((prev) =>
                      prev.map((l) => ({
                        ...l,
                        accountNumber: defaultAccountForKind(k),
                      })),
                    );
                  }}
                  disabled={!!editingId}
                >
                  <option value="standard">Facture</option>
                  <option value="deposit">Acompte</option>
                  <option value="balance">Solde</option>
                  <option value="credit_note">Avoir</option>
                </select>
              </label>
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
              <label>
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
                Facture liée (acompte / solde / avoir)
                <select
                  value={parentInvoiceId ?? ""}
                  onChange={(e) =>
                    setParentInvoiceId(
                      e.target.value ? Number(e.target.value) : null,
                    )
                  }
                >
                  <option value="">—</option>
                  {invoices
                    .filter((i) => i.id !== editingId)
                    .map((i) => (
                      <option key={i.id} value={i.id}>
                        {i.number ?? `#${i.id}`} — {kindLabel(i.kind)}
                      </option>
                    ))}
                </select>
              </label>
              <label>
                Date
                <input
                  type="date"
                  value={issueDate}
                  onChange={(e) => {
                    const next = e.target.value;
                    setIssueDate(next);
                    // Recalcule le défaut 45 j fin de mois tant que l’échéance
                    // n’a pas été surchargée manuellement.
                    setDueDate((prev) => {
                      const prevDefault = defaultInvoiceDueDate(issueDate);
                      if (!prev || prev === prevDefault) {
                        return defaultInvoiceDueDate(next);
                      }
                      return prev;
                    });
                  }}
                  required
                />
              </label>
              <label>
                Échéance
                <input
                  type="date"
                  value={dueDate}
                  onChange={(e) => setDueDate(e.target.value)}
                  title="Défaut : 45 j fin de mois (modifiable)"
                />
              </label>
              <label>
                Numéro de bon de commande
                <input
                  type="text"
                  value={purchaseOrderNumber}
                  onChange={(e) => setPurchaseOrderNumber(e.target.value)}
                  placeholder="Ex. 4500418456"
                  autoComplete="off"
                />
              </label>
            </div>

            <BillingLinesEditor
              lines={lines}
              onChange={setLines}
              vatCodes={collectedCodes}
              vatMode={vatMode}
              defaultAccount={defaultAccountForKind(kind)}
            />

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

            <div className="invoice-notes-panel">
              <div className="invoice-notes-panel-head">
                <strong>Conditions de facturation</strong>
                <span className="muted small">
                  Cadre sous le total sur l’aperçu / PDF
                </span>
              </div>
              <div
                className="invoice-notes-mode"
                role="radiogroup"
                aria-label="Portée de la note"
              >
                {INVOICE_NOTES_MODE_OPTIONS.map((opt) => (
                  <label key={opt.id}>
                    <input
                      type="radio"
                      name="invoice-notes-mode"
                      value={opt.id}
                      checked={notesMode === opt.id}
                      onChange={() => {
                        setNotesMode(opt.id);
                        if (opt.id === "permanent") {
                          setNotes(permanentInvoiceNotes(organization));
                        }
                      }}
                    />
                    {opt.label}
                  </label>
                ))}
              </div>
              <p className="muted invoice-notes-hint">
                {
                  INVOICE_NOTES_MODE_OPTIONS.find((o) => o.id === notesMode)
                    ?.hint
                }
              </p>
              <textarea
                rows={4}
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                placeholder="Ex. Paiement à 45 jours fin de mois…"
                aria-label="Texte des conditions de facturation"
              />
            </div>

            <div className="btn-row">
              <button type="submit" className="primary" disabled={busy}>
                Enregistrer brouillon
              </button>
            </div>
          </form>

          <BillingDocumentPreview
            model={livePreview}
            label="Aperçu live de la facture"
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
            <h1>Factures</h1>
            <p className="muted">
              Émettre → valider VTE → encaisser. Imports : Corriger import
              (client, montants/TVA, dates, classification) même si payée —
              resync VTE avec confirmation si postée. Dévalider remet une
              facture émise (sans paiement) en brouillon — numéro conservé.
            </p>
          </div>
          <div className="btn-row" style={{ marginTop: 0 }}>
            <button
              type="button"
              className="primary"
              onClick={() => startCreate("standard")}
            >
              Nouvelle facture
            </button>
            <button
              type="button"
              className="ghost"
              onClick={() => startCreate("deposit")}
            >
              Acompte
            </button>
          </div>
        </header>
      }
    >
      <div className="toolbar" style={{ marginBottom: "0.75rem" }}>
        <label>
          Exercice
          <select
            value={selectedFyId}
            onChange={(e) => setSelectedFyId(Number(e.target.value))}
            aria-label="Exercice des factures payées"
          >
            {fiscalYears.map((y) => (
              <option key={y.id} value={y.id}>
                {y.label}
                {y.id === fiscalYear.id ? " (courant)" : ""}
                {y.status !== "open" ? ` — ${y.status}` : ""}
              </option>
            ))}
          </select>
        </label>
        <span className="muted small">
          {isCurrentExercice
            ? "Payées : exercice courant uniquement. Impayées : tous exercices. Accès aux exercices précédents via le sélecteur."
            : `Exercice ${selectedFy.label} — factures payées de cette période (+ impayées tous exercices).`}
        </span>
        {!isCurrentExercice ? (
          <button
            type="button"
            className="ghost"
            onClick={() => setSelectedFyId(fiscalYear.id)}
          >
            Revenir à l’exercice courant
          </button>
        ) : null}
      </div>

      <ol className="flow-steps" aria-label="Parcours facture">
        <li>
          <strong>Émettre</strong> — numéro + PDF + brouillon VTE
        </li>
        <li>
          <strong>Valider VTE</strong> — passage en compta ventes
        </li>
        <li>
          <strong>Dévalider</strong> — brouillon éditable (numéro conservé ; VTE
          draft supprimée / VTE postée contrepassée)
        </li>
        <li>
          <strong>Encaisser</strong> — BQ postée (512/411) + lettrage soft
        </li>
        <li>
          <strong>Affacturage</strong> — OD 467/411 + BQ (512 / frais / 467)
        </li>
      </ol>

      {error ? <p className="error">{error}</p> : null}
      {status ? (
        <p className="hint">
          {status}{" "}
          {onNavigate ? (
            <button
              type="button"
              className="linkish"
              onClick={() => onNavigate("ecritures")}
            >
              Ouvrir Écritures
            </button>
          ) : null}
        </p>
      ) : null}

      <div className="toolbar" style={{ marginBottom: "0.75rem" }}>
        <label>
          HT acompte rapide
          <input
            value={depositHt}
            onChange={(e) => setDepositHt(e.target.value)}
            style={{ maxWidth: "8rem" }}
          />
        </label>
        <span className="muted small">
          Puis « Acompte » sur une facture émise / brouillon marché.
        </span>
      </div>

      {payInvoiceId != null ? (
        <div className="toolbar payment-bar">
          <strong>Encaisser facture #{payInvoiceId}</strong>
          <label>
            Date
            <input
              type="date"
              value={payDate}
              onChange={(e) => setPayDate(e.target.value)}
            />
          </label>
          <label>
            Montant TTC
            <input
              value={payAmount}
              onChange={(e) => setPayAmount(e.target.value)}
              style={{ maxWidth: "8rem" }}
            />
          </label>
          <label>
            Mode
            <select
              value={payMethod}
              onChange={(e) => setPayMethod(e.target.value)}
            >
              {PAYMENT_METHODS.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            Réf. banque{" "}
            <span
              className="muted"
              title="Numéro de virement — pas obligatoire"
            >
              (optionnel)
            </span>
            <input
              value={payRef}
              onChange={(e) => setPayRef(e.target.value)}
              placeholder="laisser vide si inconnu"
              aria-required="false"
            />
          </label>
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void onRecordPayment()}
          >
            Enregistrer (BQ + lettrage)
          </button>
          <button
            type="button"
            className="ghost"
            onClick={() => setPayInvoiceId(null)}
          >
            Annuler
          </button>
        </div>
      ) : null}

      {factorInvoiceId != null ? (
        <div className="toolbar payment-bar">
          <LabelWithHelp topic="affacturage">
            <strong>Affacturage facture #{factorInvoiceId}</strong>
          </LabelWithHelp>
          <label>
            Date
            <input
              type="date"
              value={factorDate}
              onChange={(e) => setFactorDate(e.target.value)}
            />
          </label>
          <label>
            Montant cédé
            <input
              value={factorAmount}
              onChange={(e) => setFactorAmount(e.target.value)}
              style={{ maxWidth: "8rem" }}
            />
          </label>
          <label>
            Commission
            <input
              value={factorFee}
              onChange={(e) => setFactorFee(e.target.value)}
              style={{ maxWidth: "7rem" }}
            />
          </label>
          <label>
            Compte frais
            <input
              value={factorFeeAccount}
              onChange={(e) => setFactorFeeAccount(e.target.value)}
              style={{ maxWidth: "5rem" }}
              placeholder="622"
            />
          </label>
          <label>
            Réf. factor
            <input
              value={factorRef}
              onChange={(e) => setFactorRef(e.target.value)}
              placeholder="FAC-…"
            />
          </label>
          <span className="muted small">
            Net reçu{" "}
            {formatEuros(
              factoringNetCents(
                parseEurosToCents(factorAmount),
                parseEurosToCents(factorFee),
              ),
            )}
          </span>
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void onRecordFactoring()}
          >
            Enregistrer (467 / 411 / frais)
          </button>
          <button
            type="button"
            className="ghost"
            onClick={() => setFactorInvoiceId(null)}
          >
            Annuler
          </button>
        </div>
      ) : null}

      {!selectedInvoice ? (
        <p className="muted billing-list-hint">
          Cliquez une facture pour ouvrir l’aperçu et les actions.
        </p>
      ) : null}

      <div
        className={`billing-list-layout${selectedInvoice ? " has-selection" : ""}`}
      >
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>N°</th>
                <th>Type</th>
                <th>Date</th>
                <th>Client</th>
                <th>Statut</th>
                <th className="num">HT</th>
                <th className="num">TVA</th>
                <th className="num">TTC</th>
                <th className="num">Payé</th>
                <th>VTE</th>
              </tr>
            </thead>
            <tbody>
              {invoices.length === 0 ? (
                <tr>
                  <td colSpan={10} className="muted">
                    Aucune facture — créez-en une ou transformez un devis
                    accepté.
                  </td>
                </tr>
              ) : (
                invoices.map((inv) => (
                  <tr
                    key={inv.id}
                    className={`is-clickable${selectedId === inv.id ? " selected" : ""}`}
                    tabIndex={0}
                    aria-selected={selectedId === inv.id}
                    onClick={() => selectInvoiceRow(inv.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        selectInvoiceRow(inv.id);
                      }
                    }}
                  >
                    <td>
                      {inv.number ?? (
                        <span className="muted">brouillon #{inv.id}</span>
                      )}
                      {invoiceSourceHint(inv.source) ? (
                        <span
                          className="muted"
                          title="Facture client importée"
                        >
                          {" "}
                          · {invoiceSourceHint(inv.source)}
                        </span>
                      ) : null}
                    </td>
                    <td>{kindLabel(inv.kind)}</td>
                    <td>{inv.issueDate}</td>
                    <td>
                      {inv.thirdPartyCode} — {inv.thirdPartyName}
                    </td>
                    <td>
                      <span className={`pill-status status-${inv.status}`}>
                        {statusLabel(inv.status)}
                      </span>
                    </td>
                    <td className="num">{formatEuros(inv.htCents)}</td>
                    <td className="num">{formatEuros(inv.vatCents)}</td>
                    <td className="num">{formatEuros(inv.ttcCents)}</td>
                    <td className="num">{formatEuros(inv.paidCents)}</td>
                    <td>
                      {inv.entryId ? (
                        <span className="hint">#{inv.entryId}</span>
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

        {selectedInvoice ? (
          <section
            ref={detailPanelRef}
            className="billing-list-detail"
            aria-label={`Détail facture ${selectedInvoice.number ?? selectedInvoice.id}`}
          >
            <div className="billing-list-detail-main">
              <header className="billing-list-detail-head">
                <h2>
                  {selectedInvoice.number ??
                    `Brouillon #${selectedInvoice.id}`}{" "}
                  · {kindLabel(selectedInvoice.kind)}
                </h2>
                <ul className="billing-list-detail-meta">
                  <li>
                    <strong>Client</strong> {selectedInvoice.thirdPartyCode} —{" "}
                    {selectedInvoice.thirdPartyName}
                  </li>
                  <li>
                    <strong>Date</strong> {selectedInvoice.issueDate}
                  </li>
                  {selectedInvoice.dueDate ? (
                    <li>
                      <strong>Échéance</strong> {selectedInvoice.dueDate}
                    </li>
                  ) : null}
                  <li>
                    <strong>Statut</strong>{" "}
                    <span
                      className={`pill-status status-${selectedInvoice.status}`}
                    >
                      {statusLabel(selectedInvoice.status)}
                    </span>
                  </li>
                  <li>
                    <strong>HT</strong> {formatEuros(selectedInvoice.htCents)}
                  </li>
                  <li>
                    <strong>TVA</strong>{" "}
                    {formatEuros(selectedInvoice.vatCents)}
                  </li>
                  <li>
                    <strong>TTC</strong>{" "}
                    {formatEuros(selectedInvoice.ttcCents)}
                  </li>
                  <li>
                    <strong>Payé</strong>{" "}
                    {formatEuros(selectedInvoice.paidCents)}
                  </li>
                  <li>
                    <strong>VTE</strong>{" "}
                    {selectedInvoice.entryId
                      ? `#${selectedInvoice.entryId}`
                      : "—"}
                  </li>
                </ul>
              </header>

              <div className="billing-list-detail-actions">
                <p className="muted small" style={{ margin: 0 }}>
                  Actions à mener
                </p>
                <div className="btn-row tight">
                  {canEditImportedInvoice(selectedInvoice) ? (
                    <button
                      type="button"
                      className="secondary"
                      disabled={busy}
                      onClick={() => void startPiece(selectedInvoice)}
                      title="Aperçu pièce + correction import (tiers, montants/TVA, dates, classification) — y compris payée"
                    >
                      Corriger import
                    </button>
                  ) : null}
                  {selectedInvoice.status === "draft" && (
                    <>
                      {!canEditImportedInvoice(selectedInvoice) ? (
                        <button
                          type="button"
                          className="ghost"
                          onClick={() => startEdit(selectedInvoice)}
                        >
                          Éditer
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="primary"
                        disabled={busy}
                        onClick={() => void onIssue(selectedInvoice)}
                      >
                        {selectedInvoice.number ? "Réémettre" : "Émettre"}
                      </button>
                      {!selectedInvoice.number ? (
                        <button
                          type="button"
                          className="ghost"
                          disabled={busy}
                          onClick={() => void onDelete(selectedInvoice.id)}
                        >
                          Suppr.
                        </button>
                      ) : null}
                    </>
                  )}
                  {selectedInvoice.status !== "draft" &&
                    selectedInvoice.status !== "cancelled" && (
                      <>
                        {!isImportedInvoice(selectedInvoice) ? (
                          selectedInvoice.entryId ? (
                            <button
                              type="button"
                              className="secondary"
                              disabled={busy}
                              onClick={() =>
                                void onPostEntry(
                                  selectedInvoice.entryId!,
                                  "VTE",
                                )
                              }
                              title="Valide le brouillon VTE en écriture postée"
                            >
                              Valider VTE
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="ghost"
                              disabled={busy}
                              onClick={() => void onRebuildVte(selectedInvoice)}
                            >
                              Créer VTE
                            </button>
                          )
                        ) : selectedInvoice.entryId ? (
                          <span
                            className="hint"
                            title="VTE déjà postée à la confirmation Import"
                          >
                            VTE postée
                          </span>
                        ) : null}
                        {canUnvalidateInvoice(selectedInvoice) ? (
                          <button
                            type="button"
                            className="ghost"
                            disabled={busy}
                            onClick={() => void onUnvalidate(selectedInvoice)}
                            title="Remet en brouillon éditable (numéro conservé ; VTE draft supprimée ou VTE postée contrepassée)"
                          >
                            Dévalider
                          </button>
                        ) : null}
                        {selectedInvoice.kind !== "credit_note" &&
                          selectedInvoice.paidCents <
                            selectedInvoice.ttcCents && (
                            <>
                              <button
                                type="button"
                                className="primary"
                                disabled={busy}
                                onClick={() => openPayment(selectedInvoice)}
                              >
                                Encaisser
                              </button>
                              <button
                                type="button"
                                className="secondary"
                                disabled={busy}
                                onClick={() => openFactoring(selectedInvoice)}
                                title="Cession factor : OD 467/411 + BQ net et commission"
                              >
                                Affacturage
                              </button>
                            </>
                          )}
                        {selectedInvoice.status === "paid" ||
                        selectedInvoice.status === "partially_paid" ? (
                          <button
                            type="button"
                            className="ghost"
                            onClick={() => onNavigate?.("ecritures")}
                            title="Ouvre Écritures pour consulter la BQ postée"
                          >
                            Voir BQ / compta
                          </button>
                        ) : null}
                        {selectedInvoice.kind !== "credit_note" && (
                          <button
                            type="button"
                            className="ghost"
                            disabled={busy}
                            onClick={() => void onCreditNote(selectedInvoice)}
                          >
                            Avoir
                          </button>
                        )}
                        {selectedInvoice.kind !== "credit_note" && (
                          <button
                            type="button"
                            className="ghost"
                            disabled={busy}
                            onClick={() => void onDeposit(selectedInvoice)}
                          >
                            Acompte
                          </button>
                        )}
                      </>
                    )}
                  <button
                    type="button"
                    className="secondary"
                    onClick={() => void onPdf(selectedInvoice)}
                    title="Enregistrer la facture en PDF"
                  >
                    Imprimer PDF
                  </button>
                  {selectedInvoice.status !== "draft" &&
                    selectedInvoice.status !== "cancelled" && (
                      <button
                        type="button"
                        className="ghost"
                        disabled={busy}
                        onClick={() => void onFacturx(selectedInvoice)}
                      >
                        Factur-X
                      </button>
                    )}
                </div>
              </div>
            </div>

            {selectedListPreview ? (
              <BillingDocumentPreview
                model={selectedListPreview}
                label="Aperçu de la facture sélectionnée"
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
