/** Helpers UI Hector (comptable privé) — chat, contexte, speech, wake word. */

import type { NavId } from "./types";
import type { LedgerHealth, Proposal } from "./proposals";

export interface BrainMessage {
  id: number;
  role: "user" | "assistant" | "system" | string;
  content: string;
  mode: "text" | "voice" | string;
  meta: Record<string, unknown>;
  createdAt: string;
}

export interface BrainSettings {
  apiBase: string;
  apiModel: string;
  hasApiKey: boolean;
  ttsEnabled: boolean;
}

export interface BrainSettingsInput {
  apiBase?: string | null;
  apiModel?: string | null;
  /** `""` efface la clé ; `undefined` ne change pas. */
  apiKey?: string | null;
  ttsEnabled?: boolean | null;
}

/** Détection locale CLI Anthropic (`ant`) / Claude Code — jamais de secret en clair. */
export interface AnthropicCliDetectResult {
  found: boolean;
  source: string | null;
  sourceLabel: string | null;
  /** `api_key` | `oauth` */
  authKind: string | null;
  /** Masque type `sk-ant-…abcd`. */
  hint: string | null;
  cliAntPresent: boolean;
  cliClaudePresent: boolean;
  message: string;
}

export interface AnthropicCliImportResult {
  settings: BrainSettings;
  sourceLabel: string;
  authKind: string;
  hint: string;
}

/** Lancement `ant auth login` / fallback console clés. */
export interface AnthropicCliLoginLaunchResult {
  /** `ant_auth_login` | `console_keys` | `none` */
  method: string;
  launched: boolean;
  cliAntPresent: boolean;
  usedWsl: boolean;
  openUrl: string | null;
  message: string;
}

export const ANTHROPIC_CONSOLE_KEYS_URL =
  "https://console.anthropic.com/settings/keys";

/** Flag : Ma SAS doit scroller jusqu’au panneau Hector (nav depuis Hector). */
let pendingHectorSettingsFocus = false;

export function requestHectorSettingsFocus(): void {
  pendingHectorSettingsFocus = true;
  if (typeof sessionStorage !== "undefined") {
    try {
      sessionStorage.setItem("sascompta:focus-hector", "1");
    } catch {
      /* private mode / tests */
    }
  }
}

export function consumeHectorSettingsFocus(): boolean {
  let fromStore = false;
  if (typeof sessionStorage !== "undefined") {
    try {
      fromStore = sessionStorage.getItem("sascompta:focus-hector") === "1";
      if (fromStore) sessionStorage.removeItem("sascompta:focus-hector");
    } catch {
      /* ignore */
    }
  }
  const pending = pendingHectorSettingsFocus || fromStore;
  pendingHectorSettingsFocus = false;
  return pending;
}

export interface BrainWorkspaceContext {
  organizationName: string;
  siren: string;
  fiscalYearLabel: string;
  autonomyLevel: string;
  openProposalCount: number;
  summary: string;
  health: LedgerHealth;
}

/** Action UI / préparation renvoyée par send_brain_message. */
export interface BrainUiAction {
  type:
    | "navigate"
    | "recheckImports"
    | "prepareDossier"
    | "startFolderWatch"
    | "stopFolderWatch"
    | string;
  nav?: string | null;
  dossierKind?: string | null;
  label?: string | null;
  done?: boolean;
}

export interface BrainChatResult {
  userMessage: BrainMessage;
  assistantMessage: BrainMessage;
  degraded: boolean;
  context: BrainWorkspaceContext;
  createdProposals: Proposal[];
  settings: BrainSettings;
  uiActions?: BrainUiAction[];
}

export const DEFAULT_BRAIN_SETTINGS: BrainSettings = {
  apiBase: "https://api.anthropic.com/v1",
  apiModel: "claude-sonnet-5-5",
  hasApiKey: false,
  ttsEnabled: false,
};

/** Fournisseur LLM affiché dans Ma SAS / Hector. */
export type BrainLlmProvider = "claude" | "openai";

export const OPENAI_COMPAT_DEFAULTS = {
  apiBase: "https://api.openai.com/v1",
  apiModel: "gpt-4o-mini",
} as const;

export function isAnthropicBase(base: string | null | undefined): boolean {
  const b = (base ?? "").trim().toLowerCase();
  return b.includes("anthropic.com") || b.includes("api.anthropic");
}

