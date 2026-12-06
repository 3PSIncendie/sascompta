import { useEffect, useMemo, useState } from "react";
import { CompanionBridgePanel } from "../components/CompanionBridgePanel";
import { FolderWatchPanel } from "../components/FolderWatchPanel";
import { DeadlineReminders } from "../components/DeadlineReminders";
import { FieldHelp, LabelWithHelp } from "../components/FieldHelp";
import { PageChrome } from "../components/PageChrome";
import {
  AUTONOMY_OPTIONS,
  isAutonomyLevel,
  type AutonomyLevel,
} from "../lib/proposals";
import {
  ANTHROPIC_CONSOLE_KEYS_URL,
  applyClaudeProviderDefaults,
  brainProviderFromBase,
  coerceClaudeSettings,
  consumeHectorSettingsFocus,
  DEFAULT_BRAIN_SETTINGS,
  looksLikeAnthropicKey,
  OPENAI_COMPAT_DEFAULTS,
  type AnthropicCliDetectResult,
  type BrainLlmProvider,
  type BrainSettings,
} from "../lib/brain";
import { api } from "../lib/api";
import { formatEuros, parseEurosToCents } from "../lib/money";
import { isTauriRuntime } from "../lib/updater";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  OBLIGATION_PHASES,
  phaseLabel,
  previewEinvoiceProfile,
} from "../modules/billing/einvoice";
import { workspaceWithBillingNotes } from "../modules/billing/maSasBillingNotes";
import {
  parseNextNumInput,
  currentPreviewMonth,
  previewDocumentSequences,
  previewNumber,
} from "../modules/billing/sequences";
import type {
  DocumentSequenceInfo,
  DsnDepositProfile,
  EinvoicePartyProfile,
  L4DelegationStatus,
  OrganismSendJournalEntry,
  TvaEdiProfile,
  UpdateOrganizationInput,
  WorkspaceInfo,
} from "../lib/types";

const VAT_OPTIONS = [
  { value: "reel_mensuel", label: "Réel mensuel (CA3 chaque mois)" },
  {
    value: "reel_trimestriel",
    label: "Réel trimestriel (CA3 chaque trimestre)",
  },
  { value: "franchise", label: "Franchise en base (pas de TVA facturée)" },
] as const;

const LEGAL_OPTIONS = [
  { value: "SAS", label: "SAS — Société par actions simplifiée" },
  { value: "SASU", label: "SASU — SAS à associé unique" },
] as const;

function centsToEuroInput(cents: number): string {
  const euros = cents / 100;
  return euros.toFixed(2).replace(".", ",");
}

function validateForm(input: {
  name: string;
  siren: string;
  siret: string;
  capital: string;
  displayName: string;
  label: string;
  startDate: string;
  endDate: string;
}): string | null {
  if (input.name.trim().length < 2) {
    return "Indiquez la raison sociale (au moins 2 caractères).";
  }
  const siren = input.siren.replace(/\s/g, "");
  if (!/^\d{9}$/.test(siren)) {
    return "Le SIREN doit contenir exactement 9 chiffres.";
  }
  const siret = input.siret.replace(/\s/g, "");
  if (siret && !/^\d{14}$/.test(siret)) {
    return "Le SIRET doit contenir exactement 14 chiffres (ou rester vide).";
  }
  if (siret && !siret.startsWith(siren)) {
    return "Le SIRET doit commencer par le SIREN saisi.";
  }
  if (
    input.capital.trim() &&
    Number.isNaN(
      Number(
        input.capital.replace(/\s/g, "").replace(",", ".").replace("€", ""),
      ),
    )
  ) {
    return "Capital : indiquez un montant en euros (ex. 1000 ou 1 000,00).";
  }
  if (input.displayName.trim().length < 2) {
    return "Indiquez un profil local (ex. Dirigeant).";
  }
  if (!input.label.trim()) {
    return "Indiquez le libellé d’exercice (ex. 2026).";
  }
  if (
    !/^\d{4}-\d{2}-\d{2}$/.test(input.startDate) ||
    !/^\d{4}-\d{2}-\d{2}$/.test(input.endDate)
  ) {
    return "Les dates d’exercice doivent être au format AAAA-MM-JJ.";
  }
  if (input.startDate > input.endDate) {
    return "La date de début doit précéder la date de fin.";
  }
  return null;
}

function buildPayload(form: {
  name: string;
  siren: string;
  siret: string;
  legalForm: string;
  vatRegime: string;
  address: string;
  email: string;
  iban: string;
  bic: string;
  capital: string;
  displayName: string;
  label: string;
  startDate: string;
  endDate: string;
  cfeEnabled: boolean;
  cvaeEnabled: boolean;
}): UpdateOrganizationInput {
  return {
    name: form.name.trim(),
    siren: form.siren.replace(/\s/g, ""),
    siret: form.siret.replace(/\s/g, "") || null,
    legalForm: form.legalForm,
    vatRegime: form.vatRegime,
    address: form.address.trim() || null,
    email: form.email.trim() || null,
    iban: form.iban.replace(/\s/g, "") || null,
    bic: form.bic.replace(/\s/g, "") || null,
    capitalCents: parseEurosToCents(form.capital),
    displayName: form.displayName.trim(),
    fiscalYearLabel: form.label.trim(),
    startDate: form.startDate,
    endDate: form.endDate,
    cfeEnabled: form.cfeEnabled,
    cvaeEnabled: form.cvaeEnabled,
  };
}

