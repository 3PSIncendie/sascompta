import { describe, expect, it } from "vitest";
import {
  ANTHROPIC_CONSOLE_KEYS_URL,
  applyClaudeProviderDefaults,
  brainProviderFromBase,
  coerceClaudeSettings,
  consumeHectorSettingsFocus,
  DEFAULT_BRAIN_SETTINGS,
  extractLlmFailureFromReply,
  formatClaudeDetectGuidance,
  formatClaudeUxError,
  isAnthropicBase,
  isOpenAiLeftoverBase,
  isOpenAiLeftoverModel,
  looksLikeAnthropicKey,
  matchHectorEndPhrase,
  matchHectorWakeWord,
  normalizeSpeechText,
  OPENAI_COMPAT_DEFAULTS,
  pickFrenchMaleVoice,
  prepareSpeechText,
  previewBrainContext,
  previewBrainMessages,
  requestHectorSettingsFocus,
  speechRecognitionAvailable,
  speechSynthesisAvailable,
  splitSpeechChunks,
  stripLlmFailureSuffix,
  TTS_CHUNK_MAX_CHARS,
  TTS_RATE,
  VOICE_END_SILENCE_MS,
} from "./brain";

describe("brain helpers", () => {
  it("preview messages orientent sans soldes inventés", () => {
    const msgs = previewBrainMessages();
    expect(msgs.length).toBeGreaterThan(0);
    expect(msgs[0].role).toBe("assistant");
    expect(msgs[0].content.toLowerCase()).toContain("hector");
    expect(msgs[0].content.toLowerCase()).toContain("comptable");
    expect(msgs[0].content.toLowerCase()).not.toMatch(/\d+,\d{2}\s*€/);
  });

  it("preview context exposes org + health", () => {
    const ctx = previewBrainContext();
    expect(ctx.organizationName).toContain("Lumière");
    expect(ctx.health.ok).toBe(true);
    expect(ctx.openProposalCount).toBe(2);
  });

  it("default settings target Claude (Anthropic)", () => {
    expect(DEFAULT_BRAIN_SETTINGS.apiBase).toContain("anthropic.com");
    expect(DEFAULT_BRAIN_SETTINGS.apiModel).toMatch(/^claude-/);
    expect(DEFAULT_BRAIN_SETTINGS.hasApiKey).toBe(false);
    expect(DEFAULT_BRAIN_SETTINGS.apiBase).not.toContain("openai");
    expect(DEFAULT_BRAIN_SETTINGS.apiModel).not.toMatch(/^gpt-/);
  });

  it("detects OpenAI leftovers vs Claude endpoint", () => {
    expect(isAnthropicBase("https://api.anthropic.com/v1")).toBe(true);
    expect(isOpenAiLeftoverBase("https://api.openai.com/v1")).toBe(true);
    expect(isOpenAiLeftoverModel("gpt-4o-mini")).toBe(true);
    expect(isOpenAiLeftoverModel("claude-sonnet-5-5")).toBe(false);
    expect(looksLikeAnthropicKey("sk-ant-api03-x")).toBe(true);
    expect(looksLikeAnthropicKey("sk-ant-oat01-y")).toBe(true);
    expect(looksLikeAnthropicKey("sk-proj-openai")).toBe(false);
    expect(brainProviderFromBase("https://api.openai.com/v1")).toBe("openai");
    expect(brainProviderFromBase(DEFAULT_BRAIN_SETTINGS.apiBase)).toBe("claude");
  });

  it("applyClaudeProviderDefaults purges gpt-mini + openai base", () => {
    const next = applyClaudeProviderDefaults({
      apiBase: OPENAI_COMPAT_DEFAULTS.apiBase,
      apiModel: OPENAI_COMPAT_DEFAULTS.apiModel,
    });
    expect(next.apiBase).toBe(DEFAULT_BRAIN_SETTINGS.apiBase);
    expect(next.apiModel).toBe(DEFAULT_BRAIN_SETTINGS.apiModel);
  });

  it("coerceClaudeSettings forces Claude when sk-ant key present", () => {
    const next = coerceClaudeSettings({
      apiBase: "https://api.openai.com/v1",
      apiModel: "gpt-4o-mini",
      apiKey: "sk-ant-api03-secret",
    });
    expect(next.apiBase).toContain("anthropic.com");
    expect(next.apiModel).toMatch(/^claude-/);
  });

  it("Anthropic CLI detect/import/login types stay secret-free", async () => {
    const { api } = await import("./api");
    expect(typeof api.detectAnthropicCliCredentials).toBe("function");
    expect(typeof api.startAnthropicCliLogin).toBe("function");
    expect(typeof api.importAnthropicCliCredentials).toBe("function");
    expect(ANTHROPIC_CONSOLE_KEYS_URL).toContain("console.anthropic.com");
  });

  it("requestHectorSettingsFocus is consumable once", () => {
    requestHectorSettingsFocus();
    expect(consumeHectorSettingsFocus()).toBe(true);
    expect(consumeHectorSettingsFocus()).toBe(false);
  });

  it("speech helpers degrade without throwing in node", () => {
    expect(typeof speechRecognitionAvailable()).toBe("boolean");
    expect(typeof speechSynthesisAvailable()).toBe("boolean");
  });

  it("voice end silence is long enough to avoid barge-in", () => {
    expect(VOICE_END_SILENCE_MS).toBeGreaterThanOrEqual(1200);
  });

  it("matchHectorWakeWord detects bonjour Hector + remainder", () => {
    expect(matchHectorWakeWord("Bonjour Hector")).toEqual({
      matched: true,
      remainder: "",
    });
    expect(matchHectorWakeWord("bonjour Hector ouvre les imports")).toEqual({
      matched: true,
      remainder: "ouvre les imports",
    });
    expect(matchHectorWakeWord("Salut Hector, prépare la CA3").matched).toBe(
      true,
    );
    expect(matchHectorWakeWord("quelle est la TVA").matched).toBe(false);
  });

  it("matchHectorEndPhrase detects terminé variants without false positives", () => {
    expect(matchHectorEndPhrase("terminé")).toBe(true);
    expect(matchHectorEndPhrase("c'est terminé")).toBe(true);
    expect(matchHectorEndPhrase("terminé Hector")).toBe(true);
    expect(matchHectorEndPhrase("au revoir Hector")).toBe(true);
    expect(matchHectorEndPhrase("stop")).toBe(true);
    expect(matchHectorEndPhrase("c'est tout")).toBe(true);
    expect(matchHectorEndPhrase("merci Hector")).toBe(true);
    expect(matchHectorEndPhrase("merci c'est tout")).toBe(true);
    expect(matchHectorEndPhrase("merci")).toBe(false);
    expect(matchHectorEndPhrase("j'ai terminé la facture")).toBe(false);
    expect(matchHectorEndPhrase("facture terminée hier")).toBe(false);
    expect(matchHectorEndPhrase("ouvre les imports")).toBe(false);
  });

  it("normalizeSpeechText strips accents for matching", () => {
    expect(normalizeSpeechText("Allô Héctor")).toContain("allo");
    expect(normalizeSpeechText("Allô Héctor")).toContain("hector");
  });

  it("pickFrenchMaleVoice prefers male-named FR voices", () => {
    const voices = [
      { name: "Microsoft Hortense - French (France)", lang: "fr-FR" },
      { name: "Microsoft Paul - French (France)", lang: "fr-FR" },
      { name: "Google US English", lang: "en-US" },
    ] as SpeechSynthesisVoice[];
    const picked = pickFrenchMaleVoice(voices);
    expect(picked?.name).toContain("Paul");
  });

  it("prepareSpeechText / splitSpeechChunks smooth TTS delivery", () => {
    expect(TTS_RATE).toBeGreaterThan(1);
    expect(TTS_CHUNK_MAX_CHARS).toBeLessThanOrEqual(200);
    expect(prepareSpeechText("**Bonjour** — voir https://example.com")).toBe(
      "Bonjour — voir",
    );
    const chunks = splitSpeechChunks(
      "Première phrase assez longue pour le test. Deuxième phrase aussi. Et une troisième.",
      40,
    );
    expect(chunks.length).toBeGreaterThan(1);
    expect(chunks.every((c) => c.length <= 40 || c.includes(" "))).toBe(true);
    expect(splitSpeechChunks("")).toEqual([]);
  });

  it("formatClaudeUxError maps opaque 400 / auth to actionable FR", () => {
    const msg400 = formatClaudeUxError(
      "Appel Claude échoué : https://api.anthropic.com/v1/messages: status code 400",
    );
    expect(msg400).toMatch(/HTTP 400/);
    expect(msg400.toLowerCase()).toContain("ma sas");
    expect(msg400.toLowerCase()).toContain("hector");

    const nested = formatClaudeUxError(
      "Réponse locale.\n\n(Le fournisseur LLM a échoué : status code 401)",
    );
    expect(nested).toMatch(/401/);
    expect(nested.toLowerCase()).toContain("connecter");

    expect(formatClaudeUxError(formatClaudeUxError(msg400))).toBe(msg400);
  });

  it("extract/strip LLM failure suffix from degraded reply", () => {
    const raw =
      "Orientation locale.\n\n(Le fournisseur LLM a échoué : status code 400)";
    expect(extractLlmFailureFromReply(raw)).toContain("status code 400");
    expect(stripLlmFailureSuffix(raw)).toBe("Orientation locale.");
    expect(extractLlmFailureFromReply("ok")).toBeNull();
  });

  it("formatClaudeDetectGuidance stays short and actionable", () => {
    const none = formatClaudeDetectGuidance({
      found: false,
      cliAntPresent: false,
      cliClaudePresent: false,
      message: "détail technique long…",
    });
    expect(none.toLowerCase()).toContain("sk-ant-api");
    expect(none).not.toContain("détail technique long");

    const ant = formatClaudeDetectGuidance({
      found: false,
      cliAntPresent: true,
      cliClaudePresent: false,
      message: "diag",
    });
    expect(ant.toLowerCase()).toContain("connecter claude");
  });
});