export function isOpenAiLeftoverBase(base: string | null | undefined): boolean {
  const b = (base ?? "").trim().toLowerCase();
  return (
    !b ||
    b.includes("openai.com") ||
    b.includes("api.openai") ||
    b.includes("chatgpt.com") ||
    b.includes("openai.azure.com")
  );
}

export function isClaudeModel(model: string | null | undefined): boolean {
  return (model ?? "").trim().toLowerCase().startsWith("claude-");
}

export function isOpenAiLeftoverModel(model: string | null | undefined): boolean {
  const m = (model ?? "").trim().toLowerCase();
  return (
    !m ||
    m.startsWith("gpt-") ||
    m.includes("chatgpt") ||
    m.startsWith("o1") ||
    m.startsWith("o3") ||
    m.startsWith("o4") ||
    m.startsWith("text-davinci")
  );
}

export function looksLikeAnthropicKey(key: string | null | undefined): boolean {
  const t = (key ?? "").trim();
  return t.startsWith("sk-ant-");
}

/** Provider déduit de la base URL (Claude si Anthropic, sinon OpenAI-compatible). */
export function brainProviderFromBase(
  base: string | null | undefined,
): BrainLlmProvider {
  return isAnthropicBase(base) ? "claude" : "openai";
}

/**
 * Applique les défauts Claude (Messages API + modèle claude-*).
 * À appeler après détection CLI, import, collage `sk-ant-…`, ou choix « Claude ».
 */
export function applyClaudeProviderDefaults(current: {
  apiBase: string;
  apiModel: string;
}): { apiBase: string; apiModel: string } {
  return {
    apiBase: DEFAULT_BRAIN_SETTINGS.apiBase,
    apiModel: isClaudeModel(current.apiModel) && !isOpenAiLeftoverModel(current.apiModel)
      ? current.apiModel.trim()
      : DEFAULT_BRAIN_SETTINGS.apiModel,
  };
}

/** Purge leftovers OpenAI si la config doit être Claude. */
export function coerceClaudeSettings(input: {
  apiBase: string;
  apiModel: string;
  apiKey?: string | null;
  force?: boolean;
}): { apiBase: string; apiModel: string } {
  const force =
    input.force ||
    looksLikeAnthropicKey(input.apiKey) ||
    isAnthropicBase(input.apiBase);
  if (!force) {
    return { apiBase: input.apiBase, apiModel: input.apiModel };
  }
  return applyClaudeProviderDefaults({
    apiBase: input.apiBase,
    apiModel: input.apiModel,
  });
}

/** Extrait le message brut d’une erreur Tauri / Error / string. */
export function rawErrorText(err: unknown): string {
  if (err == null) return "";
  if (typeof err === "string") return err.trim();
  if (err instanceof Error) return (err.message || String(err)).trim();
  if (typeof err === "object" && "message" in err) {
    const m = (err as { message?: unknown }).message;
    if (typeof m === "string" && m.trim()) return m.trim();
  }
  return String(err).trim();
}

/**
 * Mappe les erreurs Claude / détection / chat vers un message FR actionnable.
 * (Même esprit que `formatUpdaterCheckError`.)
 */
