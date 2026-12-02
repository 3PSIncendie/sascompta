/** Helpers UI Hector (comptable privé) — chat, contexte, speech. */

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

export interface BrainWorkspaceContext {
  organizationName: string;
  siren: string;
  fiscalYearLabel: string;
  autonomyLevel: string;
  openProposalCount: number;
  summary: string;
  health: LedgerHealth;
}

export interface BrainChatResult {
  userMessage: BrainMessage;
  assistantMessage: BrainMessage;
  degraded: boolean;
  context: BrainWorkspaceContext;
  createdProposals: Proposal[];
  settings: BrainSettings;
}

export const DEFAULT_BRAIN_SETTINGS: BrainSettings = {
  apiBase: "https://api.openai.com/v1",
  apiModel: "gpt-4o-mini",
  hasApiKey: false,
  ttsEnabled: false,
};

export function previewBrainMessages(): BrainMessage[] {
  const now = new Date().toISOString();
  return [
    {
      id: 1,
      role: "assistant",
      content:
        "Bonjour — je suis Hector, votre comptable privé local. Posez une question sur la TVA, les factures, l’inbox ou la clôture. Je peux aussi recontrôler les imports récents. Sans clé API (Ma SAS → Hector), je reste en mode orientation sans inventer de soldes.",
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

type SpeechRecognitionLike = {
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  onresult: ((ev: SpeechRecognitionEventLike) => void) | null;
  onerror: ((ev: { error?: string }) => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
  abort: () => void;
};

type SpeechRecognitionEventLike = {
  results: ArrayLike<ArrayLike<{ transcript: string }>>;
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

/** STT via Web Speech API (webview Tauri / Chromium). */
export function startSpeechRecognition(opts: {
  onPartial?: (text: string) => void;
  onFinal: (text: string) => void;
  onError: (message: string) => void;
  onEnd?: () => void;
}): { stop: () => void } | null {
  const Ctor = speechRecognitionCtor();
  if (!Ctor) {
    opts.onError("Reconnaissance vocale indisponible sur cet appareil.");
    return null;
  }
  let stopped = false;
  const rec = new Ctor();
  rec.lang = "fr-FR";
  rec.interimResults = true;
  rec.continuous = false;
  rec.onresult = (ev) => {
    const result = ev.results[ev.results.length - 1];
    if (!result?.[0]) return;
    const transcript = result[0].transcript.trim();
    const isFinal =
      typeof (result as { isFinal?: boolean }).isFinal === "boolean"
        ? Boolean((result as { isFinal?: boolean }).isFinal)
        : true;
    if (isFinal) opts.onFinal(transcript);
    else opts.onPartial?.(transcript);
  };
  rec.onerror = (ev) => {
    if (stopped) return;
    const code = ev.error ?? "error";
    if (code === "aborted" || code === "no-speech") {
      opts.onEnd?.();
      return;
    }
    opts.onError(`Voix : ${code}`);
  };
  rec.onend = () => {
    if (!stopped) opts.onEnd?.();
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

export function speakFrench(text: string): void {
  if (!speechSynthesisAvailable()) return;
  const utter = new SpeechSynthesisUtterance(text);
  utter.lang = "fr-FR";
  utter.rate = 1.02;
  window.speechSynthesis.cancel();
  window.speechSynthesis.speak(utter);
}

export function stopSpeaking(): void {
  if (!speechSynthesisAvailable()) return;
  window.speechSynthesis.cancel();
}
