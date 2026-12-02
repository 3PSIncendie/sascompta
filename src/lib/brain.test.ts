import { describe, expect, it } from "vitest";
import {
  DEFAULT_BRAIN_SETTINGS,
  previewBrainContext,
  previewBrainMessages,
  speechRecognitionAvailable,
  speechSynthesisAvailable,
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

  it("default settings are OpenAI-compatible", () => {
    expect(DEFAULT_BRAIN_SETTINGS.apiBase).toContain("openai.com");
    expect(DEFAULT_BRAIN_SETTINGS.hasApiKey).toBe(false);
  });

  it("speech helpers degrade without throwing in node", () => {
    expect(typeof speechRecognitionAvailable()).toBe("boolean");
    expect(typeof speechSynthesisAvailable()).toBe("boolean");
  });
});
