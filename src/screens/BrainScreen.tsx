import { useEffect, useRef, useState } from "react";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import {
  previewBrainContext,
  previewBrainMessages,
  speechRecognitionAvailable,
  speechSynthesisAvailable,
  speakFrench,
  startSpeechRecognition,
  stopSpeaking,
  type BrainMessage,
  type BrainSettings,
  type BrainWorkspaceContext,
} from "../lib/brain";
import { isTauriRuntime } from "../lib/updater";
import type { NavId, WorkspaceInfo } from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

interface Props {
  workspace: WorkspaceInfo;
  onNavigate: (id: NavId) => void;
}

export function BrainScreen({ workspace, onNavigate }: Props) {
  const [messages, setMessages] = useState<BrainMessage[]>([]);
  const [ctx, setCtx] = useState<BrainWorkspaceContext | null>(null);
  const [settings, setSettings] = useState<BrainSettings | null>(null);
  const [draft, setDraft] = useState("");
  const [partial, setPartial] = useState("");
  const [listening, setListening] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [ttsOn, setTtsOn] = useState(false);
  const bottomRef = useRef<HTMLDivElement | null>(null);
  const listenStopRef = useRef<(() => void) | null>(null);

  const sttOk = speechRecognitionAvailable();
  const ttsOk = speechSynthesisAvailable();

  useEffect(() => {
    let cancelled = false;
    async function load() {
      setError(null);
      if (PREVIEW || !isTauriRuntime()) {
        if (!cancelled) {
          setMessages(previewBrainMessages());
          setCtx(previewBrainContext());
          setSettings({
            apiBase: "https://api.openai.com/v1",
            apiModel: "gpt-4o-mini",
            hasApiKey: false,
            ttsEnabled: false,
          });
          setTtsOn(false);
        }
        return;
      }
      try {
        const [msgs, context, s] = await Promise.all([
          api.listBrainMessages(200),
          api.getBrainContext(),
          api.getBrainSettings(),
        ]);
        if (!cancelled) {
          setMessages(msgs.length ? msgs : previewBrainMessages());
          setCtx(context);
          setSettings(s);
          setTtsOn(s.ttsEnabled);
        }
      } catch (e) {
        if (!cancelled) setError(String(e));
      }
    }
    void load();
    return () => {
      cancelled = true;
      listenStopRef.current?.();
      stopSpeaking();
    };
  }, [workspace.path]);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [messages, partial, busy]);

  async function send(text: string, mode: "text" | "voice") {
    const content = text.trim();
    if (!content || busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    setDraft("");
    setPartial("");
    try {
      if (PREVIEW || !isTauriRuntime()) {
        const now = new Date().toISOString();
        const user: BrainMessage = {
          id: Date.now(),
          role: "user",
          content,
          mode,
          meta: {},
          createdAt: now,
        };
        const assistant: BrainMessage = {
          id: Date.now() + 1,
          role: "assistant",
          content:
            "Aperçu navigateur — configurez une clé API dans Ma SAS → Hector pour des réponses LLM. En local, le mode dégradé oriente vers l’inbox Accueil sans inventer de soldes. Accepter une proposition reste toujours humain ; pour un import, Accepter poste l’écriture (HITL). La purge non-comptable propose d’abord, puis supprime si vous confirmez.",
          mode,
          meta: { degraded: true },
          createdAt: now,
        };
        setMessages((m) => [...m, user, assistant]);
        if (ttsOn && ttsOk) speakFrench(assistant.content);
        return;
      }
      const result = await api.sendBrainMessage(content, mode);
      setMessages((m) => {
        const withoutPreviewGreeting =
          m.length === 1 && m[0].id === 1 && m[0].role === "assistant"
            ? []
            : m;
        return [
          ...withoutPreviewGreeting,
          result.userMessage,
          result.assistantMessage,
        ];
      });
      setCtx(result.context);
      setSettings(result.settings);
      if (result.createdProposals.length > 0) {
        setStatus(
          `${result.createdProposals.length} proposition(s) de conseil ajoutée(s) à l’inbox Accueil — Accepter reste HITL (import = poster, pas brouillon).`,
        );
      } else if (result.degraded) {
        setStatus(
          "Mode local (sans LLM ou fournisseur indisponible) — orientation uniquement.",
        );
      }
      if (ttsOn && ttsOk) speakFrench(result.assistantMessage.content);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  function toggleListen() {
    if (listening) {
      listenStopRef.current?.();
      listenStopRef.current = null;
      setListening(false);
      return;
    }
    if (!sttOk) {
      setError(
        "Reconnaissance vocale indisponible (Web Speech). Utilisez la saisie écrite.",
      );
      return;
    }
    setError(null);
    setPartial("");
    const handle = startSpeechRecognition({
      onPartial: (t) => setPartial(t),
      onFinal: (t) => {
        setListening(false);
        listenStopRef.current = null;
        setPartial("");
        void send(t, "voice");
      },
      onError: (msg) => {
        setListening(false);
        listenStopRef.current = null;
        setError(msg);
      },
      onEnd: () => {
        setListening(false);
        listenStopRef.current = null;
      },
    });
    if (handle) {
      listenStopRef.current = handle.stop;
      setListening(true);
    }
  }

  async function clearHistory() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      if (!(PREVIEW || !isTauriRuntime())) {
        await api.clearBrainMessages();
      }
      setMessages(previewBrainMessages());
      setStatus("Historique effacé.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function recheckImports() {
    if (busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      if (PREVIEW || !isTauriRuntime()) {
        setStatus(
          "Aperçu : Hector proposerait une purge non-comptable dans l’inbox Accueil (HITL) — aucune écriture ledger.",
        );
        return;
      }
      const inbox = await api.hectorRecheckImports();
      const purge = inbox.proposals.find((p) => p.type === "purge_non_comptable");
      const ctxFresh = await api.getBrainContext();
      setCtx(ctxFresh);
      if (purge) {
        setStatus(
          `Hector a trouvé du bruit : « ${purge.title} » — confirmez « Purger non-comptable » dans l’inbox Accueil (HITL, anti-réimport).`,
        );
      } else {
        setStatus(
          "Recontrôle Hector : aucun import non comptable en revue. Les pièces validées et les devis/commandes restent.",
        );
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const org = workspace.organization.name;

  return (
    <PageChrome
      className="brain-layout"
      header={
        <header className="page-head brain-head">
          <div>
            <p className="eyebrow">Hector</p>
            <h1>Parler à Hector</h1>
            <p className="muted">
              {org} · exercice {workspace.fiscalYear.label} · explique et
              propose — ne poste jamais seul
              {settings?.hasApiKey
                ? ` · LLM ${settings.apiModel}`
                : " · mode local (sans clé API)"}
            </p>
          </div>
          <div className="brain-head-actions">
            <button
              type="button"
              className="primary"
              disabled={busy}
              onClick={() => void recheckImports()}
              title="Recontrôler les imports récents et proposer une purge non-comptable"
            >
              Recontrôler les imports
            </button>
            <button
              type="button"
              className="ghost"
              onClick={() => onNavigate("accueil")}
            >
              Inbox Accueil
            </button>
            <button
              type="button"
              className="ghost"
              onClick={() => onNavigate("ma-sas")}
            >
              Clé API / Ma SAS
            </button>
            <button
              type="button"
              className="ghost"
              disabled={busy}
              onClick={() => void clearHistory()}
            >
              Effacer l’historique
            </button>
          </div>
        </header>
      }
    >
      {error && <p className="error-banner">{error}</p>}
      {status && <p className="ok-banner">{status}</p>}

      {ctx && (
        <section className="brain-context panel" aria-label="Contexte résumé">
          <header className="page-head">
            <div>
              <h2>Contexte workspace (résumé)</h2>
              <p className="muted">
                Jamais le fichier .sascompta brut — aperçu déterministe pour
                Hector.
              </p>
            </div>
            <span className="home-pill">
              {ctx.openProposalCount} proposition
              {ctx.openProposalCount === 1 ? "" : "s"}
            </span>
          </header>
          <pre className="brain-context-pre">{ctx.summary}</pre>
        </section>
      )}

      <section className="brain-chat panel" aria-label="Conversation">
        <ul className="brain-messages">
          {messages.map((m) => (
            <li
              key={m.id}
              className={`brain-bubble brain-bubble--${m.role}${
                m.mode === "voice" ? " brain-bubble--voice" : ""
              }`}
            >
              <p className="brain-bubble-meta">
                {m.role === "user" ? "Vous" : "Hector"}
                {m.mode === "voice" ? " · vocal" : ""}
                {m.meta?.degraded ? " · local" : ""}
              </p>
              <p className="brain-bubble-text">{m.content}</p>
            </li>
          ))}
          {partial && (
            <li className="brain-bubble brain-bubble--user is-partial">
              <p className="brain-bubble-meta">Vous · écoute…</p>
              <p className="brain-bubble-text">{partial}</p>
            </li>
          )}
          {busy && (
            <li className="brain-bubble brain-bubble--assistant is-typing">
              <p className="brain-bubble-meta">Hector</p>
              <p className="brain-bubble-text">Réflexion…</p>
            </li>
          )}
        </ul>
        <div ref={bottomRef} />

        <form
          className="brain-composer"
          onSubmit={(e) => {
            e.preventDefault();
            void send(draft, "text");
          }}
        >
          <label className="sr-only" htmlFor="brain-input">
            Message
          </label>
          <textarea
            id="brain-input"
            rows={2}
            value={draft}
            disabled={busy || listening}
            placeholder="Ex. Que dois-je traiter avant la CA3 ? Explique la proposition d’import…"
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void send(draft, "text");
              }
            }}
          />
          <div className="brain-composer-actions">
            <label className="brain-tts-toggle">
              <input
                type="checkbox"
                checked={ttsOn}
                disabled={!ttsOk}
                onChange={(e) => {
                  setTtsOn(e.target.checked);
                  if (!e.target.checked) stopSpeaking();
                }}
              />
              Lire les réponses
              {!ttsOk ? " (indisponible)" : ""}
            </label>
            <button
              type="button"
              className={`ghost brain-mic${listening ? " is-live" : ""}`}
              disabled={busy}
              onClick={() => toggleListen()}
              title={
                sttOk
                  ? listening
                    ? "Arrêter l’écoute"
                    : "Parler (français)"
                  : "STT indisponible"
              }
            >
              {listening ? "Stop micro" : "Parler"}
            </button>
            <button
              type="submit"
              className="primary"
              disabled={busy || listening || !draft.trim()}
            >
              Envoyer
            </button>
          </div>
        </form>
      </section>
    </PageChrome>
  );
}
