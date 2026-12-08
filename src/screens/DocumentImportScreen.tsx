import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { CompanionBridgePanel } from "../components/CompanionBridgePanel";
import { FolderWatchPanel } from "../components/FolderWatchPanel";
import { ImportDocumentPreview } from "../components/ImportDocumentPreview";
import { LabelWithHelp } from "../components/FieldHelp";
import { PageChrome } from "../components/PageChrome";
import { ThirdPartySelect } from "../components/ThirdPartySelect";
import { api } from "../lib/api";
import {
  activeImportQueue,
  applyDocTypeDefaults,
  buildProposedLines,
  confidenceLabel,
  confirmSupported,
  creditNoteApplicable,
  DOC_TYPE_REGISTRY,
  docTypeMeta,
  formFromImport,
  previewDocumentImports,
  removeFromImportQueue,
  suggestedJournal,
  toConfirmInput,
  type DocumentImport,
  type ReviewFormState,
} from "../lib/documentImport";
import { FRAIS_SETTLEMENT_OPTIONS } from "../lib/guidedEntry";
import { formatEuros, parseEurosToCents } from "../lib/money";
import { isTauriRuntime } from "../lib/updater";
import type { NavId, Organization, ThirdParty, VatCode } from "../lib/types";
import {
  excludeWorkspaceSelfCustomers,
  partyMatchesOrganization,
} from "../modules/tax/thirdParty";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

type Props = {
  onNavigate?: (id: NavId) => void;
};

