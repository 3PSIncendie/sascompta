import { describe, expect, it } from "vitest";
import {
  DEFAULT_BRAIN_SETTINGS,
  matchHectorWakeWord,
  normalizeSpeechText,
  pickFrenchMaleVoice,
  previewBrainContext,
  previewBrainMessages,
  speechRecognitionAvailable,
  speechSynthesisAvailable,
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
  });

  it("Anthropic CLI detect/import types stay secret-free", async () => {
    const { api } = await import("./api");
    expect(typeof api.detectAnthropicCliCredentials).toBe("function");
    expect(typeof api.importAnthropicCliCredentials).toBe("function");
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
});
