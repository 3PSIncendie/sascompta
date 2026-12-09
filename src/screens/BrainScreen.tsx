import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import {
  dossierKindToNav,
  consumePendingHectorWake,
  extractLlmFailureFromReply,
  formatClaudeUxError,
  HECTOR_WAKE_EVENT,
  isBrainNavId,
  matchHectorEndPhrase,
  notifyHectorCommandListen,
  previewBrainContext,
  previewBrainMessages,
  requestHectorSettingsFocus,
  speechRecognitionAvailable,
  speechSynthesisAvailable,
  speakFrench,
  startSpeechRecognition,
  stopSpeaking,
  stripLlmFailureSuffix,
  type BrainMessage,
  type BrainSettings,
  type BrainUiAction,
  type BrainWorkspaceContext,
  type HectorWakeDetail,
} from "../lib/brain";
import { isTauriRuntime } from "../lib/updater";
import type { NavId, WorkspaceInfo } from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

/** Distance (px) under which we keep stick-to-bottom on new messages. */
const STICK_BOTTOM_PX = 96;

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
  const [conversationActive, setConversationActive] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [ttsOn, setTtsOn] = useState(false);
  const messagesRef = useRef<HTMLUListElement | null>(null);
  const stickToBottomRef = useRef(true);
  const listenStopRef = useRef<(() => void) | null>(null);
  /** Bumps on stop/end so stale Web Speech onEnd/onFinal cannot clobber a new session. */
  const listenGenRef = useRef(0);
  const busyRef = useRef(false);
  const ttsOnRef = useRef(false);
  const ttsOkRef = useRef(false);
  const conversationRef = useRef(false);
  const beginListenRef = useRef<(seedPartial?: string) => void>(() => {});

  const sttOk = speechRecognitionAvailable();
  const ttsOk = speechSynthesisAvailable();
  // busyRef is updated synchronously in setBusyState — do not mirror `busy` here
  // (async setState would leave busyRef=true after send and kill the free-conversation loop).
  ttsOnRef.current = ttsOn;
  ttsOkRef.current = ttsOk;

  function setBusyState(next: boolean) {
    busyRef.current = next;
    setBusy(next);
  }

  function clearError() {
    setError(null);
  }

  function updateStickFromScroll() {
    const el = messagesRef.current;
    if (!el) return;
    const dist = el.scrollHeight - el.scrollTop - el.clientHeight;
    stickToBottomRef.current = dist <= STICK_BOTTOM_PX;
  }

  function scrollMessagesToBottom() {
    const el = messagesRef.current;
    if (!el) return;
    // Direct scrollTop — avoids scrollIntoView jumping the page chrome to top.
    el.scrollTop = el.scrollHeight;
  }

  useEffect(() => {
    let cancelled = false;
    async function load() {
      setError(null);
      if (PREVIEW || !isTauriRuntime()) {
        if (!cancelled) {
          setMessages(previewBrainMessages());
          setCtx(previewBrainContext());
          setSettings({
            apiBase: "https://api.anthropic.com/v1",
            apiModel: "claude-sonnet-5-5",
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
          // Connexion OK côté vault → efface une erreur Claude résiduelle.
          if (s.hasApiKey) setError(null);
        }
      } catch (e) {
        if (!cancelled) setError(formatClaudeUxError(e));
      }
    }
    void load();
    return () => {
      cancelled = true;
      conversationRef.current = false;
      listenStopRef.current?.();
      listenStopRef.current = null;
      notifyHectorCommandListen(false);
      stopSpeaking();
    };
  }, [workspace.path]);

  // Stick-to-bottom on new messages / partial / typing — only if user was near bottom.
  useLayoutEffect(() => {
    if (!stickToBottomRef.current) return;
    scrollMessagesToBottom();
  }, [messages, partial, busy]);

  async function runUiActions(actions: BrainUiAction[] | undefined) {
    if (!actions?.length) return;
    const notes: string[] = [];
    for (const a of actions) {
      const t = a.type;
      try {
        if (t === "navigate" && isBrainNavId(a.nav ?? undefined)) {
          onNavigate(a.nav as NavId);
          notes.push(`ouvert « ${a.nav} »`);
        } else if (t === "recheckImports") {
          if (!a.done && !(PREVIEW || !isTauriRuntime())) {
            await api.hectorRecheckImports();
          }
          notes.push(a.label ?? "recontrôle imports");
        } else if (t === "prepareDossier") {
          const kind = (a.dossierKind ?? "").toLowerCase();
          if (!a.done && !(PREVIEW || !isTauriRuntime())) {
            if (kind === "ca3" || kind === "tva") await api.prepareCa3Dossier();
            else if (kind === "social" || kind === "dsn")
              await api.prepareSocialDossier();
            else if (kind === "closing" || kind === "cloture")
              await api.prepareClosingDossier();
            else if (kind === "einvoice") await api.prepareEinvoiceDossier();
          }
          const nav = dossierKindToNav(kind);
          if (nav) onNavigate(nav);
          notes.push(a.label ?? `dossier ${kind || "?"}`);
        } else if (t === "startFolderWatch") {
          if (!(PREVIEW || !isTauriRuntime())) {
            await api.folderWatchStart();
          }
          onNavigate("import-docs");
          notes.push(a.label ?? "surveillance dossier démarrée");
        } else if (t === "stopFolderWatch") {
          if (!(PREVIEW || !isTauriRuntime())) {
            await api.folderWatchStop();
          }
          notes.push(a.label ?? "surveillance dossier arrêtée");
        }
      } catch (e) {
        notes.push(`échec ${t}: ${String(e)}`);
      }
    }
    if (notes.length) {
      setStatus((prev) =>
        prev ? `${prev} · Actions : ${notes.join(", ")}` : `Actions : ${notes.join(", ")}`,
      );
    }
  }

  function endConversation(statusMsg?: string | null) {
    conversationRef.current = false;
    setConversationActive(false);
    listenGenRef.current += 1;
    listenStopRef.current?.();
    listenStopRef.current = null;
    setListening(false);
    notifyHectorCommandListen(false);
    stopSpeaking();
    setPartial("");
    setStatus(statusMsg ?? null);
  }

  async function maybeSpeakAndContinue(reply: string, mode: "text" | "voice") {
    const freeLoop = conversationRef.current && mode === "voice";
    const shouldSpeak =
      ttsOkRef.current && (ttsOnRef.current || freeLoop) && reply.trim();
    if (shouldSpeak) {
      if (freeLoop) {
        setStatus("Hector parle… dites « terminé » pour arrêter la conversation.");
      }
      await speakFrench(reply);
    }
    // Always re-enter listen after a voice turn while free conversation is on.
    // Do not gate on busyRef here: send() already cleared it synchronously.
    if (!conversationRef.current || mode !== "voice") return;
    beginListenRef.current();
  }

  async function send(text: string, mode: "text" | "voice") {
    const content = text.trim();
    if (!content || busyRef.current) {
      // Early bail must not leave wake paused / conversation « active » sans micro.
      if (
        mode === "voice" &&
        conversationRef.current &&
        !listenStopRef.current &&
        !busyRef.current
      ) {
        endConversation(null);
      } else if (!busyRef.current) {
        notifyHectorCommandListen(false);
      }
      return;
    }
    setBusyState(true);
    setError(null);
    if (!(conversationRef.current && mode === "voice")) {
      setStatus(null);
    } else {
      setStatus("Hector réfléchit…");
    }
    setDraft("");
    setPartial("");
    stickToBottomRef.current = true;
    let assistantText = "";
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
            "Aperçu navigateur — je peux répondre et simuler une navigation. Configurez une clé API Claude dans Ma SAS → Hector pour des réponses LLM fines. En local, le mode dégradé oriente et peut ouvrir des écrans ; Accepter une proposition ledger reste toujours humain (HITL).",
          mode,
          meta: { degraded: true },
          createdAt: now,
        };
        setMessages((m) => [...m, user, assistant]);
        const lower = content.toLowerCase();
        if (lower.includes("import")) {
          await runUiActions([{ type: "navigate", nav: "import-docs" }]);
        } else if (lower.includes("tva") || lower.includes("ca3")) {
          await runUiActions([{ type: "navigate", nav: "tva" }]);
        } else if (lower.includes("facture") && lower.includes("client")) {
          await runUiActions([{ type: "navigate", nav: "factures" }]);
        }
        assistantText = assistant.content;
      } else {
        const result = await api.sendBrainMessage(content, mode);
        const llmFail = extractLlmFailureFromReply(
          result.assistantMessage.content,
        );
        const assistantMessage: BrainMessage = llmFail
          ? {
              ...result.assistantMessage,
              content: stripLlmFailureSuffix(result.assistantMessage.content),
            }
          : result.assistantMessage;
        setMessages((m) => {
          const withoutPreviewGreeting =
            m.length === 1 && m[0].id === 1 && m[0].role === "assistant"
              ? []
              : m;
          return [
            ...withoutPreviewGreeting,
            result.userMessage,
            assistantMessage,
          ];
        });
        setCtx(result.context);
        setSettings(result.settings);
        if (llmFail) {
          setError(formatClaudeUxError(llmFail));
          setStatus(
            "Réponse locale (Claude indisponible) — corrigez la connexion puis renvoyez.",
          );
        } else if (result.createdProposals.length > 0) {
          setError(null);
          setStatus(
            `${result.createdProposals.length} proposition(s) de conseil ajoutée(s) à l’inbox Accueil — Accepter reste HITL (import = poster, pas brouillon).`,
          );
        } else if (result.degraded) {
          setError(null);
          setStatus(
            "Mode local (sans LLM ou fournisseur indisponible) — dialogue d’orientation + actions UI sûres.",
          );
        } else {
          // LLM OK → efface toute erreur de connexion précédente.
          setError(null);
        }
        await runUiActions(result.uiActions);
        assistantText = assistantMessage.content;
      }
    } catch (e) {
      setError(formatClaudeUxError(e));
    } finally {
      setBusyState(false);
    }
    if (assistantText) {
      await maybeSpeakAndContinue(assistantText, mode);
    } else if (conversationRef.current && mode === "voice") {
      // Erreur réseau / vide : on réécoute quand même en conversation libre.
      beginListenRef.current();
    }
  }

  function beginListen(seedPartial?: string) {
    if (!sttOk) {
      setError(
        "Reconnaissance vocale indisponible (Web Speech). Utilisez la saisie écrite.",
      );
      // Wake may have paused itself — release so « bonjour Hector » recovers.
      if (!conversationRef.current) notifyHectorCommandListen(false);
      return;
    }
    if (busyRef.current) {
      if (!conversationRef.current) notifyHectorCommandListen(false);
      return;
    }
    stopSpeaking();
    // Stop previous recognition without bumping gen twice — assign a fresh gen below.
    listenStopRef.current?.();
    listenStopRef.current = null;
    const gen = ++listenGenRef.current;
    conversationRef.current = true;
    setConversationActive(true);
    setError(null);
    setPartial(seedPartial ?? "");
    setStatus(
      "Conversation libre — je vous écoute. Dites « terminé » pour arrêter.",
    );
    notifyHectorCommandListen(true);
    const handle = startSpeechRecognition({
      onPartial: (t) => {
        if (gen !== listenGenRef.current) return;
        stickToBottomRef.current = true;
        setPartial(t);
      },
      onFinal: (t) => {
        if (gen !== listenGenRef.current) return;
        listenStopRef.current = null;
        setListening(false);
        setPartial("");
        if (matchHectorEndPhrase(t)) {
          endConversation("Conversation terminée.");
          return;
        }
        // Invalidate this recognition gen **before** send so a late onEnd cannot
        // emit COMMAND_LISTEN_END (wake resume) while the voice turn is in flight.
        listenGenRef.current += 1;
        // Keep wake paused during think/speak; beginListen re-asserts mic after.
        notifyHectorCommandListen(true);
        void send(t, "voice");
      },
      onError: (msg) => {
        if (gen !== listenGenRef.current) return;
        listenStopRef.current = null;
        setListening(false);
        notifyHectorCommandListen(false);
        // En conversation libre, une erreur micro ponctuelle n’arrête pas tout.
        if (conversationRef.current && /no-speech|aborted/i.test(msg)) {
          window.setTimeout(() => {
            if (
              gen === listenGenRef.current &&
              conversationRef.current &&
              !busyRef.current
            ) {
              beginListenRef.current();
            }
          }, 350);
          return;
        }
        endConversation(null);
        setError(msg);
      },
      onEnd: () => {
        if (gen !== listenGenRef.current) return;
        listenStopRef.current = null;
        setListening(false);
        // Do not resume wake if a voice turn just started (onFinal bumped gen).
        if (busyRef.current) {
          notifyHectorCommandListen(true);
          return;
        }
        notifyHectorCommandListen(false);
        // Web Speech sometimes ends the session (restart race). Keep free loop alive.
        if (conversationRef.current && !busyRef.current) {
          window.setTimeout(() => {
            if (
              gen === listenGenRef.current &&
              conversationRef.current &&
              !busyRef.current
            ) {
              beginListenRef.current();
            }
          }, 350);
        }
      },
    });
    if (handle) {
      listenStopRef.current = handle.stop;
      setListening(true);
    } else {
      notifyHectorCommandListen(false);
      endConversation(null);
    }
  }
  beginListenRef.current = beginListen;

  function toggleListen() {
    if (listening || conversationActive) {
      endConversation("Conversation terminée.");
      return;
    }
    beginListen();
  }

  // Escape hatch : conversation « active » sans micro ni busy = lock post-#167.
  useEffect(() => {
    if (!conversationActive || listening || busy) return;
    const timer = window.setTimeout(() => {
      if (
        conversationRef.current &&
        !busyRef.current &&
        !listenStopRef.current
      ) {
        endConversation(
          "Session vocale bloquée — relancez Parler ou dites « bonjour Hector ».",
        );
      }
    }, 12_000);
    return () => window.clearTimeout(timer);
  }, [conversationActive, listening, busy]);

  // Wake word global → ouvrir Hector + conversation libre (reste de phrase éventuel).
  useEffect(() => {
    function handleWake(remainderRaw: string) {
      const remainder = remainderRaw.trim();
      stopSpeaking();
      if (remainder) {
        if (matchHectorEndPhrase(remainder)) {
          endConversation("Conversation terminée.");
          return;
        }
        if (busyRef.current) {
          // Ne pas armer conversationActive si send ne pourra pas démarrer.
          notifyHectorCommandListen(false);
          setStatus("Hector est occupé — réessayez après la réponse en cours.");
          return;
        }
        // Arm only when the voice turn can start (avoids lock if send bails).
        conversationRef.current = true;
        setConversationActive(true);
        // Keep wake paused while we think/speak (HectorWakeListener paused on wake
        // and only resumes on COMMAND_LISTEN_END — mark command listen during the turn).
        notifyHectorCommandListen(true);
        void send(remainder, "voice").finally(() => {
          // send → maybeSpeakAndContinue → beginListen will re-assert listen;
          // if send bailed or conversation ended, release wake pause.
          if (!conversationRef.current) {
            notifyHectorCommandListen(false);
          }
        });
      } else {
        // beginListen arms conversationActive only after STT checks pass.
        beginListen();
      }
    }
    function onWake(ev: Event) {
      const detail = (ev as CustomEvent<HectorWakeDetail>).detail;
      // Consomme la file même si l’écran était déjà ouvert.
      consumePendingHectorWake();
      handleWake(detail?.remainder ?? "");
    }
    const pending = consumePendingHectorWake();
    if (pending) handleWake(pending.remainder ?? "");
    window.addEventListener(HECTOR_WAKE_EVENT, onWake);
    return () => window.removeEventListener(HECTOR_WAKE_EVENT, onWake);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- wake handler uses stable helpers
  }, []);

  async function clearHistory() {
    if (busyRef.current) return;
    setBusyState(true);
    setError(null);
    try {
      if (!(PREVIEW || !isTauriRuntime())) {
        await api.clearBrainMessages();
      }
      setMessages(previewBrainMessages());
      stickToBottomRef.current = true;
      setStatus("Historique effacé.");
    } catch (e) {
      setError(formatClaudeUxError(e));
    } finally {
      setBusyState(false);
    }
  }

  async function recheckImports() {
    if (busyRef.current) return;
    setBusyState(true);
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
          "Recontrôle Hector : aucun import non comptable / devis parasite. Les pièces validées (hors devis importés) et les commandes restent ; devis natifs intacts.",
        );
      }
    } catch (e) {
      setError(formatClaudeUxError(e));
    } finally {
      setBusyState(false);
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
              {org} · exercice {workspace.fiscalYear.label} · dialogue ouvert —
              explique, exécute l’UI, ne poste jamais seul
              {settings?.hasApiKey
                ? ` · LLM ${settings.apiModel}`
                : " · mode local (sans clé Claude)"}
              {" · "}
              dites « bonjour Hector » à tout moment
              {" · "}
              conversation libre, « terminé » pour arrêter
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
              onClick={() => {
                clearError();
                requestHectorSettingsFocus();
                onNavigate("ma-sas");
              }}
            >
              Connexion Claude / Ma SAS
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
      {error && (
        <div className="error brain-alert" role="alert">
          <p className="brain-alert-text">{error}</p>
          <button
            type="button"
            className="ghost brain-alert-dismiss"
            onClick={() => clearError()}
            aria-label="Fermer l’erreur"
          >
            Fermer
          </button>
        </div>
      )}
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
        <ul
          className="brain-messages"
          ref={messagesRef}
          onScroll={updateStickFromScroll}
        >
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
              <p className="brain-bubble-text">
                {stripLlmFailureSuffix(m.content)}
              </p>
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
            disabled={busy || listening || conversationActive}
            placeholder="Ex. Que dois-je vérifier avant la CA3 ? Ouvre Import docs… (ou dites bonjour Hector)"
            onChange={(e) => {
              setDraft(e.target.value);
              if (error) clearError();
            }}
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
              Lire les réponses (voix homme)
              {!ttsOk ? " (indisponible)" : ""}
            </label>
            <button
              type="button"
              className={`ghost brain-mic${
                listening || conversationActive ? " is-live" : ""
              }`}
              disabled={busy && !conversationActive}
              onClick={() => toggleListen()}
              title={
                sttOk
                  ? listening || conversationActive
                    ? "Arrêter la conversation libre (ou dites « terminé »)"
                    : "Conversation libre — écoute continue, dites « terminé » pour arrêter"
                  : "STT indisponible"
              }
            >
              {listening || conversationActive
                ? "Terminer"
                : "Parler"}
            </button>
            <button
              type="submit"
              className="primary"
              disabled={
                busy || listening || conversationActive || !draft.trim()
              }
            >
              Envoyer
            </button>
          </div>
        </form>
      </section>
    </PageChrome>
  );
}