export function formatClaudeUxError(err: unknown): string {
  const raw = rawErrorText(err)
    .replace(/^Error:\s*/i, "")
    .replace(/^invoke\s+[^:]+:\s*/i, "")
    .trim();
  if (!raw) {
    return "Erreur Claude inconnue. Ouvrez Ma SAS → Hector pour vérifier la connexion.";
  }
  // Déjà formaté (ré-entrant).
  if (
    raw.startsWith("Claude a refusé") ||
    raw.startsWith("Authentification Claude") ||
    raw.startsWith("Accès Claude refusé") ||
    raw.startsWith("Claude : trop de requêtes") ||
    raw.startsWith("Réseau indisponible pour joindre api.anthropic.com") ||
    raw.startsWith("Connexion Claude :")
  ) {
    return raw;
  }

  const nested = raw.match(
    /Le fournisseur LLM a échoué\s*:\s*([\s\S]+)$/i,
  );
  const focus = (nested?.[1] ?? raw).trim();
  const lower = focus.toLowerCase();

  if (
    /status code 400/.test(lower) ||
    /claude http 400/.test(lower) ||
    /\bhttp 400\b/.test(lower)
  ) {
    return (
      "Claude a refusé la requête (HTTP 400). Souvent : modèle / paramètres incompatibles, " +
      "ou token OAuth incomplet. Ma SAS → Hector : Connecter Claude → Détecter → Importer " +
      "(ou collez une clé sk-ant-api… puis Enregistrer Hector), puis réessayez le chat."
    );
  }
  if (
    /status code 401/.test(lower) ||
    /claude http 401/.test(lower) ||
    /\bhttp 401\b/.test(lower) ||
    /unauthorized/.test(lower) ||
    /invalid.?api.?key/.test(lower) ||
    /authentication/.test(lower)
  ) {
    return (
      "Authentification Claude refusée (401). Token expiré ou clé invalide. " +
      "Ma SAS → Hector : Connecter Claude (ou nouvelle clé sk-ant-api…) → Détecter → Importer / Enregistrer."
    );
  }
  if (
    /status code 403/.test(lower) ||
    /claude http 403/.test(lower) ||
    /\bhttp 403\b/.test(lower) ||
    /forbidden/.test(lower)
  ) {
    return (
      "Accès Claude refusé (403). Vérifiez les droits de la clé sur Messages API, " +
      "ou reconnectez via Ma SAS → Hector."
    );
  }
  if (
    /status code 429/.test(lower) ||
    /claude http 429/.test(lower) ||
    /\bhttp 429\b/.test(lower) ||
    /rate.?limit/.test(lower)
  ) {
    return "Claude : trop de requêtes (429). Attendez quelques secondes puis réessayez.";
  }
  if (
    /error sending request/.test(lower) ||
    /error trying to connect/.test(lower) ||
    /timed out/.test(lower) ||
    /timeout/.test(lower) ||
    /\bdns\b/.test(lower) ||
    /network/.test(lower) ||
    /connection/.test(lower) ||
    /fetch failed/.test(lower)
  ) {
    return (
      "Réseau indisponible pour joindre api.anthropic.com. " +
      "Vérifiez Internet / pare-feu, puis réessayez."
    );
  }
  if (/appel claude échoué/.test(lower) || /claude http \d+/.test(lower)) {
    return `Connexion Claude : ${focus}. Si besoin : Ma SAS → Hector pour reconnecter.`;
  }
  return focus;
}

/** Détection LLM échoué embarquée dans une réponse dégradée Hector. */
export function extractLlmFailureFromReply(
  content: string | null | undefined,
): string | null {
  const m = (content ?? "").match(
    /\(Le fournisseur LLM a échoué\s*:\s*([\s\S]+?)\)\s*$/i,
  );
  return m?.[1]?.trim() || null;
}

/** Retire le suffixe « (Le fournisseur LLM a échoué : …) » pour l’affichage. */
export function stripLlmFailureSuffix(
  content: string | null | undefined,
): string {
  return (content ?? "")
    .replace(/\n*\(Le fournisseur LLM a échoué\s*:\s*[\s\S]+?\)\s*$/i, "")
    .trim();
}

/**
 * Message court FR pour un résultat « Détecter » sans credential.
 * Les détails techniques restent dans `result.message` (zone secondaire).
 */
export function formatClaudeDetectGuidance(
  result: Pick<
    AnthropicCliDetectResult,
    "found" | "cliAntPresent" | "cliClaudePresent" | "message"
  >,
): string {
  if (result.found) {
    return result.message;
  }
  if (result.cliAntPresent) {
    return (
      "CLI `ant` trouvée, mais aucun credential à importer. " +
      "Étape suivante : Connecter Claude (fenêtre OAuth), terminer dans le navigateur, " +
      "puis Détecter → Importer — ou collez une clé sk-ant-api… ci-dessous."
    );
  }
  if (result.cliClaudePresent) {
    return (
      "Claude Code trouvé, mais aucun credential à importer. " +
      "Connectez-vous (`claude` → /login) ou collez une clé sk-ant-api… ci-dessous, " +
      "puis Enregistrer Hector."
    );
  }
  return (
    "Aucune CLI / credential Claude détecté pour ce process. " +
    "Chemin le plus simple : créez une clé sur console.anthropic.com, " +
    "collez sk-ant-api… ci-dessous, Fournisseur = Claude, Enregistrer Hector. " +
    "Sinon installez `ant`, Connecter Claude, puis Détecter → Importer."
  );
}