export function DocumentImportScreen({ onNavigate }: Props) {
  const [imports, setImports] = useState<DocumentImport[]>([]);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [form, setForm] = useState<ReviewFormState | null>(null);
  const [tiers, setTiers] = useState<ThirdParty[]>([]);
  const [vatCodes, setVatCodes] = useState<VatCode[]>([]);
  const [organization, setOrganization] = useState<Organization | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const listScrollRef = useRef<HTMLDivElement | null>(null);

  const selected = useMemo(
    () => imports.find((d) => d.id === selectedId) ?? null,
    [imports, selectedId],
  );

  /** Conserve le scroll de la file (évite le jump top après validate/supprimer). */
  const preserveListScroll = useCallback(() => {
    const el = listScrollRef.current;
    if (!el) return () => {};
    const top = el.scrollTop;
    return () => {
      requestAnimationFrame(() => {
        if (listScrollRef.current) {
          listScrollRef.current.scrollTop = top;
        }
      });
    };
  }, []);

  const openNextOrClear = useCallback((list: DocumentImport[]) => {
    const pending = activeImportQueue(list);
    setSelectedId((prev) => {
      if (prev != null && pending.some((d) => d.id === prev)) return prev;
      const first = pending[0];
      if (first) {
        setForm(formFromImport(first));
        return first.id;
      }
      setForm(null);
      return null;
    });
  }, []);

  const applyQueueAfterRemoval = useCallback(
    (removedId: number, list: DocumentImport[]) => {
      const restoreScroll = preserveListScroll();
      const { remaining, next } = removeFromImportQueue(list, removedId);
      setImports(remaining);
      if (next) {
        setSelectedId(next.id);
        setForm(formFromImport(next));
      } else {
        setSelectedId(null);
        setForm(null);
      }
      restoreScroll();
    },
    [preserveListScroll],
  );

  const reload = useCallback(async () => {
    setError(null);
    const restoreScroll = preserveListScroll();
    if (PREVIEW || !isTauriRuntime()) {
      const list = activeImportQueue(previewDocumentImports());
      setImports(list);
      setTiers([
        {
          id: 1,
          code: "F001",
          name: "FOURNITURES DELTA SAS",
          kind: "supplier",
          accountNumber: "401",
          active: true,
          siret: "12345678900012",
          email: null,
          address: null,
          routingId: null,
        },
        {
          id: 2,
          code: "C001",
          name: "ACME SAS",
          kind: "customer",
          accountNumber: "411",
          active: true,
          siret: null,
          email: null,
          address: null,
          routingId: null,
        },
      ]);
      setVatCodes([
        {
          code: "T20D",
          label: "TVA 20% déductible",
          rateBp: 2000,
          direction: "deductible",
          active: true,
        },
        {
          code: "T10D",
          label: "TVA 10% déductible",
          rateBp: 1000,
          direction: "deductible",
          active: true,
        },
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
      setOrganization({
        id: 1,
        name: "Demo SAS",
        siren: "123456782",
        siret: "12345678200002",
        legalForm: "SAS",
        vatRegime: "reel_normal",
        address: null,
        capitalCents: 1000,
      });
      openNextOrClear(list);
      restoreScroll();
      return;
    }
    // File active seulement : pending_review (confirmés / discarded hors liste).
    const [list, t, v, ws] = await Promise.all([
      api.listDocumentImports("pending_review"),
      api.listThirdParties(),
      api.listVatCodes(),
      api.getWorkspaceInfo(),
    ]);
    setImports(list);
    setTiers(t);
    setVatCodes(v);
    setOrganization(ws.organization);
    // Auto-ouvrir la revue : sans sélection, le panneau restait vide alors
    // que des imports étaient déjà en file (pas de visu / champs).
    // Si une sélection voisin est déjà en place (après validate/supprimer),
    // openNextOrClear la conserve — pas de renvoi en tête de file.
    openNextOrClear(list);
    restoreScroll();
  }, [openNextOrClear, preserveListScroll]);

  useEffect(() => {
    void reload().catch((e) => setError(String(e)));
  }, [reload]);

  function selectDoc(doc: DocumentImport) {
    setSelectedId(doc.id);
    setForm(formFromImport(doc));
    setStatus(null);
    setError(null);
  }

  async function analyzePath(path: string) {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(
          "Aperçu navigateur — ouvrez l’app desktop pour importer un vrai PDF.",
        );
        return;
      }
      const doc = await api.analyzeDocumentImport(path);
      await reload();
      selectDoc(doc);
      setStatus(
        `Document analysé (#${doc.id}). Vérifiez le type, les montants et le journal — rien n’est validé en compta tant que vous ne confirmez pas.`,
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onPickFile() {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        "Aperçu — utilisez le desktop Tauri pour choisir un PDF ou une image.",
      );
      return;
    }
    const path = await open({
      multiple: false,
      filters: [
        {
          name: "Documents / images",
          extensions: [
            "pdf",
            "png",
            "jpg",
            "jpeg",
            "webp",
            "tif",
            "tiff",
            "ofx",
            "qfx",
            "csv",
          ],
        },
        { name: "Relevés banque", extensions: ["ofx", "qfx", "csv"] },
      ],
    });
    if (!path || Array.isArray(path)) return;
    await analyzePath(path);
  }

  function onDrop(e: React.DragEvent) {
    e.preventDefault();
    setDragOver(false);
    const file = e.dataTransfer.files?.[0];
    if (file) {
      setStatus(
        `Fichier « ${file.name} » détecté. Utilisez « Choisir un PDF / image » pour l’importer dans le workspace (chemin local requis).`,
      );
    }
    void onPickFile();
  }

  const proposed = useMemo(
    () => (form ? buildProposedLines(form) : []),
    [form],
  );

  const meta = form ? docTypeMeta(form.docType) : null;
  const canPost = meta?.postingSupported === true;
  const createsQuote = meta?.createsQuote === true;
  const createsOrder = meta?.createsOrder === true;
  const canConfirm = meta ? confirmSupported(meta) : false;
  const partyKind = meta?.partyKind ?? "none";
  const showParty = partyKind !== "none" && form?.docType !== "bank_statement";
  const partyNeeded =
    meta?.partyRequired === true ||
    (form != null &&
      (form.docType === "expense_receipt" || form.docType === "ticket") &&
      form.counterpartAccount.startsWith("401"));

  const filteredTiers = useMemo(() => {
    const withoutSelf = excludeWorkspaceSelfCustomers(tiers, organization);
    if (!form || partyKind === "none") return withoutSelf;
    return withoutSelf.filter((t) => t.kind === partyKind);
  }, [tiers, form, partyKind, organization]);

  const vatModeOptions = useMemo(() => {
    if (!form)
      return [] as { value: ReviewFormState["vatMode"]; label: string }[];
    if (
      form.docType === "customer_invoice" ||
      form.docType === "customer_quote" ||
      form.docType === "customer_order"
    ) {
      return [
        { value: "normale" as const, label: "TVA classique" },
        { value: "sans" as const, label: "Sans TVA" },
        {
          value: "autoliquidation_chantier" as const,
          label: "Autoliquidation — chantier (art. 283)",
        },
      ];
    }
    if (form.docType === "supplier_invoice") {
      return [
        { value: "normale" as const, label: "TVA classique" },
        { value: "sans" as const, label: "Sans TVA" },
        {
          value: "autoliquidation_sous_traitance" as const,
          label: "Autoliquidation — sous-traitance (art. 283)",
        },
      ];
    }
    if (form.docType === "bank_statement") {
      return [
        { value: "sans" as const, label: "Sans TVA (mouvement bancaire)" },
      ];
    }
    return [
      { value: "normale" as const, label: "TVA classique" },
      { value: "sans" as const, label: "Sans TVA" },
    ];
  }, [form]);

  const filteredVatCodes = useMemo(() => {
    if (!form) return vatCodes;
    if (
      form.docType === "customer_invoice" ||
      form.docType === "customer_quote" ||
      form.docType === "customer_order"
    ) {
      if (form.vatMode === "sans")
        return vatCodes.filter((c) => c.direction === "exempt");
      if (form.vatMode === "autoliquidation_chantier")
        return vatCodes.filter(
          (c) => c.direction === "reverse" || c.direction === "exempt",
        );
      return vatCodes.filter((c) => c.direction === "collected");
    }
    if (form.docType === "bank_statement") {
      return vatCodes.filter((c) => c.direction === "exempt");
    }
    if (form.vatMode === "sans")
      return vatCodes.filter((c) => c.direction === "exempt");
    if (form.vatMode === "autoliquidation_sous_traitance")
      return vatCodes.filter((c) => c.direction === "reverse");
    return vatCodes.filter((c) => c.direction === "deductible");
  }, [form, vatCodes]);

  async function onConfirm() {
    if (!form || !selected) return;
    if (!canConfirm) {
      setError(
        meta?.comingSoonHint ||
          "Précisez le type de document pour proposer une écriture ou une fiche commerciale.",
      );
      return;
    }
    if (!form.entryDate.trim()) {
      setError(
        "Indiquez la date figurant sur la facture / pièce (pas la date d’import).",
      );
      return;
    }
    const htCents = parseEurosToCents(form.htStr);
    if (htCents <= 0) {
      setError(
        form.docType === "bank_statement"
          ? "Indiquez le montant du mouvement (ex. 150,00)."
          : "Indiquez un montant HT valide (ex. 100,00).",
      );
      return;
    }
    if (
      partyNeeded &&
      !form.thirdPartyId &&
      form.createSupplierName.trim().length < 2
    ) {
      setError(
        partyKind === "customer"
          ? "Choisissez un client existant ou saisissez un nom pour en créer un."
          : "Choisissez un fournisseur existant ou saisissez un nom pour en créer un.",
      );
      return;
    }
    if (
      partyKind === "customer" &&
      organization &&
      !form.thirdPartyId &&
      partyMatchesOrganization(
        organization,
        form.createSupplierName,
        form.createSupplierSiret,
      )
    ) {
      setError(
        "La société du workspace (Ma SAS) ne peut pas être un client — c’est vous.",
      );
      return;
    }
    const vatParsed = parseEurosToCents(form.vatStr);
    // Toujours envoyer un montant explicite en mode classique (y compris 0) :
    // `null` ferait recalculer 20 % côté Rust et créerait à tort un 44571.
    const vatCents =
      form.vatMode === "normale"
        ? Math.max(0, Number.isFinite(vatParsed) ? vatParsed : 0)
        : null;
    setBusy(true);
    setError(null);
    try {
      const journal = form.journalCode || suggestedJournal(form);
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(
          createsOrder
            ? "Aperçu : une commande aurait été créée dans Commercial → Commandes. Passez par le desktop pour persister."
            : createsQuote
              ? "Aperçu : un devis aurait été créé dans Commercial → Devis. Passez par le desktop pour persister."
              : `Aperçu : écriture ${journal} aurait été postée après confirmation. Passez par le desktop pour persister.`,
        );
        // Même UX que le desktop : la pièce quitte la file immédiatement.
        applyQueueAfterRemoval(selected.id, imports);
        return;
      }
      const removedId = selected.id;
      const confirmed = await api.confirmDocumentImport(
        removedId,
        toConfirmInput({ ...form, journalCode: journal }, htCents, vatCents),
      );
      if (confirmed.docType === "customer_order" && confirmed.orderId) {
        const num =
          confirmed.extraction.confirmedOrderNumber ||
          confirmed.extraction.invoiceNumber ||
          `#${confirmed.orderId}`;
        setStatus(
          `Commande ${num} créée dans Commercial → Commandes (suivi). Aucune écriture comptable. La revue Import était le filet de validation.`,
        );
      } else if (confirmed.docType === "customer_quote" && confirmed.quoteId) {
        const num =
          confirmed.extraction.confirmedQuoteNumber ||
          confirmed.extraction.invoiceNumber ||
          `#${confirmed.quoteId}`;
        setStatus(
          `Devis ${num} créé dans Commercial → Devis (suivi). Aucune écriture comptable. La revue Import était le filet de validation.`,
        );
      } else {
        const asAvoir = confirmed.extraction.confirmedIsCreditNote === true;
        const invoiceBit =
          confirmed.docType === "customer_invoice" && confirmed.invoiceId
            ? asAvoir
              ? ` Avoir #${confirmed.invoiceId} créé dans Factures (kind credit_note).`
              : ` Facture #${confirmed.invoiceId} créée dans Factures (Encaisser).`
            : "";
        setStatus(
          asAvoir
            ? `Écriture avoir #${confirmed.entryId} postée (${journal}, sens inversé) — visible au Grand livre, TVA et FEC.${invoiceBit} La revue Import était le filet de validation.`
            : `Écriture #${confirmed.entryId} postée (${journal}) — visible au Grand livre, TVA et FEC.${invoiceBit} La revue Import était le filet de validation.`,
        );
      }
      // Optimistic : retire tout de suite, puis sync file pending_review.
      applyQueueAfterRemoval(removedId, imports);
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onDiscard() {
    if (!selected || selected.status !== "pending_review") return;
    setBusy(true);
    try {
      const removedId = selected.id;
      if (PREVIEW || !isTauriRuntime()) {
        applyQueueAfterRemoval(removedId, imports);
        setStatus("Import supprimé (aperçu).");
        return;
      }
      await api.discardDocumentImport(removedId);
      // Optimistic + reload : pas de ligne fantôme, prochain pending ouvert.
      applyQueueAfterRemoval(removedId, imports);
      await reload();
      setStatus("Import supprimé.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const pending = activeImportQueue(imports);
  const journalLabel = form?.journalCode || meta?.defaultJournal || "…";

  const isReviewing = Boolean(form && selected);

  return (
    <PageChrome
      className={`panel document-import-screen${isReviewing ? " is-reviewing" : ""}`}
      header={
        <header className="panel-head">
          <div>
            <h1>Import documents</h1>
            <p>
              Déposez une facture, un ticket, une note de frais ou un relevé
              (PDF / image). SasCompta lit le texte en local et propose une
              écriture (ACH, VTE, OD ou BQ) —{" "}
              <strong>vous confirmez avant comptabilisation</strong>. À la
              confirmation l’écriture est postée (Grand livre / TVA / FEC) ; la
              pièce jointe reste liée.
            </p>
          </div>
          {onNavigate && (
            <button
              type="button"
              className="ghost"
              onClick={() => onNavigate("ecritures")}
            >
              Voir les écritures →
            </button>
          )}
        </header>
      }
    >
      {error && <p className="error">{error}</p>}
      {status && <p className="ok">{status}</p>}

      <div className="document-import-ingest">
        <div
          className={`import-dropzone${dragOver ? " is-over" : ""}`}
          onDragOver={(e) => {
            e.preventDefault();
            setDragOver(true);
          }}
          onDragLeave={() => setDragOver(false)}
          onDrop={onDrop}
        >
          <p>
            Glissez un PDF / image ici, ou choisissez un fichier. Le fichier est
            copié à côté de votre société (dossier <code>.files/imports</code>).
          </p>
          <div className="btn-row">
            <button
              type="button"
              className="primary"
              disabled={busy}
              onClick={() => void onPickFile()}
            >
              Choisir un PDF / image
            </button>
          </div>
          <p className="muted tiny">
            Extraction locale (couche texte PDF). Pas d’API cloud payante. Image
            ou PDF scanné : complètez les montants à la revue (OCR local
            optionnel plus tard).
          </p>
        </div>

        <div className="document-import-ingest-companions">
          <div className="companion-import-slot">
            <FolderWatchPanel
              compact
              onDocumentReceived={() => void reload()}
            />
          </div>

          <div className="companion-import-slot">
            <CompanionBridgePanel
              compact
              onDocumentReceived={() => void reload()}
            />
          </div>
        </div>
      </div>

      <div
        className="document-import-layout"
        role="region"
        aria-label="File de revue et panneau d’écriture"
      >
        <aside className="document-import-list" aria-label="Documents en revue">
          <div className="document-import-list-head">
            <h2>En revue ({pending.length})</h2>
            <p className="muted tiny">
              Confirmer ou Supprimer retire la pièce tout de suite ; le voisin
              suivant s’ouvre à droite — sans remonter en haut de la file.
            </p>
          </div>
          <div
            className="document-import-list-scroll"
            ref={listScrollRef}
          >
            {pending.length === 0 && (
              <p className="muted">Aucun document en attente.</p>
            )}
            <ul>
              {pending.map((d) => (
                <li key={d.id}>
                  <button
                    type="button"
                    className={d.id === selectedId ? "is-active" : ""}
                    onClick={() => selectDoc(d)}
                  >
                    <span className="doc-name">{d.sourceFileName}</span>
                    <span className="doc-meta">
                      {docTypeMeta(d.docType).label}
                      {d.extraction.creditNoteHint
                        ? " · indice avoir"
                        : ""} · {confidenceLabel(d.confidence)}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        </aside>

        <div className="document-import-review-col">
          <section
            className="document-import-review"
            aria-label="Revue avant écriture"
          >
            {!form || !selected ? (
              <p className="muted document-import-review-empty">
                Importez un document pour ouvrir l’écran de revue guidée.
              </p>
            ) : (
              <>
                <header className="document-import-review-head">
                  <h2>
                    {createsOrder
                      ? "Revue avant commande"
                      : createsQuote
                        ? "Revue avant devis"
                        : "Revue avant écriture"}
                  </h2>
                  <p className="muted">
                    Méthode : <strong>{selected.extractionMethod}</strong> ·
                    confiance{" "}
                    <strong>{confidenceLabel(selected.confidence)}</strong> (
                    {Math.round(selected.confidence * 100)} %) · statut{" "}
                    <strong>{selected.status}</strong>
                  </p>
                  {selected.extraction.notes && (
                    <p className="hint-banner">{selected.extraction.notes}</p>
                  )}
                  {selected.status === "pending_review" &&
                    selected.extraction.creditNoteHint &&
                    creditNoteApplicable(form.docType) &&
                    !form.isAvoir && (
                      <p className="hint-banner warn">
                        Indice PDF : ce document ressemble à un avoir (note de
                        crédit). Cochez « Avoir » ci-dessous pour inverser
                        l’écriture — la sélection manuelle est obligatoire.
                      </p>
                    )}
                </header>

                <div className="document-import-review-body">
                  <div className="document-import-review-split">
                    <ImportDocumentPreview
                      doc={selected}
                      previewMode={PREVIEW || !isTauriRuntime()}
                    />
                    <div className="document-import-review-fields">
                  <div className="form-grid">
                    <label>
                      <LabelWithHelp topic="importDocType">
                        Type détecté
                      </LabelWithHelp>
                      <select
                        value={form.docType}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm(applyDocTypeDefaults(form, e.target.value))
                        }
                      >
                        {DOC_TYPE_REGISTRY.map((t) => (
                          <option key={t.id} value={t.id}>
                            {t.label}
                            {!confirmSupported(t) ? " — à préciser" : ""}
                          </option>
                        ))}
                      </select>
                      <span className="field-hint">{meta?.shortHelp}</span>
                      {!canConfirm && meta?.comingSoonHint && (
                        <span className="field-hint warn">
                          {meta.comingSoonHint}
                        </span>
                      )}
                    </label>

                    {creditNoteApplicable(form.docType) && (
                      <div className="import-avoir-field">
                        <label className="field checkbox">
                          <input
                            type="checkbox"
                            checked={form.isAvoir}
                            disabled={selected.status !== "pending_review"}
                            onChange={(e) => {
                              const isAvoir = e.target.checked;
                              const party =
                                form.createSupplierName ||
                                tiers.find((t) => t.id === form.thirdPartyId)
                                  ?.name ||
                                "";
                              const autoLabel =
                                form.label.startsWith("Import ");
                              setForm({
                                ...form,
                                isAvoir,
                                label: autoLabel
                                  ? isAvoir
                                    ? form.docType === "customer_invoice"
                                      ? `Import avoir client ${form.pieceRef || party}`.trim()
                                      : `Import avoir fournisseur ${form.pieceRef || party}`.trim()
                                    : form.docType === "customer_invoice"
                                      ? `Import facture client ${form.pieceRef || party}`.trim()
                                      : `Import facture fournisseur ${form.pieceRef || party}`.trim()
                                  : form.label,
                              });
                            }}
                          />
                          <LabelWithHelp topic="importAvoir">
                            Avoir (note de crédit)
                          </LabelWithHelp>
                        </label>
                        <span className="field-hint">
                          {form.isAvoir
                            ? form.docType === "customer_invoice"
                              ? "VTE inversée + fiche Factures en kind « credit_note »."
                              : "ACH inversée (charge / TVA / 401 au sens avoir)."
                            : "Non — facture normale. Cochez si c’est un avoir."}
                        </span>
                      </div>
                    )}

                    <label>
                      <LabelWithHelp topic="piece">
                        N° pièce <span className="muted">(optionnel)</span>
                      </LabelWithHelp>
                      <input
                        value={form.pieceRef}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm({ ...form, pieceRef: e.target.value })
                        }
                        placeholder="ex. FA-2026-0042 — vide → IMP-…"
                        aria-required="false"
                      />
                    </label>

                    <label>
                      Date facture / pièce
                      <input
                        type="date"
                        value={form.entryDate}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm({ ...form, entryDate: e.target.value })
                        }
                        required
                      />
                      <span className="field-hint">
                        {selected.extraction?.issueDate
                          ? "Date lue sur le document — classe l’import dans l’exercice concerné."
                          : "Aucune date lue sur le PDF : saisissez la date figurant sur la pièce (pas la date d’import)."}
                      </span>
                    </label>

                    <label>
                      <LabelWithHelp topic="libelle">Libellé</LabelWithHelp>
                      <input
                        value={form.label}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm({ ...form, label: e.target.value })
                        }
                      />
                    </label>

                    <label>
                      <LabelWithHelp topic="montantHt">
                        {form.docType === "bank_statement"
                          ? "Montant mouvement (€)"
                          : "Montant HT (€)"}
                      </LabelWithHelp>
                      <input
                        value={form.htStr}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm({ ...form, htStr: e.target.value })
                        }
                      />
                    </label>

                    {form.docType !== "bank_statement" && (
                      <label>
                        TVA (€)
                        <input
                          value={form.vatStr}
                          disabled={
                            selected.status !== "pending_review" ||
                            form.vatMode !== "normale"
                          }
                          onChange={(e) =>
                            setForm({ ...form, vatStr: e.target.value })
                          }
                        />
                      </label>
                    )}

                    <label>
                      <LabelWithHelp topic="regimeTvaSaisie">
                        Régime TVA
                      </LabelWithHelp>
                      <select
                        value={form.vatMode}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) => {
                          const vatMode = e.target
                            .value as ReviewFormState["vatMode"];
                          setForm({
                            ...form,
                            vatMode,
                            htAccount:
                              vatMode === "autoliquidation_sous_traitance"
                                ? "604"
                                : form.docType === "customer_invoice" ||
                                    form.docType === "customer_quote" ||
                                    form.docType === "customer_order"
                                  ? form.htAccount || "706"
                                  : form.docType === "expense_receipt" ||
                                      form.docType === "ticket"
                                    ? form.htAccount || "625"
                                    : form.htAccount || "606",
                            vatCode:
                              vatMode === "autoliquidation_sous_traitance" ||
                              vatMode === "autoliquidation_chantier"
                                ? "T20R"
                                : vatMode === "sans"
                                  ? "TEX"
                                  : form.docType === "customer_invoice" ||
                                      form.docType === "customer_quote" ||
                                      form.docType === "customer_order"
                                    ? "T20C"
                                    : "T20D",
                          });
                        }}
                      >
                        {vatModeOptions.map((o) => (
                          <option key={o.value} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </select>
                    </label>

                    {form.docType !== "bank_statement" && (
                      <label>
                        <LabelWithHelp topic="codeTva">Code TVA</LabelWithHelp>
                        <select
                          value={form.vatCode}
                          disabled={selected.status !== "pending_review"}
                          onChange={(e) => {
                            const code = e.target.value;
                            const vc = vatCodes.find((c) => c.code === code);
                            setForm({
                              ...form,
                              vatCode: code,
                              rateBp: vc?.rateBp ?? form.rateBp,
                            });
                          }}
                        >
                          {filteredVatCodes.map((c) => (
                            <option key={c.code} value={c.code}>
                              {c.code} — {c.label}
                            </option>
                          ))}
                        </select>
                      </label>
                    )}

                    <label>
                      {form.docType === "customer_invoice" ||
                      form.docType === "customer_quote" ||
                      form.docType === "customer_order"
                        ? "Compte produit"
                        : form.docType === "bank_statement"
                          ? "Contrepartie (souvent 471)"
                          : "Compte charge"}
                      <input
                        value={form.htAccount}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm({ ...form, htAccount: e.target.value })
                        }
                      />
                    </label>

                    {(form.docType === "expense_receipt" ||
                      form.docType === "ticket") && (
                      <label>
                        Règlement / contrepartie
                        <select
                          value={form.counterpartAccount}
                          disabled={selected.status !== "pending_review"}
                          onChange={(e) => {
                            const counterpartAccount = e.target.value;
                            const opt = FRAIS_SETTLEMENT_OPTIONS.find((o) =>
                              counterpartAccount.startsWith(o.account),
                            );
                            setForm({
                              ...form,
                              counterpartAccount,
                              journalCode: opt?.journal ?? form.journalCode,
                            });
                          }}
                        >
                          {FRAIS_SETTLEMENT_OPTIONS.map((o) => (
                            <option key={o.account} value={o.account}>
                              {o.label}
                            </option>
                          ))}
                        </select>
                      </label>
                    )}

                    {form.docType === "bank_statement" && (
                      <label>
                        Sens du mouvement
                        <select
                          value={form.bankDirection}
                          disabled={selected.status !== "pending_review"}
                          onChange={(e) =>
                            setForm({
                              ...form,
                              bankDirection: e.target
                                .value as ReviewFormState["bankDirection"],
                            })
                          }
                        >
                          <option value="debit">Sortie (crédit 512)</option>
                          <option value="credit">Entrée (débit 512)</option>
                        </select>
                      </label>
                    )}

                    {form.docType === "bank_statement" &&
                      Array.isArray(
                        (selected.extraction as { bankMovements?: unknown })
                          ?.bankMovements,
                      ) &&
                      (
                        (selected.extraction as { bankMovements: unknown[] })
                          .bankMovements?.length ?? 0
                      ) > 0 && (
                        <div className="field span-2">
                          <span className="field-caption">
                            Mouvements OFX/CSV (
                            {
                              (
                                selected.extraction as {
                                  bankMovements: unknown[];
                                }
                              ).bankMovements.length
                            }
                            ) — lettrage / ignore HITL dans Banque (jamais auto
                            post)
                          </span>
                          <ul className="plain-list muted">
                            {(
                              selected.extraction as {
                                bankMovements: Array<{
                                  index?: number;
                                  date?: string;
                                  amountCents?: number;
                                  direction?: string;
                                  label?: string;
                                  status?: string;
                                }>;
                              }
                            ).bankMovements
                              .slice(0, 12)
                              .map((m) => (
                                <li key={m.index ?? JSON.stringify(m)}>
                                  #{m.index ?? "?"}{" "}
                                  {m.date ?? "—"} ·{" "}
                                  {((m.amountCents ?? 0) / 100).toFixed(2)} € ·{" "}
                                  {m.direction === "credit"
                                    ? "entrée"
                                    : "sortie"}
                                  {m.label ? ` · ${m.label}` : ""} ·{" "}
                                  {m.status ?? "pending"}
                                </li>
                              ))}
                          </ul>
                        </div>
                      )}

                    <label>
                      Journal
                      <input
                        value={form.journalCode}
                        disabled={selected.status !== "pending_review"}
                        onChange={(e) =>
                          setForm({ ...form, journalCode: e.target.value })
                        }
                      />
                    </label>
                  </div>

                  {showParty && (
                    <div className="form-grid">
                      <div className="field span-2">
                        <span className="field-caption">
                          <LabelWithHelp topic="tiers">
                            {partyKind === "customer"
                              ? "Client"
                              : "Fournisseur"}
                            {!partyNeeded ? " (optionnel)" : ""}
                          </LabelWithHelp>
                        </span>
                        <ThirdPartySelect
                          tiers={filteredTiers}
                          value={form.thirdPartyId}
                          kind={
                            partyKind === "customer" ? "customer" : "supplier"
                          }
                          disabled={selected.status !== "pending_review"}
                          organization={organization}
                          onChange={(id) =>
                            setForm({
                              ...form,
                              thirdPartyId: id,
                              createSupplierName: id
                                ? ""
                                : form.createSupplierName,
                            })
                          }
                          onCreated={(tp) => {
                            setTiers((prev) =>
                              prev.some((t) => t.id === tp.id)
                                ? prev
                                : [...prev, tp],
                            );
                            setForm({
                              ...form,
                              thirdPartyId: tp.id,
                              createSupplierName: "",
                            });
                          }}
                        />
                      </div>
                      {!form.thirdPartyId && (
                        <>
                          <label>
                            Nouveau{" "}
                            {partyKind === "customer"
                              ? "client"
                              : "fournisseur"}{" "}
                            — nom
                            <input
                              value={form.createSupplierName}
                              disabled={selected.status !== "pending_review"}
                              placeholder="Raison sociale"
                              onChange={(e) =>
                                setForm({
                                  ...form,
                                  createSupplierName: e.target.value,
                                })
                              }
                            />
                          </label>
                          <label>
                            Code (optionnel)
                            <input
                              value={form.createSupplierCode}
                              disabled={selected.status !== "pending_review"}
                              placeholder={
                                partyKind === "customer" ? "C003" : "F003"
                              }
                              onChange={(e) =>
                                setForm({
                                  ...form,
                                  createSupplierCode: e.target.value,
                                })
                              }
                            />
                          </label>
                          <label>
                            SIRET (optionnel)
                            <input
                              value={form.createSupplierSiret}
                              disabled={selected.status !== "pending_review"}
                              onChange={(e) =>
                                setForm({
                                  ...form,
                                  createSupplierSiret: e.target.value,
                                })
                              }
                            />
                          </label>
                        </>
                      )}
                    </div>
                  )}

                  {createsQuote &&
                    form &&
                    selected.status === "pending_review" && (
                      <details className="proposed-lines">
                        <summary>Fiche devis proposée</summary>
                        <p className="muted tiny">
                          À la confirmation : devis «{" "}
                          {form.pieceRef || "n° externe"} » dans Commercial →
                          Devis (statut Envoyé). Pas d’écriture au Grand livre.
                        </p>
                      </details>
                    )}

                  {createsOrder &&
                    form &&
                    selected.status === "pending_review" && (
                      <details className="proposed-lines">
                        <summary>Fiche commande proposée</summary>
                        <p className="muted tiny">
                          À la confirmation : commande «{" "}
                          {form.pieceRef || "n° externe"} » dans Commercial →
                          Commandes (statut Confirmée). Pas d’écriture au Grand
                          livre.
                        </p>
                      </details>
                    )}

                  {canPost && proposed.length > 0 && (
                    <details className="proposed-lines">
                      <summary>
                        Lignes proposées ({journalLabel}
                        {form.isAvoir ? " · avoir" : ""})
                      </summary>
                      <p className="muted tiny">
                        {form.isAvoir
                          ? "Aperçu avoir — sens débit/crédit inversé. Postée à la confirmation."
                          : "Aperçu — postée à la confirmation (plus d’étape Valider)."}
                      </p>
                      <table>
                        <thead>
                          <tr>
                            <th>Compte</th>
                            <th>Débit</th>
                            <th>Crédit</th>
                            <th>TVA</th>
                          </tr>
                        </thead>
                        <tbody>
                          {proposed.map((l, i) => (
                            <tr key={i}>
                              <td>{l.accountNumber}</td>
                              <td>
                                {l.debitCents ? formatEuros(l.debitCents) : ""}
                              </td>
                              <td>
                                {l.creditCents
                                  ? formatEuros(l.creditCents)
                                  : ""}
                              </td>
                              <td>{l.vatCode ?? ""}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </details>
                  )}

                  {selected.extraction.rawTextPreview && (
                    <details className="raw-extract">
                      <summary>Texte extrait (aperçu)</summary>
                      <pre>{selected.extraction.rawTextPreview}</pre>
                    </details>
                  )}
                    </div>
                  </div>
                </div>

                {selected.status === "pending_review" && (
                  <footer className="document-import-review-actions">
                    <div className="btn-row">
                      <button
                        type="button"
                        className="primary"
                        disabled={busy || !canConfirm}
                        onClick={() => void onConfirm()}
                      >
                        {createsOrder
                          ? "Confirmer → créer la commande"
                          : createsQuote
                            ? "Confirmer → créer le devis"
                            : `Confirmer → poster ${journalLabel}`}
                      </button>
                      <button
                        type="button"
                        className="ghost"
                        disabled={busy}
                        onClick={() => void onDiscard()}
                      >
                        Supprimer
                      </button>
                    </div>
                  </footer>
                )}
              </>
            )}
          </section>
        </div>
      </div>
    </PageChrome>
  );
}