export function MaSasScreen({
  workspace,
  onWorkspaceChange,
}: {
  workspace: WorkspaceInfo;
  onWorkspaceChange: (w: WorkspaceInfo) => void;
}) {
  const { organization: org, fiscalYear: fy, profile } = workspace;
  const fyOpen = fy.status === "open";
  const isPreview = workspace.path.startsWith("/preview/");

  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(org.name);
  const [siren, setSiren] = useState(org.siren);
  const [siret, setSiret] = useState(org.siret ?? "");
  const [legalForm, setLegalForm] = useState(org.legalForm || "SAS");
  const [vatRegime, setVatRegime] = useState(normalizeVat(org.vatRegime));
  const [address, setAddress] = useState(org.address ?? "");
  const [email, setEmail] = useState(org.email ?? "");
  const [iban, setIban] = useState(org.iban ?? "");
  const [bic, setBic] = useState(org.bic ?? "");
  const [capital, setCapital] = useState(centsToEuroInput(org.capitalCents));
  const [displayName, setDisplayName] = useState(profile.displayName);
  const [label, setLabel] = useState(fy.label);
  const [startDate, setStartDate] = useState(fy.startDate);
  const [endDate, setEndDate] = useState(fy.endDate);
  const [cfeEnabled, setCfeEnabled] = useState(!!org.cfeEnabled);
  const [cvaeEnabled, setCvaeEnabled] = useState(!!org.cvaeEnabled);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [eiProfile, setEiProfile] = useState<EinvoicePartyProfile | null>(null);
  const [eiPhase, setEiPhase] = useState("receive_only");
  const [eiReceiveFrom, setEiReceiveFrom] = useState("2026-09-01");
  const [eiEmitFrom, setEiEmitFrom] = useState("2027-09-01");
  const [eiVatNumber, setEiVatNumber] = useState("");
  const [eiRoutingId, setEiRoutingId] = useState("");
  const [pdpProvider, setPdpProvider] = useState("");
  const [pdpApiBase, setPdpApiBase] = useState("");
  const [pdpTechId, setPdpTechId] = useState("");
  const [pdpConnectorMode, setPdpConnectorMode] = useState("local_stub");
  const [pdpOutboxDir, setPdpOutboxDir] = useState("");
  const [eiStatus, setEiStatus] = useState<string | null>(null);
  const [tvaEdiProfile, setTvaEdiProfile] = useState<TvaEdiProfile | null>(
    null,
  );
  const [tvaEdiProvider, setTvaEdiProvider] = useState("");
  const [tvaEdiMode, setTvaEdiMode] = useState("local_stub");
  const [tvaEdiOutbox, setTvaEdiOutbox] = useState("");
  const [tvaEdiTechId, setTvaEdiTechId] = useState("");
  const [tvaEdiPartnerRef, setTvaEdiPartnerRef] = useState("");
  const [tvaEdiStatus, setTvaEdiStatus] = useState<string | null>(null);
  const [dsnDepProfile, setDsnDepProfile] = useState<DsnDepositProfile | null>(
    null,
  );
  const [dsnDepProvider, setDsnDepProvider] = useState("");
  const [dsnDepMode, setDsnDepMode] = useState("local_stub");
  const [dsnDepOutbox, setDsnDepOutbox] = useState("");
  const [dsnDepTechId, setDsnDepTechId] = useState("");
  const [dsnDepPartnerRef, setDsnDepPartnerRef] = useState("");
  const [dsnDepStatus, setDsnDepStatus] = useState<string | null>(null);
  const [sequences, setSequences] = useState<DocumentSequenceInfo[]>([]);
  const [seqDrafts, setSeqDrafts] = useState<Record<string, string>>({});
  const [seqStatus, setSeqStatus] = useState<string | null>(null);
  const [seqError, setSeqError] = useState<string | null>(null);
  const [billingNotes, setBillingNotes] = useState(
    org.invoiceBillingNotes ?? "",
  );
  const [billingNotesStatus, setBillingNotesStatus] = useState<string | null>(
    null,
  );
  const [billingNotesError, setBillingNotesError] = useState<string | null>(
    null,
  );
  const [autonomy, setAutonomy] = useState<AutonomyLevel>("L1");
  const [autonomyStatus, setAutonomyStatus] = useState<string | null>(null);
  const [autonomyError, setAutonomyError] = useState<string | null>(null);
  const [autonomyBusy, setAutonomyBusy] = useState(false);
  const [l4Status, setL4Status] = useState<L4DelegationStatus | null>(null);
  const [l4Hitl, setL4Hitl] = useState(false);
  const [l4Busy, setL4Busy] = useState(false);
  const [l4Error, setL4Error] = useState<string | null>(null);
  const [l4Ok, setL4Ok] = useState<string | null>(null);
  const [l4Journal, setL4Journal] = useState<OrganismSendJournalEntry[]>([]);
  const [l4MaxNet, setL4MaxNet] = useState("");
  const [l4MaxDelta, setL4MaxDelta] = useState("");
  const [l4BlockTiers, setL4BlockTiers] = useState(false);
  const [l4PolicyHitl, setL4PolicyHitl] = useState(false);
  const [brainSettings, setBrainSettings] = useState<BrainSettings>(
    DEFAULT_BRAIN_SETTINGS,
  );
  const [brainApiBase, setBrainApiBase] = useState(DEFAULT_BRAIN_SETTINGS.apiBase);
  const [brainApiModel, setBrainApiModel] = useState(
    DEFAULT_BRAIN_SETTINGS.apiModel,
  );
  const [brainApiKey, setBrainApiKey] = useState("");
  const [brainTts, setBrainTts] = useState(false);
  const [brainStatus, setBrainStatus] = useState<string | null>(null);
  const [brainError, setBrainError] = useState<string | null>(null);
  const [brainBusy, setBrainBusy] = useState(false);
  const [cliDetect, setCliDetect] = useState<AnthropicCliDetectResult | null>(
    null,
  );
  const [cliBusy, setCliBusy] = useState(false);
  const brainProvider: BrainLlmProvider = brainProviderFromBase(brainApiBase);

  function applyProviderToForm(provider: BrainLlmProvider) {
    if (provider === "claude") {
      const next = applyClaudeProviderDefaults({
        apiBase: brainApiBase,
        apiModel: brainApiModel,
      });
      setBrainApiBase(next.apiBase);
      setBrainApiModel(next.apiModel);
      return;
    }
    setBrainApiBase(OPENAI_COMPAT_DEFAULTS.apiBase);
    setBrainApiModel(
      brainApiModel.trim().toLowerCase().startsWith("gpt-")
        ? brainApiModel.trim()
        : OPENAI_COMPAT_DEFAULTS.apiModel,
    );
  }

  useEffect(() => {
    if (editing) return;
    setName(org.name);
    setSiren(org.siren);
    setSiret(org.siret ?? "");
    setLegalForm(org.legalForm || "SAS");
    setVatRegime(normalizeVat(org.vatRegime));
    setAddress(org.address ?? "");
    setEmail(org.email ?? "");
    setIban(org.iban ?? "");
    setBic(org.bic ?? "");
    setCapital(centsToEuroInput(org.capitalCents));
    setDisplayName(profile.displayName);
    setLabel(fy.label);
    setStartDate(fy.startDate);
    setEndDate(fy.endDate);
    setCfeEnabled(!!org.cfeEnabled);
    setCvaeEnabled(!!org.cvaeEnabled);
    setBillingNotes(org.invoiceBillingNotes ?? "");
  }, [org, fy, profile, editing]);

  function applySequences(rows: DocumentSequenceInfo[]) {
    setSequences(rows);
    const drafts: Record<string, string> = {};
    for (const row of rows) {
      drafts[row.kind] = String(row.nextNum);
    }
    setSeqDrafts(drafts);
  }

  async function refreshL4() {
    if (isPreview || !isTauriRuntime()) {
      setL4Status({
        channel: "tva",
        kind: "ca3",
        periodType: "monthly",
        eligible: false,
        enabled: false,
        blockingReasons: [
          "Aperçu navigateur — activez partner_outbox + partner_ack en bureau",
        ],
        connectorMode: "local_stub",
        validatingJournalId: null,
        delegation: null,
        autoSendArmed: false,
        notes: "Phase F1 — gate only.",
      });
      setL4Journal([]);
      return;
    }
    try {
      const [st, j] = await Promise.all([
        api.l4DelegationStatus("tva", "ca3"),
        api.listL4ValidatingJournal("tva"),
      ]);
      setL4Status(st);
      setL4Journal(j);
      const d = st.delegation;
      setL4MaxNet(
        d?.maxNetCents != null ? centsToEuroInput(d.maxNetCents) : "",
      );
      setL4MaxDelta(
        d?.maxDeltaCents != null ? centsToEuroInput(d.maxDeltaCents) : "",
      );
      setL4BlockTiers(!!d?.blockNewTiers);
    } catch (e) {
      setL4Error(String(e));
    }
  }

  useEffect(() => {
    void (async () => {
      if (isPreview || !isTauriRuntime()) {
        setAutonomy("L1");
        setBrainSettings(DEFAULT_BRAIN_SETTINGS);
        setBrainApiBase(DEFAULT_BRAIN_SETTINGS.apiBase);
        setBrainApiModel(DEFAULT_BRAIN_SETTINGS.apiModel);
        setBrainTts(false);
        setBrainApiKey("");
        await refreshL4();
        return;
      }
      try {
        const level = await api.getAutonomyLevel();
        if (isAutonomyLevel(level)) setAutonomy(level);
      } catch {
        /* défaut L1 */
      }
      try {
        const s = await api.getBrainSettings();
        setBrainSettings(s);
        setBrainApiBase(s.apiBase);
        setBrainApiModel(s.apiModel);
        setBrainTts(s.ttsEnabled);
        setBrainApiKey("");
      } catch {
        /* défaut */
      }
      await refreshL4();
    })();
  }, [workspace.path, isPreview]);

  useEffect(() => {
    if (!consumeHectorSettingsFocus()) return;
    const t = window.setTimeout(() => {
      document
        .getElementById("hector-llm")
        ?.scrollIntoView({ behavior: "smooth", block: "start" });
    }, 80);
    return () => window.clearTimeout(t);
  }, [workspace.path]);

  async function openExternalUrl(url: string) {
    if (isPreview || !isTauriRuntime()) {
      window.open(url, "_blank", "noopener,noreferrer");
      return;
    }
    try {
      await openUrl(url);
    } catch {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }

  async function startCliLogin() {
    setCliBusy(true);
    setBrainError(null);
    setBrainStatus(null);
    try {
      if (isPreview || !isTauriRuntime()) {
        await openExternalUrl(ANTHROPIC_CONSOLE_KEYS_URL);
        setBrainStatus(
          "Aperçu navigateur : ouverture de la console Anthropic (clés API). En desktop, le bouton lance aussi `ant auth login` (fenêtre OAuth).",
        );
        return;
      }
      const result = await api.startAnthropicCliLogin();
      if (result.openUrl) {
        await openExternalUrl(result.openUrl);
      }
      if (result.launched) {
        setBrainStatus(
          `${result.message} Quand le navigateur a terminé, cliquez Détecter puis Importer.`,
        );
      } else if (result.openUrl) {
        setBrainStatus(
          `${result.message} Créez une clé sk-ant-api…, collez-la ci-dessous, Fournisseur = Claude, puis Enregistrer Hector.`,
        );
        window.setTimeout(() => {
          document.getElementById("hector-claude-api-key")?.focus();
        }, 50);
      } else {
        setBrainError(result.message);
      }
    } catch (e) {
      setBrainError(String(e));
    } finally {
      setCliBusy(false);
    }
  }

  async function detectCliCredentials() {
    setCliBusy(true);
    setBrainError(null);
    setBrainStatus(null);
    try {
      if (isPreview || !isTauriRuntime()) {
        const preview: AnthropicCliDetectResult = {
          found: false,
          source: null,
          sourceLabel: null,
          authKind: null,
          hint: null,
          cliAntPresent: false,
          cliClaudePresent: false,
          message:
            "Aperçu navigateur : détection CLI Anthropic indisponible. En desktop, SasCompta lit ant / claude / ANTHROPIC_API_KEY.",
        };
        setCliDetect(preview);
        setBrainStatus(preview.message);
        return;
      }
      const result = await api.detectAnthropicCliCredentials();
      setCliDetect(result);
      if (result.found) {
        // Détecter Claude = basculer immédiatement l’UI hors leftovers OpenAI
        // (base_url + modèle) ; l’import vault reste HITL ensuite.
        const next = applyClaudeProviderDefaults({
          apiBase: brainApiBase,
          apiModel: brainApiModel,
        });
        setBrainApiBase(next.apiBase);
        setBrainApiModel(next.apiModel);
        setBrainStatus(
          `${result.message} — endpoint Claude appliqué (${next.apiBase} · ${next.apiModel}). Importez dans le vault pour activer.`,
        );
      } else {
        setBrainStatus(result.message);
        window.setTimeout(() => {
          document.getElementById("hector-claude-api-key")?.focus();
        }, 50);
      }
    } catch (e) {
      setBrainError(String(e));
    } finally {
      setCliBusy(false);
    }
  }

  async function importCliCredentials() {
    setCliBusy(true);
    setBrainError(null);
    setBrainStatus(null);
    try {
      if (isPreview || !isTauriRuntime()) {
        setBrainStatus(
          "Aperçu : import CLI non persisté. Utilisez l’app desktop.",
        );
        return;
      }
      const source =
        cliDetect?.sourceLabel ??
        "la CLI Anthropic / Claude Code (credentials locaux)";
      const hint = cliDetect?.hint ? ` (${cliDetect.hint})` : "";
      const ok = window.confirm(
        `Importer le credential Claude détecté depuis ${source}${hint} dans le vault chiffré de ce workspace ?\n\nLa clé ne sera jamais réaffichée en clair. Remplace une clé déjà enregistrée.`,
      );
      if (!ok) {
        setBrainStatus("Import CLI annulé — rien n’a été écrit dans le vault.");
        return;
      }
      const imported = await api.importAnthropicCliCredentials(true);
      setBrainSettings(imported.settings);
      setBrainApiBase(imported.settings.apiBase);
      setBrainApiModel(imported.settings.apiModel);
      setBrainTts(imported.settings.ttsEnabled);
      setBrainApiKey("");
      setCliDetect((prev) =>
        prev
          ? {
              ...prev,
              found: true,
              hint: imported.hint,
              sourceLabel: imported.sourceLabel,
              authKind: imported.authKind,
              message: `Importé depuis ${imported.sourceLabel} — ${imported.hint}.`,
            }
          : prev,
      );
      setBrainStatus(
        `Hector : credential importé depuis ${imported.sourceLabel} (${imported.hint}) — ${imported.settings.apiBase} · ${imported.settings.apiModel}, chiffré dans le workspace.`,
      );
    } catch (e) {
      setBrainError(String(e));
    } finally {
      setCliBusy(false);
    }
  }

  async function saveBrainSettings(opts?: { clearKey?: boolean }) {
    setBrainBusy(true);
    setBrainError(null);
    setBrainStatus(null);
    try {
      const keyTrim = brainApiKey.trim();
      const coerced = coerceClaudeSettings({
        apiBase: brainApiBase.trim() || DEFAULT_BRAIN_SETTINGS.apiBase,
        apiModel: brainApiModel.trim() || DEFAULT_BRAIN_SETTINGS.apiModel,
        apiKey: opts?.clearKey ? null : keyTrim || null,
        force:
          !opts?.clearKey &&
          (looksLikeAnthropicKey(keyTrim) ||
            brainProvider === "claude" ||
            brainSettings.hasApiKey),
      });
      const input = {
        apiBase: coerced.apiBase,
        apiModel: coerced.apiModel,
        ttsEnabled: brainTts,
        apiKey: opts?.clearKey
          ? ""
          : keyTrim
            ? keyTrim
            : undefined,
      };
      setBrainApiBase(input.apiBase);
      setBrainApiModel(input.apiModel);
      if (isPreview || !isTauriRuntime()) {
        const next = {
          apiBase: input.apiBase,
          apiModel: input.apiModel,
          hasApiKey: opts?.clearKey
            ? false
            : Boolean(keyTrim) || brainSettings.hasApiKey,
          ttsEnabled: brainTts,
        };
        setBrainSettings(next);
        setBrainApiKey("");
        setBrainStatus(
          opts?.clearKey
            ? "Aperçu : clé API effacée (non persistée)."
            : "Aperçu : réglages Hector enregistrés (non persistés).",
        );
        return;
      }
      const saved = await api.setBrainSettings(input);
      setBrainSettings(saved);
      setBrainApiBase(saved.apiBase);
      setBrainApiModel(saved.apiModel);
      setBrainTts(saved.ttsEnabled);
      setBrainApiKey("");
      setBrainStatus(
        opts?.clearKey
          ? "Clé API Claude effacée. Mode local actif."
          : saved.hasApiKey
            ? "Hector enregistré — clé Claude chiffrée dans le workspace (jamais renvoyée à l’UI)."
            : "Hector enregistré — pas de clé : mode orientation locale.",
      );
    } catch (e) {
      setBrainError(String(e));
    } finally {
      setBrainBusy(false);
    }
  }

  async function saveAutonomy(level: AutonomyLevel) {
    setAutonomyBusy(true);
    setAutonomyError(null);
    setAutonomyStatus(null);
    try {
      if (isPreview || !isTauriRuntime()) {
        setAutonomy(level);
        setAutonomyStatus(`Aperçu : autonomie ${level} (non persistée).`);
        return;
      }
      const saved = await api.setAutonomyLevel(level);
      if (isAutonomyLevel(saved)) setAutonomy(saved);
      setAutonomyStatus(
        level === "L2"
          ? "L2 enregistré — seules les actions à faible risque et confiance haute s’appliquent seules."
          : `Autonomie ${level} enregistrée dans le workspace.`,
      );
    } catch (e) {
      setAutonomyError(String(e));
    } finally {
      setAutonomyBusy(false);
    }
  }

  useEffect(() => {
    void (async () => {
      if (isPreview || !isTauriRuntime()) {
        const p = previewEinvoiceProfile();
        setEiProfile(p);
        setEiPhase(p.obligationPhase);
        setEiReceiveFrom(p.obligationReceiveFrom ?? "");
        setEiEmitFrom(p.obligationEmitFrom ?? "");
        setEiVatNumber(p.vatNumber ?? "");
        setEiRoutingId(p.routingId ?? "");
        setPdpProvider(p.pdpProvider ?? "");
        setPdpApiBase(p.pdpApiBase ?? "");
        setPdpTechId(p.pdpTechId ?? "");
        setPdpConnectorMode(p.pdpConnectorMode || "local_stub");
        setPdpOutboxDir(p.pdpOutboxDir ?? "");
        setTvaEdiProfile({
          organizationId: 1,
          provider: "StubEDI (aperçu)",
          connectorMode: "local_stub",
          outboxDir: null,
          techId: "EDI-DEMO",
          partnerRef: null,
        });
        setTvaEdiProvider("StubEDI (aperçu)");
        setTvaEdiMode("local_stub");
        setTvaEdiOutbox("");
        setTvaEdiTechId("EDI-DEMO");
        setTvaEdiPartnerRef("");
        setDsnDepProfile({
          organizationId: 1,
          provider: "StubDSN (aperçu)",
          connectorMode: "local_stub",
          outboxDir: null,
          techId: "DSN-DEMO",
          partnerRef: null,
        });
        setDsnDepProvider("StubDSN (aperçu)");
        setDsnDepMode("local_stub");
        setDsnDepOutbox("");
        setDsnDepTechId("DSN-DEMO");
        setDsnDepPartnerRef("");
        applySequences(previewDocumentSequences(fy.label));
        return;
      }
      try {
        const p = await api.getEinvoiceProfile();
        setEiProfile(p);
        setEiPhase(p.obligationPhase);
        setEiReceiveFrom(p.obligationReceiveFrom ?? "");
        setEiEmitFrom(p.obligationEmitFrom ?? "");
        setEiVatNumber(p.vatNumber ?? "");
        setEiRoutingId(p.routingId ?? "");
        setPdpProvider(p.pdpProvider ?? "");
        setPdpApiBase(p.pdpApiBase ?? "");
        setPdpTechId(p.pdpTechId ?? "");
        setPdpConnectorMode(p.pdpConnectorMode || "local_stub");
        setPdpOutboxDir(p.pdpOutboxDir ?? "");
      } catch {
        /* profil optionnel */
      }
      try {
        const tp = await api.getTvaEdiProfile();
        setTvaEdiProfile(tp);
        setTvaEdiProvider(tp.provider ?? "");
        setTvaEdiMode(tp.connectorMode || "local_stub");
        setTvaEdiOutbox(tp.outboxDir ?? "");
        setTvaEdiTechId(tp.techId ?? "");
        setTvaEdiPartnerRef(tp.partnerRef ?? "");
      } catch {
        /* profil TVA EDI optionnel */
      }
      try {
        const dp = await api.getDsnDepositProfile();
        setDsnDepProfile(dp);
        setDsnDepProvider(dp.provider ?? "");
        setDsnDepMode(dp.connectorMode || "local_stub");
        setDsnDepOutbox(dp.outboxDir ?? "");
        setDsnDepTechId(dp.techId ?? "");
        setDsnDepPartnerRef(dp.partnerRef ?? "");
      } catch {
        /* profil DSN optionnel */
      }
      try {
        applySequences(await api.listDocumentSequences());
      } catch {
        /* compteurs optionnels tant que le workspace n’est pas prêt */
      }
    })();
  }, [isPreview, workspace.path, fy.label]);

  async function saveSequences() {
    setSeqError(null);
    setSeqStatus(null);
    const inputs: { kind: string; nextNum: number }[] = [];
    for (const row of sequences) {
      const parsed = parseNextNumInput(seqDrafts[row.kind] ?? "");
      if (parsed == null) {
        setSeqError(
          `Série ${row.kind} : indiquez un entier ≥ 1 (ex. 42 pour continuer après 41).`,
        );
        return;
      }
      if (parsed < row.minNextNum) {
        setSeqError(
          `Série ${row.kind} : le prochain numéro doit être ≥ ${row.minNextNum} pour éviter un doublon avec les documents déjà numérotés.`,
        );
        return;
      }
      inputs.push({ kind: row.kind, nextNum: parsed });
    }
    setBusy(true);
    try {
      if (isPreview || !isTauriRuntime()) {
        applySequences(
          sequences.map((row) => {
            const nextNum =
              inputs.find((i) => i.kind === row.kind)?.nextNum ?? row.nextNum;
            return {
              ...row,
              nextNum,
              preview: previewNumber(
                row.kind,
                row.fiscalYearLabel,
                currentPreviewMonth(),
                nextNum,
              ),
            };
          }),
        );
        setSeqStatus("Numérotation enregistrée (aperçu).");
        return;
      }
      applySequences(await api.setDocumentSequences(inputs));
      setSeqStatus(
        "Numérotation enregistrée. La prochaine émission utilisera ces compteurs.",
      );
    } catch (e) {
      setSeqError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function saveEinvoiceProfile() {
    setEiStatus(null);
    if (isPreview || !isTauriRuntime()) {
      setEiStatus("Profil e-facture mis à jour (aperçu).");
      setEiProfile((prev) =>
        prev
          ? {
              ...prev,
              obligationPhase: eiPhase,
              obligationReceiveFrom: eiReceiveFrom,
              obligationEmitFrom: eiEmitFrom,
              vatNumber: eiVatNumber,
              routingId: eiRoutingId,
              pdpProvider,
              pdpApiBase,
              pdpTechId,
              pdpConnectorMode,
              pdpOutboxDir: pdpOutboxDir.trim() || null,
            }
          : prev,
      );
      return;
    }
    setBusy(true);
    try {
      const p = await api.updateEinvoiceProfile({
        siret: (org.siret ?? siret).replace(/\s/g, "") || null,
        siren: org.siren,
        vatNumber: eiVatNumber.trim() || null,
        legalName: org.name,
        addressStructured: org.address,
        routingScheme: "SIRET",
        routingId: eiRoutingId.trim() || org.siret,
        obligationPhase: eiPhase,
        obligationReceiveFrom: eiReceiveFrom || null,
        obligationEmitFrom: eiEmitFrom || null,
        pdpProvider: pdpProvider.trim() || null,
        pdpApiBase: pdpApiBase.trim() || null,
        pdpTechId: pdpTechId.trim() || null,
        certificateRef: null,
        pdpConnectorMode,
        pdpOutboxDir: pdpOutboxDir.trim() || null,
      });
      setEiProfile(p);
      setEiStatus("Profil e-facture / connecteur PDP enregistré.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function saveTvaEdiProfile() {
    setTvaEdiStatus(null);
    if (isPreview || !isTauriRuntime()) {
      setTvaEdiStatus("Profil TVA EDI mis à jour (aperçu).");
      setTvaEdiProfile((prev) =>
        prev
          ? {
              ...prev,
              provider: tvaEdiProvider.trim() || null,
              connectorMode: tvaEdiMode,
              outboxDir: tvaEdiOutbox.trim() || null,
              techId: tvaEdiTechId.trim() || null,
              partnerRef: tvaEdiPartnerRef.trim() || null,
            }
          : prev,
      );
      return;
    }
    setBusy(true);
    try {
      const p = await api.updateTvaEdiProfile({
        provider: tvaEdiProvider.trim() || null,
        connectorMode: tvaEdiMode,
        outboxDir: tvaEdiOutbox.trim() || null,
        techId: tvaEdiTechId.trim() || null,
        partnerRef: tvaEdiPartnerRef.trim() || null,
      });
      setTvaEdiProfile(p);
      setTvaEdiStatus("Profil connecteur TVA EDI enregistré.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function saveDsnDepositProfile() {
    setDsnDepStatus(null);
    if (isPreview || !isTauriRuntime()) {
      setDsnDepStatus("Profil DSN dépôt mis à jour (aperçu).");
      setDsnDepProfile((prev) =>
        prev
          ? {
              ...prev,
              provider: dsnDepProvider.trim() || null,
              connectorMode: dsnDepMode,
              outboxDir: dsnDepOutbox.trim() || null,
              techId: dsnDepTechId.trim() || null,
              partnerRef: dsnDepPartnerRef.trim() || null,
            }
          : prev,
      );
      return;
    }
    setBusy(true);
    try {
      const p = await api.updateDsnDepositProfile({
        provider: dsnDepProvider.trim() || null,
        connectorMode: dsnDepMode,
        outboxDir: dsnDepOutbox.trim() || null,
        techId: dsnDepTechId.trim() || null,
        partnerRef: dsnDepPartnerRef.trim() || null,
      });
      setDsnDepProfile(p);
      setDsnDepStatus("Profil connecteur DSN dépôt enregistré.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const liveHint = useMemo(
    () =>
      validateForm({
        name,
        siren,
        siret,
        capital,
        displayName,
        label,
        startDate,
        endDate,
      }),
    [name, siren, siret, capital, displayName, label, startDate, endDate],
  );

  function startEdit() {
    setError(null);
    setStatus(null);
    setEditing(true);
  }

  function cancelEdit() {
    setEditing(false);
    setError(null);
    setStatus(null);
  }

  async function save() {
    setError(null);
    setStatus(null);
    const v = validateForm({
      name,
      siren,
      siret,
      capital,
      displayName,
      label,
      startDate,
      endDate,
    });
    if (v) {
      setError(v);
      return;
    }
    const payload = buildPayload({
      name,
      siren,
      siret,
      legalForm,
      vatRegime,
      address,
      email,
      iban,
      bic,
      capital,
      displayName,
      label,
      startDate,
      endDate,
      cfeEnabled,
      cvaeEnabled,
    });
    // Toujours persister la note permanente avec la fiche société :
    // le panneau « conditions de facturation » est hors du formulaire
    // d’édition, et un Enregistrer sans cet appel réinitialisait le textarea
    // depuis org.invoiceBillingNotes (valeur DB inchangée).
    const nextBillingNotes = billingNotes.trim() || null;
    setBusy(true);
    try {
      if (isPreview || !isTauriRuntime()) {
        const patched = workspaceWithBillingNotes(
          workspace,
          {
            name: payload.name,
            siren: payload.siren,
            siret: payload.siret ?? null,
            legalForm: payload.legalForm,
            vatRegime: payload.vatRegime,
            address: payload.address ?? null,
            email: payload.email ?? null,
            iban: payload.iban ?? null,
            bic: payload.bic ?? null,
            capitalCents: payload.capitalCents,
            cfeEnabled: !!payload.cfeEnabled,
            cvaeEnabled: !!payload.cvaeEnabled,
          },
          billingNotes,
        );
        onWorkspaceChange({
          ...patched,
          fiscalYear: fyOpen
            ? {
                ...fy,
                label: payload.fiscalYearLabel,
                startDate: payload.startDate,
                endDate: payload.endDate,
              }
            : fy,
          profile: { ...profile, displayName: payload.displayName },
        });
      } else {
        const info = await api.updateOrganization(payload);
        const organization = await api.setInvoiceBillingNotes(nextBillingNotes);
        onWorkspaceChange({ ...info, organization });
      }
      setBillingNotesStatus(null);
      setBillingNotesError(null);
      setEditing(false);
      setStatus("Paramètres enregistrés.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <PageChrome
      className="stack"
      header={
        <header className="page-head">
          <div>
            <h1>Ma SAS</h1>
            <p>
              Fiche société et exercice courant. Ces infos alimentent les
              exports, le pack de comptes et les rappels de déclaration.
            </p>
          </div>
          {!editing && (
            <button type="button" className="primary" onClick={startEdit}>
              Modifier les paramètres
            </button>
          )}
        </header>
      }
    >
      <div className="panel">
        <div className="help-callout">
          <strong>Pour débuter</strong>
          <p>
            Recopiez raison sociale, SIREN/SIRET, capital et adresse depuis
            votre <strong>Kbis</strong> (ou l’extrait INSEE). Survolez ou
            cliquez sur « ? » pour une explication simple de chaque champ.
          </p>
        </div>

        {status && <div className="ok-banner">{status}</div>}
        {error && <div className="error">{error}</div>}

        {!editing ? (
          <div className="meta-grid">
            <div className="meta-item">
              <span>
                Raison sociale <FieldHelp topic="raisonSociale" compact />
              </span>
              <strong>{org.name}</strong>
            </div>
            <div className="meta-item">
              <span>
                SIREN <FieldHelp topic="siren" compact />
              </span>
              <strong>{org.siren}</strong>
            </div>
            <div className="meta-item">
              <span>
                SIRET <FieldHelp topic="siret" compact />
              </span>
              <strong>{org.siret || "—"}</strong>
            </div>
            <div className="meta-item">
              <span>
                Forme <FieldHelp topic="formeJuridique" compact />
              </span>
              <strong>{org.legalForm}</strong>
            </div>
            <div className="meta-item">
              <span>
                Régime TVA <FieldHelp topic="regimeTva" compact />
              </span>
              <strong>{vatLabel(org.vatRegime)}</strong>
            </div>
            <div className="meta-item">
              <span>
                Capital <FieldHelp topic="capital" compact />
              </span>
              <strong>{formatEuros(org.capitalCents)}</strong>
            </div>
            <div className="meta-item" style={{ gridColumn: "1 / -1" }}>
              <span>
                Adresse du siège <FieldHelp topic="adresse" compact />
              </span>
              <strong style={{ whiteSpace: "pre-wrap" }}>
                {org.address || "—"}
              </strong>
            </div>
            <div className="meta-item">
              <span>E-mail société</span>
              <strong>{org.email || "—"}</strong>
            </div>
            <div className="meta-item">
              <span>IBAN</span>
              <strong style={{ fontSize: "0.85rem", wordBreak: "break-all" }}>
                {org.iban || "—"}
              </strong>
            </div>
            <div className="meta-item">
              <span>BIC</span>
              <strong>{org.bic || "—"}</strong>
            </div>
            <div className="meta-item">
              <span>CFE</span>
              <strong>{org.cfeEnabled ? "Activée" : "Off"}</strong>
            </div>
            <div className="meta-item">
              <span>CVAE</span>
              <strong>{org.cvaeEnabled ? "Activée" : "Off"}</strong>
            </div>
            <div className="meta-item">
              <span>
                Exercice <FieldHelp topic="exercice" compact />
              </span>
              <strong>
                {fy.label} ({fy.startDate} → {fy.endDate})
              </strong>
            </div>
            <div className="meta-item">
              <span>Statut exercice</span>
              <strong>{fy.status}</strong>
            </div>
            <div className="meta-item">
              <span>
                Profil local <FieldHelp topic="profilLocal" compact />
              </span>
              <strong>{profile.displayName}</strong>
            </div>
            <div className="meta-item">
              <span>Fichier</span>
              <strong style={{ fontSize: "0.85rem", wordBreak: "break-all" }}>
                {workspace.path}
              </strong>
            </div>
          </div>
        ) : (
          <form
            className="stack"
            onSubmit={(e) => {
              e.preventDefault();
              void save();
            }}
          >
            <section className="form-section">
              <h2>Société</h2>
              <div className="form-grid two">
                <label>
                  <LabelWithHelp topic="raisonSociale">
                    Raison sociale
                  </LabelWithHelp>
                  <input
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    autoComplete="organization"
                    required
                  />
                </label>
                <label>
                  <LabelWithHelp topic="formeJuridique">
                    Forme juridique
                  </LabelWithHelp>
                  <select
                    value={legalForm}
                    onChange={(e) => setLegalForm(e.target.value)}
                  >
                    {LEGAL_OPTIONS.map((o) => (
                      <option key={o.value} value={o.value}>
                        {o.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  <LabelWithHelp topic="siren">
                    SIREN (9 chiffres)
                  </LabelWithHelp>
                  <input
                    value={siren}
                    onChange={(e) => setSiren(e.target.value)}
                    inputMode="numeric"
                    placeholder="123456782"
                    required
                  />
                </label>
                <label>
                  <LabelWithHelp topic="siret">
                    SIRET (14 chiffres, optionnel)
                  </LabelWithHelp>
                  <input
                    value={siret}
                    onChange={(e) => setSiret(e.target.value)}
                    inputMode="numeric"
                    placeholder="12345678200002"
                  />
                </label>
                <label>
                  <LabelWithHelp topic="capital">
                    Capital social (€)
                  </LabelWithHelp>
                  <input
                    value={capital}
                    onChange={(e) => setCapital(e.target.value)}
                    inputMode="decimal"
                    placeholder="1000,00"
                  />
                </label>
                <label>
                  <LabelWithHelp topic="regimeTva">Régime de TVA</LabelWithHelp>
                  <select
                    value={vatRegime}
                    onChange={(e) => setVatRegime(e.target.value)}
                  >
                    {VAT_OPTIONS.map((o) => (
                      <option key={o.value} value={o.value}>
                        {o.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label style={{ gridColumn: "1 / -1" }}>
                  <LabelWithHelp topic="adresse">
                    Adresse du siège
                  </LabelWithHelp>
                  <textarea
                    value={address}
                    onChange={(e) => setAddress(e.target.value)}
                    rows={3}
                    placeholder={"12 rue des Lilas\n75011 Paris"}
                  />
                </label>
                <label>
                  E-mail société
                  <input
                    type="email"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    placeholder="contact@exemple.fr"
                    autoComplete="email"
                  />
                </label>
                <label>
                  BIC
                  <input
                    value={bic}
                    onChange={(e) => setBic(e.target.value)}
                    placeholder="QNTOFRP1XXX"
                    autoComplete="off"
                  />
                </label>
                <label style={{ gridColumn: "1 / -1" }}>
                  IBAN
                  <input
                    value={iban}
                    onChange={(e) => setIban(e.target.value)}
                    placeholder="FR76…"
                    autoComplete="off"
                  />
                </label>
                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={cfeEnabled}
                    onChange={(e) => setCfeEnabled(e.target.checked)}
                  />
                  <span>
                    Suivre la <strong>CFE</strong> (calendrier + dossier local)
                  </span>
                </label>
                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={cvaeEnabled}
                    onChange={(e) => setCvaeEnabled(e.target.checked)}
                  />
                  <span>
                    Suivre la <strong>CVAE</strong> (calendrier + dossier local)
                  </span>
                </label>
                <p className="hint" style={{ gridColumn: "1 / -1" }}>
                  CFE / CVAE : pas de calcul automatique — dossiers prêts pour
                  reporter l’avis et payer hors app (HITL).
                </p>
              </div>
            </section>

            <section className="form-section">
              <h2>Exercice courant</h2>
              {!fyOpen && (
                <p className="hint">
                  Exercice « {fy.status} » : les dates sont en lecture seule.
                  Relancez une clôture / un nouvel exercice pour changer la
                  période.
                </p>
              )}
              <div className="form-grid two">
                <label>
                  <LabelWithHelp topic="exercice">Libellé</LabelWithHelp>
                  <input
                    value={label}
                    onChange={(e) => setLabel(e.target.value)}
                    disabled={!fyOpen}
                    required
                  />
                </label>
                <label>
                  Statut
                  <input value={fy.status} disabled readOnly />
                </label>
                <label>
                  Date de début
                  <input
                    type="date"
                    value={startDate}
                    onChange={(e) => setStartDate(e.target.value)}
                    disabled={!fyOpen}
                    required
                  />
                </label>
                <label>
                  Date de fin
                  <input
                    type="date"
                    value={endDate}
                    onChange={(e) => setEndDate(e.target.value)}
                    disabled={!fyOpen}
                    required
                  />
                </label>
              </div>
              {fyOpen && (
                <p className="hint">
                  Modifier les dates ne réécrit pas les écritures déjà saisies :
                  vérifiez qu’elles restent dans la période.
                </p>
              )}
            </section>

            <section className="form-section">
              <h2>Profil local</h2>
              <div className="form-grid two">
                <label>
                  <LabelWithHelp topic="profilLocal">Nom affiché</LabelWithHelp>
                  <input
                    value={displayName}
                    onChange={(e) => setDisplayName(e.target.value)}
                    required
                  />
                </label>
                <label>
                  Fichier workspace
                  <input value={workspace.path} disabled readOnly />
                </label>
              </div>
            </section>

            {liveHint && <p className="welcome-live-hint hint">{liveHint}</p>}

            <div className="btn-row">
              <button
                type="submit"
                className="primary"
                disabled={busy || !!liveHint}
              >
                {busy ? "Enregistrement…" : "Enregistrer"}
              </button>
              <button
                type="button"
                className="ghost"
                disabled={busy}
                onClick={cancelEdit}
              >
                Annuler
              </button>
            </div>
          </form>
        )}
      </div>

      <div className="panel nested-panel" style={{ marginTop: "1.25rem" }}>
        <header className="panel-head">
          <div>
            <h2>Conditions de facturation (permanente)</h2>
            <p className="muted">
              Texte réutilisé par défaut sur chaque nouvelle facture. Enregistré
              avec « Enregistrer » de la fiche société ci-dessus, ou via le
              bouton dédié. Une note « une seule fois » sur une facture ne
              modifie pas ce modèle.
            </p>
          </div>
        </header>
        {billingNotesStatus && (
          <div className="ok-banner">{billingNotesStatus}</div>
        )}
        {billingNotesError && <div className="error">{billingNotesError}</div>}
        <label className="field">
          Note permanente
          <textarea
            rows={4}
            value={billingNotes}
            onChange={(e) => setBillingNotes(e.target.value)}
            placeholder="Ex. Paiement à 45 jours fin de mois…"
          />
        </label>
        <div className="btn-row" style={{ marginTop: "0.75rem" }}>
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => {
              void (async () => {
                setBillingNotesError(null);
                setBillingNotesStatus(null);
                setBusy(true);
                try {
                  const next = billingNotes.trim() || null;
                  if (isPreview || !isTauriRuntime()) {
                    onWorkspaceChange({
                      ...workspace,
                      organization: {
                        ...org,
                        invoiceBillingNotes: next,
                      },
                    });
                    setBillingNotesStatus(
                      "Note permanente enregistrée (aperçu).",
                    );
                    return;
                  }
                  const updated = await api.setInvoiceBillingNotes(next);
                  onWorkspaceChange({
                    ...workspace,
                    organization: updated,
                  });
                  setBillingNotesStatus("Note permanente enregistrée.");
                } catch (e) {
                  setBillingNotesError(String(e));
                } finally {
                  setBusy(false);
                }
              })();
            }}
          >
            Enregistrer la note permanente
          </button>
        </div>
      </div>

      <div className="panel nested-panel" style={{ marginTop: "1.25rem" }}>
        <FolderWatchPanel compact />
      </div>

      <div className="panel nested-panel" style={{ marginTop: "1.25rem" }}>
        <CompanionBridgePanel compact />
      </div>

      <div className="panel nested-panel" style={{ marginTop: "1.25rem" }}>
        <header className="panel-head">
          <div>
            <h2>
              Numérotation devis, commandes &amp; factures{" "}
              <FieldHelp topic="numerotationFactures" compact />
            </h2>
            <p className="muted">
              Format <code>FAAAA-MMNN</code> (factures) /{" "}
              <code>DAAAA-MMNN</code> (devis) / <code>CAAAA-MMNN</code>{" "}
              (commandes) : le mois vient de la date du document et est collé à
              la séquence sur 2 chiffres ; le compteur reprend chaque{" "}
              <strong>
                1<sup>er</sup> janvier
              </strong>
              . Indiquez le <strong>prochain numéro</strong> pour continuer une
              série déjà commencée hors SasCompta. Les numéros déjà émis ne
              changent pas.
            </p>
          </div>
        </header>

        <div className="help-callout">
          <strong>Comment faire ?</strong>
          <p>
            Regardez votre <em>dernière</em> facture de l’année. Si c’était{" "}
            <code>F2026-1041</code>, saisissez <strong>42</strong> dans «
            Factures ». En novembre, SasCompta attribuera{" "}
            <code>F2026-1142</code>, puis 43, 44… jusqu’au 31/12 ; le 1
            <sup>er</sup> janvier suivant, le compteur repart à 01. Les acomptes
            et avoirs partagent la série Factures (<code>F…</code>). Les devis (
            <code>D…</code>) et commandes (<code>C…</code>) ont chacun leur
            compteur annuel.
          </p>
        </div>

        {seqStatus && <div className="ok-banner">{seqStatus}</div>}
        {seqError && <div className="error">{seqError}</div>}

        {sequences.length === 0 ? (
          <p className="hint">Chargement des compteurs…</p>
        ) : (
          <div className="stack" style={{ gap: "0.75rem" }}>
            {sequences.map((row) => {
              const draft = seqDrafts[row.kind] ?? String(row.nextNum);
              const parsed = parseNextNumInput(draft);
              const livePreview =
                parsed != null
                  ? previewNumber(
                      row.kind,
                      row.fiscalYearLabel,
                      currentPreviewMonth(),
                      parsed,
                    )
                  : "—";
              const tooLow = parsed != null && parsed < row.minNextNum;
              return (
                <div
                  key={row.kind}
                  className="form-grid two"
                  style={{ alignItems: "end" }}
                >
                  <label>
                    <LabelWithHelp topic="prochainNumero">
                      {row.label} — prochain numéro
                    </LabelWithHelp>
                    <input
                      value={draft}
                      onChange={(e) =>
                        setSeqDrafts((prev) => ({
                          ...prev,
                          [row.kind]: e.target.value,
                        }))
                      }
                      inputMode="numeric"
                      placeholder={String(row.minNextNum)}
                      aria-invalid={tooLow || parsed == null}
                    />
                    <span className="hint">
                      Minimum autorisé : {row.minNextNum}
                      {row.minNextNum > 1
                        ? " (documents déjà numérotés dans ce fichier)"
                        : ""}
                    </span>
                  </label>
                  <div className="meta-item">
                    <span>Aperçu du prochain document</span>
                    <strong style={{ fontFamily: "ui-monospace, monospace" }}>
                      {livePreview}
                    </strong>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        <div className="btn-row" style={{ marginTop: "0.75rem" }}>
          <button
            type="button"
            className="primary"
            disabled={busy || sequences.length === 0}
            onClick={() => void saveSequences()}
          >
            Enregistrer la numérotation
          </button>
        </div>
      </div>

      <div className="panel nested-panel" style={{ marginTop: "1.25rem" }}>
        <header className="panel-head">
          <div>
            <h2>E-facture &amp; PDP (stub)</h2>
            <p className="muted">
              Profil d’obligation paramétrable + opérateur PDP technique. Aucun
              envoi réseau : la file « E-facture » simule les acks en local.
            </p>
          </div>
        </header>
        {eiStatus ? <p className="hint">{eiStatus}</p> : null}
        {eiProfile ? (
          <p className="muted small">
            Phase actuelle :{" "}
            <strong>{phaseLabel(eiProfile.obligationPhase)}</strong>
            {normalizeVat(org.vatRegime) === "franchise"
              ? " — franchise : privilégiez « franchise_receive »."
              : null}
          </p>
        ) : null}
        <div className="form-grid two">
          <label>
            Phase d’obligation
            <select
              value={eiPhase}
              onChange={(e) => setEiPhase(e.target.value)}
            >
              {OBLIGATION_PHASES.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            N° TVA intracommunautaire
            <input
              value={eiVatNumber}
              onChange={(e) => setEiVatNumber(e.target.value)}
              placeholder="FR…"
            />
          </label>
          <label>
            Réception à partir du
            <input
              type="date"
              value={eiReceiveFrom}
              onChange={(e) => setEiReceiveFrom(e.target.value)}
            />
          </label>
          <label>
            Émission à partir du
            <input
              type="date"
              value={eiEmitFrom}
              onChange={(e) => setEiEmitFrom(e.target.value)}
            />
          </label>
          <label>
            Identifiant de routage (SIRET)
            <input
              value={eiRoutingId}
              onChange={(e) => setEiRoutingId(e.target.value)}
            />
          </label>
          <label>
            Opérateur PDP
            <input
              value={pdpProvider}
              onChange={(e) => setPdpProvider(e.target.value)}
              placeholder="Nom commercial / partenaire"
            />
          </label>
          <label>
            Mode connecteur
            <select
              value={pdpConnectorMode}
              onChange={(e) => setPdpConnectorMode(e.target.value)}
            >
              <option value="local_stub">local_stub (ack simulé)</option>
              <option value="partner_outbox">
                partner_outbox (paquet fichier)
              </option>
            </select>
          </label>
          <label>
            Dossier outbox partenaire
            <input
              value={pdpOutboxDir}
              onChange={(e) => setPdpOutboxDir(e.target.value)}
              placeholder="/chemin/local/outbox"
              disabled={pdpConnectorMode !== "partner_outbox"}
            />
          </label>
          <label>
            URL API PDP (référence, non appelée)
            <input
              value={pdpApiBase}
              onChange={(e) => setPdpApiBase(e.target.value)}
              placeholder="https://…"
            />
          </label>
          <label>
            Identifiant technique PDP
            <input
              value={pdpTechId}
              onChange={(e) => setPdpTechId(e.target.value)}
            />
          </label>
        </div>
        <div className="btn-row" style={{ marginTop: "0.75rem" }}>
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void saveEinvoiceProfile()}
          >
            Enregistrer profil e-facture
          </button>
        </div>
      </div>

      <div className="panel" aria-label="Connecteur TVA EDI">
        <header className="page-head">
          <div>
            <h2>Connecteur TVA EDI</h2>
            <p className="muted">
              Phase D3 — dépôt CA3 via partenaire borné (
              {tvaEdiProfile?.connectorMode || "local_stub"}). Aucun HTTP vers
              impôts.gouv ; envoi = confirmation HITL depuis TVA &amp; tiers.
            </p>
          </div>
        </header>
        {tvaEdiStatus && <div className="ok-banner">{tvaEdiStatus}</div>}
        <div className="form-grid">
          <label>
            Opérateur / partenaire EDI
            <input
              value={tvaEdiProvider}
              onChange={(e) => setTvaEdiProvider(e.target.value)}
              placeholder="Nom commercial / partenaire"
            />
          </label>
          <label>
            Mode connecteur
            <select
              value={tvaEdiMode}
              onChange={(e) => setTvaEdiMode(e.target.value)}
            >
              <option value="local_stub">local_stub (ack simulé)</option>
              <option value="partner_outbox">
                partner_outbox (paquet JSON+CSV)
              </option>
            </select>
          </label>
          <label>
            Dossier outbox partenaire
            <input
              value={tvaEdiOutbox}
              onChange={(e) => setTvaEdiOutbox(e.target.value)}
              placeholder="/chemin/local/outbox-tva"
              disabled={tvaEdiMode !== "partner_outbox"}
            />
          </label>
          <label>
            Identifiant technique EDI
            <input
              value={tvaEdiTechId}
              onChange={(e) => setTvaEdiTechId(e.target.value)}
              placeholder="Réf. technique déclarant"
            />
          </label>
          <label>
            Référence partenaire
            <input
              value={tvaEdiPartnerRef}
              onChange={(e) => setTvaEdiPartnerRef(e.target.value)}
              placeholder="Optionnel"
            />
          </label>
        </div>
        <div className="btn-row" style={{ marginTop: "0.75rem" }}>
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void saveTvaEdiProfile()}
          >
            Enregistrer connecteur TVA EDI
          </button>
        </div>
      </div>

      <div className="panel" aria-label="Connecteur DSN dépôt">
        <header className="page-head">
          <div>
            <h2>Connecteur DSN / dépôt social</h2>
            <p className="muted">
              Phase D4 — dépôt depuis dossier social (
              {dsnDepProfile?.connectorMode || "local_stub"}). Aucun HTTP vers
              net-entreprises ; envoi = confirmation HITL depuis Paie.
            </p>
          </div>
        </header>
        {dsnDepStatus && <div className="ok-banner">{dsnDepStatus}</div>}
        <div className="form-grid">
          <label>
            Opérateur / partenaire dépôt
            <input
              value={dsnDepProvider}
              onChange={(e) => setDsnDepProvider(e.target.value)}
              placeholder="Nom commercial / partenaire"
            />
          </label>
          <label>
            Mode connecteur
            <select
              value={dsnDepMode}
              onChange={(e) => setDsnDepMode(e.target.value)}
            >
              <option value="local_stub">local_stub (ack simulé)</option>
              <option value="partner_outbox">
                partner_outbox (paquet JSON+CSV)
              </option>
            </select>
          </label>
          <label>
            Dossier outbox partenaire
            <input
              value={dsnDepOutbox}
              onChange={(e) => setDsnDepOutbox(e.target.value)}
              placeholder="/chemin/local/outbox-dsn"
              disabled={dsnDepMode !== "partner_outbox"}
            />
          </label>
          <label>
            Identifiant technique
            <input
              value={dsnDepTechId}
              onChange={(e) => setDsnDepTechId(e.target.value)}
              placeholder="Réf. technique déclarant"
            />
          </label>
          <label>
            Référence partenaire
            <input
              value={dsnDepPartnerRef}
              onChange={(e) => setDsnDepPartnerRef(e.target.value)}
              placeholder="Optionnel"
            />
          </label>
        </div>
        <div className="btn-row" style={{ marginTop: "0.75rem" }}>
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void saveDsnDepositProfile()}
          >
            Enregistrer connecteur DSN
          </button>
        </div>
      </div>

      <div className="panel" aria-label="Autonomie du comptable privé">
        <header className="page-head">
          <div>
            <h2>Autonomie (comptable privé)</h2>
            <p className="muted">
              L0–L2 uniquement (radio global). Défaut = Conseiller (L1). Aucun
              paiement automatique. L3/L4 ne sont pas un niveau radio — voir
              connecteurs HITL et délégation L4 opt-in ci-dessous.
            </p>
          </div>
        </header>
        {autonomyStatus && <div className="ok-banner">{autonomyStatus}</div>}
        {autonomyError && <div className="error">{autonomyError}</div>}
        <fieldset className="autonomy-fieldset" disabled={autonomyBusy}>
          <legend className="sr-only">Niveau d’autonomie</legend>
          {AUTONOMY_OPTIONS.map((opt) => (
            <label key={opt.level} className="autonomy-option">
              <input
                type="radio"
                name="autonomy"
                value={opt.level}
                checked={autonomy === opt.level}
                onChange={() => void saveAutonomy(opt.level)}
              />
              <span>
                <strong>
                  {opt.level} — {opt.label}
                </strong>
                <small>{opt.blurb}</small>
              </span>
            </label>
          ))}
        </fieldset>
      </div>

      <div className="panel" aria-label="Délégation L4 opt-in">
        <header className="page-head">
          <div>
            <h2>Délégation L4 (opt-in)</h2>
            <p className="muted">
              Phase F — délégation consciente CA3 / TVA via{" "}
              <code>partner_outbox</code> après un premier{" "}
              <code>partner_ack</code> HITL. Une fois armée, les CA3 préparés
              peuvent être renouvelés automatiquement (journal{" "}
              <code>l4_delegated_submit</code>). Pas d’autonomie marketing ; ack
              partenaire et paiements restent HITL.
            </p>
          </div>
          <button
            type="button"
            className="ghost"
            disabled={l4Busy}
            onClick={() => void refreshL4()}
          >
            Actualiser
          </button>
        </header>
        {l4Ok && <div className="ok-banner">{l4Ok}</div>}
        {l4Error && <div className="error">{l4Error}</div>}
        {l4Status && (
          <>
            <ul className="plain-list">
              <li>
                Cible : <strong>{l4Status.channel}/{l4Status.kind}</strong> (
                {l4Status.periodType})
              </li>
              <li>
                Connecteur :{" "}
                <strong>{l4Status.connectorMode ?? "—"}</strong>
              </li>
              <li>
                Éligible :{" "}
                <strong>{l4Status.eligible ? "oui" : "non"}</strong>
                {l4Status.validatingJournalId
                  ? ` · ack #${l4Status.validatingJournalId}`
                  : ""}
              </li>
              <li>
                Activée :{" "}
                <strong>{l4Status.enabled ? "oui" : "non"}</strong> · auto-send
                armé :{" "}
                <strong>{l4Status.autoSendArmed ? "oui (F2)" : "non"}</strong>
              </li>
            </ul>
            {!l4Status.eligible && l4Status.blockingReasons.length > 0 && (
              <div className="error" style={{ marginTop: "0.5rem" }}>
                <p style={{ marginTop: 0 }}>Bloqué :</p>
                <ul>
                  {l4Status.blockingReasons.map((r) => (
                    <li key={r}>{r}</li>
                  ))}
                </ul>
              </div>
            )}
            {l4Journal.length > 0 && (
              <p className="muted">
                Validations L4 (journal) :{" "}
                {l4Journal
                  .slice(0, 3)
                  .map((e) => `#${e.id} ${e.action}/${e.status}`)
                  .join(" · ")}
              </p>
            )}
            <div className="form-grid" style={{ marginTop: "0.75rem" }}>
              <label>
                Plafond net CA3 (€)
                <input
                  value={l4MaxNet}
                  onChange={(e) => setL4MaxNet(e.target.value)}
                  placeholder="ex. 5000"
                  inputMode="decimal"
                />
              </label>
              <label>
                Plafond |Δ net| vs période préc. (€)
                <input
                  value={l4MaxDelta}
                  onChange={(e) => setL4MaxDelta(e.target.value)}
                  placeholder="ex. 500"
                  inputMode="decimal"
                />
              </label>
            </div>
            <label className="check-row">
              <input
                type="checkbox"
                checked={l4BlockTiers}
                onChange={(e) => setL4BlockTiers(e.target.checked)}
              />
              Bloquer nouveau tiers (préparatif — L4 ne crée pas de tiers
              aujourd’hui)
            </label>
            <label className="check-row">
              <input
                type="checkbox"
                checked={l4Hitl}
                onChange={(e) => setL4Hitl(e.target.checked)}
                disabled={!l4Status.eligible || l4Status.enabled}
              />
              Je confirme l’opt-in L4 (HITL)
            </label>
            <div className="btn-row">
              <button
                type="button"
                className="primary"
                disabled={
                  l4Busy ||
                  !l4Status.eligible ||
                  l4Status.enabled ||
                  !l4Hitl
                }
                onClick={() => {
                  void (async () => {
                    setL4Busy(true);
                    setL4Error(null);
                    setL4Ok(null);
                    try {
                      const maxNet = l4MaxNet.trim()
                        ? parseEurosToCents(l4MaxNet)
                        : null;
                      const maxDelta = l4MaxDelta.trim()
                        ? parseEurosToCents(l4MaxDelta)
                        : null;
                      if (isPreview || !isTauriRuntime()) {
                        setL4Ok("Aperçu : délégation L4 serait activée.");
                        return;
                      }
                      await api.enableL4Delegation({
                        channel: "tva",
                        kind: "ca3",
                        hitlConfirmed: true,
                        maxNetCents: maxNet,
                        maxDeltaCents: maxDelta,
                        blockNewTiers: l4BlockTiers,
                        notes: "Opt-in Ma SAS",
                      });
                      setL4Hitl(false);
                      setL4Ok(
                        "Délégation L4 activée (tva/ca3) — politiques + auto CA3 armés.",
                      );
                      await refreshL4();
                    } catch (e) {
                      setL4Error(String(e));
                    } finally {
                      setL4Busy(false);
                    }
                  })();
                }}
              >
                Activer délégation L4
              </button>
              <button
                type="button"
                className="ghost"
                disabled={l4Busy || !l4Status.enabled}
                onClick={() => {
                  void (async () => {
                    setL4Busy(true);
                    setL4Error(null);
                    setL4Ok(null);
                    try {
                      if (isPreview || !isTauriRuntime()) {
                        setL4Ok("Aperçu : délégation désactivée.");
                        return;
                      }
                      await api.disableL4Delegation("tva", "ca3");
                      setL4Ok("Délégation L4 désactivée.");
                      await refreshL4();
                    } catch (e) {
                      setL4Error(String(e));
                    } finally {
                      setL4Busy(false);
                    }
                  })();
                }}
              >
                Désactiver
              </button>
            </div>
            {l4Status.enabled && (
              <>
                <label className="check-row">
                  <input
                    type="checkbox"
                    checked={l4PolicyHitl}
                    onChange={(e) => setL4PolicyHitl(e.target.checked)}
                  />
                  Confirmer la mise à jour des politiques (HITL)
                </label>
                <button
                  type="button"
                  className="ghost"
                  disabled={l4Busy || !l4PolicyHitl}
                  onClick={() => {
                    void (async () => {
                      setL4Busy(true);
                      setL4Error(null);
                      setL4Ok(null);
                      try {
                        const maxNet = l4MaxNet.trim()
                          ? parseEurosToCents(l4MaxNet)
                          : null;
                        const maxDelta = l4MaxDelta.trim()
                          ? parseEurosToCents(l4MaxDelta)
                          : null;
                        if (isPreview || !isTauriRuntime()) {
                          setL4Ok("Aperçu : politiques L4 enregistrées.");
                          return;
                        }
                        await api.updateL4Policies({
                          channel: "tva",
                          kind: "ca3",
                          hitlConfirmed: true,
                          maxNetCents: maxNet,
                          maxDeltaCents: maxDelta,
                          blockNewTiers: l4BlockTiers,
                        });
                        setL4PolicyHitl(false);
                        setL4Ok("Politiques L4 enregistrées.");
                        await refreshL4();
                      } catch (e) {
                        setL4Error(String(e));
                      } finally {
                        setL4Busy(false);
                      }
                    })();
                  }}
                >
                  Enregistrer politiques
                </button>
              </>
            )}
          </>
        )}
      </div>

      <div
        id="hector-llm"
        className="panel"
        aria-label="Hector — LLM Claude"
      >
        <header className="page-head">
          <div>
            <h2>Hector (chat + vocal)</h2>
            <p className="muted">
              Dialogue ouvert : réponses fines, actions UI (navigation,
              dossiers, imports), wake word « bonjour Hector », TTS voix
              homme.{" "}
              <strong>Connecter Claude</strong> ouvre la fenêtre OAuth (
              <code>ant auth login</code>) — le navigateur Anthropic doit
              s’afficher. Ensuite <strong>Détecter</strong> bascule base URL +
              modèle hors OpenAI / gpt-mini ; <strong>Importer</strong> écrit
              le credential chiffré (HITL). Clé <code>sk-ant-…</code> (API ou
              OAuth) → Messages API Anthropic (
              <code>x-api-key</code> ou Bearer + beta OAuth), jamais
              chat/completions OpenAI. Sans clé : mode local inbox — jamais
              d’écriture / paiement / envoi auto.
            </p>
          </div>
        </header>
        {brainStatus && <div className="ok-banner">{brainStatus}</div>}
        {brainError && <div className="error">{brainError}</div>}
        <div className="cli-import-box" style={{ marginBottom: "0.85rem" }}>
          <p className="muted" style={{ marginTop: 0 }}>
            Connexion Claude —{" "}
            <strong>Connecter Claude</strong> lance{" "}
            <code>ant auth login</code> (natif ou WSL, chemins connus + PATH
            utilisateur) pour ouvrir la fenêtre navigateur OAuth. Puis{" "}
            <strong>Détecter</strong> / <strong>Importer</strong> lit{" "}
            <code>%APPDATA%\Anthropic</code>,{" "}
            <code>%USERPROFILE%\.config\anthropic</code> et WSL (
            <code>~/.config/anthropic</code>, y compris <code>\\wsl$</code>).
            Token OAuth → Bearer +{" "}
            <code>anthropic-beta: oauth-2025-04-20</code>. Sans CLI : console
            clés → coller <code>sk-ant-api…</code> ci-dessous → Enregistrer
            Hector.
          </p>
          <div className="btn-row">
            <button
              type="button"
              className="primary"
              disabled={brainBusy || cliBusy}
              onClick={() => void startCliLogin()}
              title="Ouvre la fenêtre de connexion Anthropic (ant auth login) ou la console clés API"
            >
              Connecter Claude
            </button>
            <button
              type="button"
              className="ghost"
              disabled={brainBusy || cliBusy}
              onClick={() => void detectCliCredentials()}
            >
              Détecter CLI Anthropic
            </button>
            <button
              type="button"
              className="ghost"
              disabled={
                brainBusy || cliBusy || !cliDetect?.found || isPreview
              }
              onClick={() => void importCliCredentials()}
              title={
                cliDetect?.found
                  ? `Importer ${cliDetect.hint ?? ""} depuis ${cliDetect.sourceLabel ?? "CLI"}`
                  : "Lancez d’abord « Détecter CLI Anthropic »"
              }
            >
              Importer dans le vault…
            </button>
          </div>
          {cliDetect && (
            <p className="muted" style={{ marginBottom: 0 }}>
              {cliDetect.found ? (
                <>
                  Trouvé : {cliDetect.sourceLabel} —{" "}
                  <code>{cliDetect.hint}</code>
                  {cliDetect.authKind === "oauth"
                    ? " (token OAuth → Bearer)"
                    : " (clé API)"}
                </>
              ) : (
                <>
                  {cliDetect.cliAntPresent || cliDetect.cliClaudePresent ? (
                    <>
                      CLI présente, credential manquant — Connecter Claude puis
                      Détecter, ou clé manuelle ci-dessous.
                    </>
                  ) : (
                    <>
                      Pas de CLI / credential importable pour ce process GUI —
                      utilisez le champ <strong>Clé API Claude</strong> ci-dessous
                      (sk-ant-api…) puis <strong>Enregistrer Hector</strong>.
                    </>
                  )}{" "}
                  <span className="muted">{cliDetect.message}</span>
                </>
              )}
            </p>
          )}
        </div>
        <div className="form-grid">
          <label>
            Fournisseur LLM
            <select
              value={brainProvider}
              disabled={brainBusy || cliBusy}
              onChange={(e) => {
                const v = e.target.value === "openai" ? "openai" : "claude";
                applyProviderToForm(v);
              }}
              aria-label="Fournisseur LLM Hector"
            >
              <option value="claude">Claude (Anthropic Messages API)</option>
              <option value="openai">OpenAI-compatible (chat/completions)</option>
            </select>
            <span className="muted" style={{ display: "block", marginTop: 4 }}>
              {brainProvider === "claude"
                ? `Actif : ${brainApiBase} · ${brainApiModel}`
                : `Actif : ${brainApiBase} · ${brainApiModel} — pas Claude`}
            </span>
          </label>
          <label>
            Clé API Claude (Anthropic){" "}
            {brainSettings.hasApiKey ? (
              <span className="muted">— configurée (masquée)</span>
            ) : (
              <span className="muted">
                (non configurée — chemin le plus fiable si CLI absente)
              </span>
            )}
            <input
              id="hector-claude-api-key"
              type="password"
              autoComplete="off"
              value={brainApiKey}
              onChange={(e) => {
                const v = e.target.value;
                setBrainApiKey(v);
                if (looksLikeAnthropicKey(v)) {
                  const next = applyClaudeProviderDefaults({
                    apiBase: brainApiBase,
                    apiModel: brainApiModel,
                  });
                  setBrainApiBase(next.apiBase);
                  setBrainApiModel(next.apiModel);
                }
              }}
              placeholder={
                brainSettings.hasApiKey
                  ? "•••••••• (inchangée — laisser vide pour conserver)"
                  : "sk-ant-api… (console Anthropic si pas de CLI)"
              }
              disabled={brainBusy || cliBusy}
            />
          </label>
          <label>
            Base URL API
            <input
              value={brainApiBase}
              onChange={(e) => setBrainApiBase(e.target.value)}
              placeholder="https://api.anthropic.com/v1"
              disabled={brainBusy}
            />
          </label>
          <label>
            Modèle
            <input
              value={brainApiModel}
              onChange={(e) => setBrainApiModel(e.target.value)}
              placeholder="claude-sonnet-5-5"
              disabled={brainBusy}
            />
          </label>
          <label className="brain-tts-toggle">
            <input
              type="checkbox"
              checked={brainTts}
              disabled={brainBusy}
              onChange={(e) => setBrainTts(e.target.checked)}
            />
            Lecture vocale des réponses (TTS voix homme) par défaut dans Hector
          </label>
        </div>
        <div className="btn-row" style={{ marginTop: "0.75rem" }}>
          <button
            type="button"
            className="primary"
            disabled={brainBusy}
            onClick={() => void saveBrainSettings()}
          >
            Enregistrer Hector
          </button>
          {brainSettings.hasApiKey && (
            <button
              type="button"
              className="ghost"
              disabled={brainBusy}
              onClick={() => void saveBrainSettings({ clearKey: true })}
            >
              Effacer la clé
            </button>
          )}
        </div>
      </div>

      <DeadlineReminders workspace={workspace} />
    </PageChrome>
  );
}

function normalizeVat(raw: string): string {
  const r = raw.toLowerCase();
  if (r.includes("franchise")) return "franchise";
  if (r.includes("trimest")) return "reel_trimestriel";
  if (
    r.includes("mensuel") ||
    r.includes("reel_mensuel") ||
    r.includes("réel")
  ) {
    return "reel_mensuel";
  }
  // legacy "réel normal" → mensuel
  return "reel_mensuel";
}

function vatLabel(raw: string): string {
  const v = normalizeVat(raw);
  return VAT_OPTIONS.find((o) => o.value === v)?.label ?? raw;
}