/** Silence après la dernière activité vocale avant d’envoyer (anti barge-in). */
export const VOICE_END_SILENCE_MS = 1600;

export const HECTOR_WAKE_EVENT = "hector:wake";
export const HECTOR_COMMAND_LISTEN_START = "hector:command-listen-start";
export const HECTOR_COMMAND_LISTEN_END = "hector:command-listen-end";

export type HectorWakeDetail = { remainder: string };

export function previewBrainMessages(): BrainMessage[] {
  const now = new Date().toISOString();
  return [
    {
      id: 1,
      role: "assistant",
      content:
        "Bonjour — je suis Hector, votre comptable privé. Posez-moi une question sur la TVA, une facture, l’inbox ou la clôture, ou demandez-moi d’ouvrir un écran / préparer un dossier. Dites « bonjour Hector » à tout moment pour m’appeler. Sans clé API Claude (Ma SAS → Hector), je reste en orientation locale, sans inventer de soldes, et je ne poste jamais seul au ledger.",
      mode: "text",
      meta: { degraded: true },
      createdAt: now,
    },
  ];
}

export function previewBrainContext(): BrainWorkspaceContext {
  return {
    organizationName: "Atelier Lumière SAS",
    siren: "123456782",
    fiscalYearLabel: "2026",
    autonomyLevel: "L1",
    openProposalCount: 2,
    summary:
      "Aperçu navigateur — 2 propositions ouvertes (import ACH fournisseur + TVA). Factures clients (VTE) séparées des imports fournisseurs (ACH). Aucun solde inventé.",
    health: {
      draftCount: 1,
      postedCount: 12,
      pendingImports: 1,
      bilanEcartCents: 0,
      ok: true,
    },
  };
}

const NAV_IDS: NavId[] = [
  "accueil",
  "guide",
  "cerveau",
  "ma-sas",
  "plan",
  "journaux",
  "ecritures",
  "import-docs",
  "banque",
  "grand-livre",
  "tva",
  "immos",
  "etats",
  "cloture",
  "devis",
  "commandes",
  "factures",
  "relances",
  "einvoice",
  "salaries",
  "conges",
  "paie",
];

export function isBrainNavId(value: string | null | undefined): value is NavId {
  return !!value && (NAV_IDS as string[]).includes(value);
}

