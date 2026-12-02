import { describe, expect, it } from "vitest";
import {
  formatJournalDetail,
  isSendableDossierKind,
  organismActionLabel,
  organismChannelForDossierKind,
  organismChannelLabel,
  organismSendButtonLabel,
  deadlineSendLabel,
} from "./organismSend";

describe("organismSend helpers", () => {
  it("maps sendable dossier kinds to channels", () => {
    expect(isSendableDossierKind("ca3")).toBe(true);
    expect(isSendableDossierKind("social")).toBe(true);
    expect(isSendableDossierKind("einvoice")).toBe(true);
    expect(isSendableDossierKind("closing")).toBe(false);
    expect(organismChannelForDossierKind("ca3")).toBe("tva");
    expect(organismChannelForDossierKind("social")).toBe("dsn");
    expect(organismChannelForDossierKind("einvoice")).toBe("pdp");
    expect(organismChannelForDossierKind("closing")).toBeNull();
  });

  it("labels buttons, channels and actions", () => {
    expect(organismSendButtonLabel("ca3")).toContain("CA3");
    expect(organismSendButtonLabel("social")).toContain("DSN");
    expect(organismChannelLabel("pdp")).toContain("PDP");
    expect(organismActionLabel("submit")).toBe("Soumission");
    expect(organismActionLabel("partner_ack")).toContain("Accepté");
    expect(deadlineSendLabel("tva")).toContain("CA3");
    expect(deadlineSendLabel("cloture")).toBeNull();
  });

  it("formats journal detail_json for readability", () => {
    expect(
      formatJournalDetail(
        JSON.stringify({
          periodKey: "2026-11",
          payloadPath: "/tmp/outbox/pdp/queue-4.json",
        }),
      ),
    ).toContain("2026-11");
    expect(formatJournalDetail(null)).toBe("—");
    expect(formatJournalDetail("not-json")).toBe("not-json");
  });
});