/** Normalise un transcript FR pour matching wake / intents. */
export function normalizeSpeechText(text: string): string {
  return text
    .toLowerCase()
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[^a-z0-9\s']/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * Wake word « bonjour Hector » (aussi salut/hey Hector).
 * Retourne le reste de la phrase après le hotword, s’il y en a un.
 */
export function matchHectorWakeWord(transcript: string): {
  matched: boolean;
  remainder: string;
} {
  const norm = normalizeSpeechText(transcript);
  if (!norm) return { matched: false, remainder: "" };

  const wakeAtStart =
    /^(?:euh\s+|ben\s+|bon\s+)?(?:bonjour|salut|hey|allo|allô)\s+hector\b/;
  const mStart = norm.match(wakeAtStart);
  if (mStart) {
    return {
      matched: true,
      remainder: norm.slice(mStart[0].length).trim(),
    };
  }

  const embedded = norm.match(
    /\b(?:bonjour|salut|hey|allo|allô)\s+hector\b(.*)$/,
  );
  if (embedded) {
    return { matched: true, remainder: (embedded[1] ?? "").trim() };
  }

  // « Hector, … » direct (moins prioritaire)
  const hectorOnly = norm.match(/^hector\b[,:]?\s*(.*)$/);
  if (hectorOnly && (hectorOnly[1] ?? "").length > 0) {
    return { matched: true, remainder: (hectorOnly[1] ?? "").trim() };
  }

  return { matched: false, remainder: "" };
}

/**
 * Fin de conversation libre (« terminé », variantes courtes).
 * Évite les faux positifs du type « j’ai terminé la facture ».
 */
export function matchHectorEndPhrase(transcript: string): boolean {
  // Apostrophes → espaces puis compactage (« c'est » → « c est »).
  const norm = normalizeSpeechText(transcript)
    .replace(/'/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (!norm) return false;

  const endPatterns: RegExp[] = [
    /^(?:euh\s+|bon\s+|ben\s+)?(?:ok\s+|daccord\s+|d accord\s+)?(?:cest|c est)\s+(?:termine|fini)(?:\s+hector)?$/,
    /^(?:euh\s+|bon\s+|ben\s+)?(?:termine|fini)(?:\s+(?:hector|la conversation|pour (?:aujourd hui|maintenant)))?$/,
    /^(?:au revoir)(?:\s+hector)?$/,
    /^(?:stop|arrete|arrete toi|stoppe)(?:\s+(?:hector|la conversation|s il te plait|svp|tout))?$/,
    /^(?:fin(?:\s+de\s+(?:la\s+)?conversation)?)$/,
    /^(?:on\s+(?:arrete|s arrete|sen va|en reste la))(?:\s+hector)?$/,
    // « merci » seul est trop fréquent en dialogue — exige un marqueur de fin.
    /^(?:merci)(?:\s+hector)?\s+(?:cest|c est)\s+(?:tout|termine|fini)$/,
    /^(?:merci)\s+hector$/,
    /^(?:cest|c est)\s+tout(?:\s+hector)?$/,
  ];
  return endPatterns.some((re) => re.test(norm));
}

/** File d’attente wake : BrainScreen peut arriver après l’event (nav). */
let pendingHectorWake: HectorWakeDetail | null = null;

export function dispatchHectorWake(remainder: string): void {
  pendingHectorWake = { remainder };
  if (typeof window === "undefined") return;
  window.dispatchEvent(
    new CustomEvent<HectorWakeDetail>(HECTOR_WAKE_EVENT, {
      detail: { remainder },
    }),
  );
}

/** À appeler au montage de BrainScreen pour ne pas rater un wake précoce. */
export function consumePendingHectorWake(): HectorWakeDetail | null {
  const p = pendingHectorWake;
  pendingHectorWake = null;
  return p;
}

export function notifyHectorCommandListen(active: boolean): void {
  if (typeof window === "undefined") return;
  window.dispatchEvent(
    new CustomEvent(
      active ? HECTOR_COMMAND_LISTEN_START : HECTOR_COMMAND_LISTEN_END,
    ),
  );
}

type SpeechRecognitionLike = {
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  maxAlternatives?: number;
  onresult: ((ev: SpeechRecognitionEventLike) => void) | null;
  onerror: ((ev: { error?: string }) => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
  abort: () => void;
};

type SpeechRecognitionEventLike = {
  resultIndex?: number;
  results: ArrayLike<
    ArrayLike<{ transcript: string }> & { isFinal?: boolean }
  >;
};

type SpeechRecognitionCtor = new () => SpeechRecognitionLike;

function speechRecognitionCtor(): SpeechRecognitionCtor | null {
  if (typeof window === "undefined") return null;
  const w = window as Window & {
    SpeechRecognition?: SpeechRecognitionCtor;
    webkitSpeechRecognition?: SpeechRecognitionCtor;
  };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition ?? null;
}

export function speechRecognitionAvailable(): boolean {
  return speechRecognitionCtor() !== null;
}

export function speechSynthesisAvailable(): boolean {
  return typeof window !== "undefined" && "speechSynthesis" in window;
}

/** Voix FR masculines connues (Chromium / Edge / macOS / Android). */
const MALE_FR_VOICE_RE =
  /thomas|henri|\bpaul\b|jacques|jean|pierre|nicolas|daniel|claude|george|g[eé]rard|herv[eé]|j[eé]r[eé]m(?:y|ie)|microsoft\s*(?:paul|george|david|mark)|google\s*fran[cç]ais|fr[_-]?fr.*male|\bmale\b.*\bfr/i;
const FEMALE_FR_VOICE_RE =
  /female|femme|hortense|denise|marie|julie|audrey|claire|hoda|pauline|google\s*uk\s*english\s*female|microsoft\s*(?:hortense|julie|pauline|claire)/i;

/** Choisit une voix d’homme en français si disponible. */
export function pickFrenchMaleVoice(
  voices?: SpeechSynthesisVoice[],
): SpeechSynthesisVoice | null {
  const list =
    voices ??
    (speechSynthesisAvailable() ? window.speechSynthesis.getVoices() : []);
  if (!list.length) return null;
  const fr = list.filter((v) => v.lang.toLowerCase().startsWith("fr"));
  const pool = fr.length ? fr : list;

  const maleNamed = pool.find(
    (v) => MALE_FR_VOICE_RE.test(v.name) && !FEMALE_FR_VOICE_RE.test(v.name),
  );
  if (maleNamed) return maleNamed;

  const notFemale = pool.find((v) => !FEMALE_FR_VOICE_RE.test(v.name));
  return notFemale ?? pool[0] ?? null;
}

/** Cadence TTS — un peu plus vif = moins robotique sur Web Speech. */
export const TTS_RATE = 1.12;
export const TTS_PITCH = 0.95;
/** Taille max d’un chunk (Chrome coupe / saccade les longues utterances). */
export const TTS_CHUNK_MAX_CHARS = 160;

function applyMaleVoice(utter: SpeechSynthesisUtterance): void {
  const voice = pickFrenchMaleVoice();
  if (voice) {
    utter.voice = voice;
    utter.lang = voice.lang || "fr-FR";
  } else {
    utter.lang = "fr-FR";
  }
}

/** Nettoie le texte pour une lecture plus naturelle (markdown, listes, URLs). */
export function prepareSpeechText(text: string): string {
  return text
    .replace(/\r\n/g, "\n")
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/\*([^*]+)\*/g, "$1")
    .replace(/^\s*[-•·]\s+/gm, "")
    .replace(/https?:\/\/\S+/gi, "")
    .replace(/\n{2,}/g, ". ")
    .replace(/\n/g, ". ")
    .replace(/\s*[·|]\s*/g, ", ")
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([,.!?…;:])/g, "$1")
    .replace(/([.!?…]){2,}/g, "$1")
    .trim();
}

/**
 * Découpe en phrases / sous-phrases courtes pour un TTS fluide.
 * Web Speech (Chromium) saccade ou coupe les longs blocs d’un coup.
 */
export function splitSpeechChunks(
  text: string,
  maxChars = TTS_CHUNK_MAX_CHARS,
): string[] {
  const cleaned = prepareSpeechText(text);
  if (!cleaned) return [];

  const sentences = cleaned
    .split(/(?<=[.!?…:;])\s+/)
    .map((s) => s.trim())
    .filter(Boolean);

  const chunks: string[] = [];
  let buf = "";

  const flush = () => {
    const t = buf.trim();
    if (t) chunks.push(t);
    buf = "";
  };

  const pushPiece = (piece: string) => {
    const p = piece.trim();
    if (!p) return;
    if (p.length <= maxChars) {
      if (!buf) buf = p;
      else if (`${buf} ${p}`.length <= maxChars) buf = `${buf} ${p}`;
      else {
        flush();
        buf = p;
      }
      return;
    }
    flush();
    // Coupure douce sur virgules / espaces.
    let rest = p;
    while (rest.length > maxChars) {
      let cut = rest.lastIndexOf(", ", maxChars);
      if (cut < maxChars * 0.4) cut = rest.lastIndexOf(" ", maxChars);
      if (cut < maxChars * 0.3) cut = maxChars;
      chunks.push(rest.slice(0, cut).trim());
      rest = rest.slice(cut).replace(/^[, ]+/, "").trim();
    }
    if (rest) buf = rest;
  };

  for (const s of sentences) pushPiece(s);
  flush();
  return chunks;
}

let speakGeneration = 0;
let speakKeepAlive: ReturnType<typeof setInterval> | null = null;

function clearSpeakKeepAlive() {
  if (speakKeepAlive) {
    clearInterval(speakKeepAlive);
    speakKeepAlive = null;
  }
}

function startSpeakKeepAlive() {
  clearSpeakKeepAlive();
  // Chromium coupe parfois la synthèse après ~15s — pause/resume la maintient.
  speakKeepAlive = setInterval(() => {
    if (!speechSynthesisAvailable()) return;
    if (window.speechSynthesis.speaking && !window.speechSynthesis.paused) {
      try {
        window.speechSynthesis.pause();
        window.speechSynthesis.resume();
      } catch {
        /* ignore */
      }
    }
  }, 9000);
}

function waitForVoices(timeoutMs = 400): Promise<SpeechSynthesisVoice[]> {
  if (!speechSynthesisAvailable()) return Promise.resolve([]);
  const immediate = window.speechSynthesis.getVoices();
  if (immediate.length) return Promise.resolve(immediate);
  return new Promise((resolve) => {
    let done = false;
    const finish = (voices: SpeechSynthesisVoice[]) => {
      if (done) return;
      done = true;
      window.speechSynthesis.removeEventListener("voiceschanged", onChange);
      resolve(voices);
    };
    const onChange = () => finish(window.speechSynthesis.getVoices());
    window.speechSynthesis.addEventListener("voiceschanged", onChange);
    window.setTimeout(
      () => finish(window.speechSynthesis.getVoices()),
      timeoutMs,
    );
  });
}

function speakUtterance(text: string): Promise<void> {
  return new Promise((resolve, reject) => {
    if (!speechSynthesisAvailable()) {
      resolve();
      return;
    }
    const utter = new SpeechSynthesisUtterance(text);
    applyMaleVoice(utter);
    utter.rate = TTS_RATE;
    // Sans voix homme listée : pitch un peu plus grave ; sinon cadence douce.
    utter.pitch = utter.voice ? TTS_PITCH : 0.85;
    utter.onend = () => resolve();
    utter.onerror = (ev) => {
      const err = (ev as SpeechSynthesisErrorEvent).error;
      if (err === "interrupted" || err === "canceled") resolve();
      else reject(new Error(err || "tts-error"));
    };
    window.speechSynthesis.speak(utter);
  });
}

/**
 * STT commande : mode continuous + commit après silence
 * (ne coupe pas l’utilisateur au milieu d’une phrase).
 */
export function startSpeechRecognition(opts: {
  onPartial?: (text: string) => void;
  onFinal: (text: string) => void;
  onError: (message: string) => void;
  onEnd?: () => void;
  /** Défaut : VOICE_END_SILENCE_MS */
  silenceMs?: number;
}): { stop: () => void } | null {
  const Ctor = speechRecognitionCtor();
  if (!Ctor) {
    opts.onError("Reconnaissance vocale indisponible sur cet appareil.");
    return null;
  }
  const silenceMs = opts.silenceMs ?? VOICE_END_SILENCE_MS;
  let stopped = false;
  let finalized = false;
  let silenceTimer: ReturnType<typeof setTimeout> | null = null;
  let committed = "";
  let interim = "";

  const rec = new Ctor();
  rec.lang = "fr-FR";
  rec.interimResults = true;
  rec.continuous = true;
  rec.maxAlternatives = 1;

  const clearSilence = () => {
    if (silenceTimer) {
      clearTimeout(silenceTimer);
      silenceTimer = null;
    }
  };

  const finishWith = (text: string) => {
    if (finalized || stopped) return;
    const clean = text.replace(/\s+/g, " ").trim();
    if (!clean) return;
    finalized = true;
    stopped = true;
    clearSilence();
    try {
      rec.stop();
    } catch {
      try {
        rec.abort();
      } catch {
        /* ignore */
      }
    }
    opts.onFinal(clean);
  };

  const scheduleCommit = () => {
    clearSilence();
    silenceTimer = setTimeout(() => {
      const text = `${committed} ${interim}`.replace(/\s+/g, " ").trim();
      finishWith(text);
    }, silenceMs);
  };

  rec.onresult = (ev) => {
    if (stopped || finalized) return;
    let nextCommitted = "";
    let nextInterim = "";
    for (let i = 0; i < ev.results.length; i++) {
      const result = ev.results[i];
      const piece = result?.[0]?.transcript ?? "";
      if (!piece) continue;
      if (result.isFinal) nextCommitted += `${piece} `;
      else nextInterim += piece;
    }
    committed = nextCommitted.trim();
    interim = nextInterim.trim();
    const display = `${committed} ${interim}`.replace(/\s+/g, " ").trim();
    if (display) opts.onPartial?.(display);
    scheduleCommit();
  };

  rec.onerror = (ev) => {
    if (stopped || finalized) return;
    const code = ev.error ?? "error";
    if (code === "aborted") {
      opts.onEnd?.();
      return;
    }
    if (code === "no-speech") {
      // En continuous, on laisse tourner — le silence timer gère la fin.
      return;
    }
    clearSilence();
    opts.onError(`Voix : ${code}`);
  };

  rec.onend = () => {
    if (finalized) return;
    if (!stopped) {
      // Relance tant que l’utilisateur n’a pas fini (fin de phrase = silence timer).
      try {
        rec.start();
        return;
      } catch {
        clearSilence();
        opts.onEnd?.();
        return;
      }
    }
    clearSilence();
    opts.onEnd?.();
  };

  try {
    rec.start();
  } catch {
    opts.onError("Impossible de démarrer le micro.");
    return null;
  }

  return {
    stop: () => {
      stopped = true;
      clearSilence();
      try {
        rec.stop();
      } catch {
        try {
          rec.abort();
        } catch {
          /* ignore */
        }
      }
    },
  };
}

/**
 * Écoute wake word en continu (hotword). Ne finalise pas sur silence :
 * détecte « bonjour Hector » puis callback.
 */
export function startHectorWakeListening(opts: {
  onWake: (remainder: string) => void;
  onError?: (message: string) => void;
}): { stop: () => void } | null {
  const Ctor = speechRecognitionCtor();
  if (!Ctor) {
    opts.onError?.("Reconnaissance vocale indisponible sur cet appareil.");
    return null;
  }
  let stopped = false;
  let rolling = "";
  const rec = new Ctor();
  rec.lang = "fr-FR";
  rec.interimResults = true;
  rec.continuous = true;
  rec.maxAlternatives = 1;

  const consider = (text: string) => {
    const { matched, remainder } = matchHectorWakeWord(text);
    if (!matched) return false;
    rolling = "";
    opts.onWake(remainder);
    return true;
  };

  rec.onresult = (ev) => {
    if (stopped) return;
    let chunk = "";
    for (let i = 0; i < ev.results.length; i++) {
      const result = ev.results[i];
      chunk += result?.[0]?.transcript ?? "";
    }
    rolling = chunk.trim();
    if (rolling) consider(rolling);
  };

  rec.onerror = (ev) => {
    if (stopped) return;
    const code = ev.error ?? "error";
    if (code === "aborted" || code === "no-speech") return;
    // network / not-allowed : remonter une fois
    if (code === "not-allowed") {
      opts.onError?.("Micro refusé — wake word Hector indisponible.");
    }
  };

  rec.onend = () => {
    if (stopped) return;
    try {
      rec.start();
    } catch {
      /* ignore restart races */
    }
  };

  try {
    rec.start();
  } catch {
    opts.onError?.("Impossible de démarrer l’écoute « bonjour Hector ».");
    return null;
  }

  return {
    stop: () => {
      stopped = true;
      try {
        rec.stop();
      } catch {
        try {
          rec.abort();
        } catch {
          /* ignore */
        }
      }
    },
  };
}

/**
 * Lit le texte en français (voix homme si dispo), par chunks courts.
 * Retourne une Promise résolue à la fin (ou à l’annulation).
 */
export async function speakFrench(text: string): Promise<void> {
  if (!speechSynthesisAvailable()) return;
  const chunks = splitSpeechChunks(text);
  if (!chunks.length) return;

  const gen = ++speakGeneration;
  clearSpeakKeepAlive();
  window.speechSynthesis.cancel();

  await waitForVoices();
  if (gen !== speakGeneration) return;

  startSpeakKeepAlive();
  try {
    for (const chunk of chunks) {
      if (gen !== speakGeneration) return;
      try {
        await speakUtterance(chunk);
      } catch {
        // Moteur TTS local capricieux — on n’interrompt pas le flux conversation.
        return;
      }
    }
  } finally {
    if (gen === speakGeneration) clearSpeakKeepAlive();
  }
}

export function stopSpeaking(): void {
  speakGeneration += 1;
  clearSpeakKeepAlive();
  if (!speechSynthesisAvailable()) return;
  window.speechSynthesis.cancel();
}

export function dossierKindToNav(
  kind: string | null | undefined,
): NavId | null {
  switch (kind) {
    case "ca3":
    case "tva":
      return "tva";
    case "social":
    case "dsn":
      return "paie";
    case "closing":
    case "cloture":
      return "cloture";
    case "einvoice":
      return "einvoice";
    default:
      return null;
  }
}
