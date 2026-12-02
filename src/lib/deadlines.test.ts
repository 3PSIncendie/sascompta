import { describe, expect, it } from "vitest";
import {
  buildDeadlines,
  ca3PeriodForDue,
  closingPeriodForFy,
  deadlinePrepareLabel,
  deadlinePrepareNav,
  einvoicePeriodForDue,
  formatDueLabel,
  isAcomptePeriodForDue,
  liasseDueForFyEnd,
  nextCfeDue,
  nextCvaeDue,
  nextIsAcompteDue,
  nextMonthlyDsnDue,
  nextMonthlyVatDue,
  nextQuarterlyVatDue,
  socialPeriodForDue,
  urgentDeadlines,
} from "./deadlines";

describe("nextMonthlyVatDue", () => {
  it("reste sur le 19 du mois si on n’a pas dépassé", () => {
    expect(nextMonthlyVatDue("2026-05-10")).toBe("2026-05-19");
  });

  it("passe au mois suivant après le 19", () => {
    expect(nextMonthlyVatDue("2026-05-20")).toBe("2026-06-19");
  });
});

describe("nextMonthlyDsnDue", () => {
  it("reste sur le 5 du mois si on n’a pas dépassé", () => {
    expect(nextMonthlyDsnDue("2026-05-03")).toBe("2026-05-05");
  });

  it("passe au mois suivant après le 5", () => {
    expect(nextMonthlyDsnDue("2026-05-06")).toBe("2026-06-05");
  });
});

describe("nextQuarterlyVatDue", () => {
  it("pointe vers l’échéance du trimestre en cours ou suivant", () => {
    // Q1 clôturé au 31/03 → échéance ~19/04
    expect(nextQuarterlyVatDue("2026-04-01")).toBe("2026-04-19");
    // Avant fin Q1 → prochaine échéance 19/04
    expect(nextQuarterlyVatDue("2026-01-05")).toBe("2026-04-19");
    // Après le 19/04 → prochaine = 19/07 (Q2)
    expect(nextQuarterlyVatDue("2026-04-20")).toBe("2026-07-19");
  });
});

describe("nextIsAcompteDue / liasse", () => {
  it("pointe le 15 du trimestre IS", () => {
    expect(nextIsAcompteDue("2026-03-10")).toBe("2026-03-15");
    expect(nextIsAcompteDue("2026-03-16")).toBe("2026-06-15");
    expect(isAcomptePeriodForDue("2026-03-15").periodKey).toBe("2026-A1");
    expect(liasseDueForFyEnd("2026-12-31")).toBe("2027-05-15");
  });
});

describe("CFE / CVAE calendar", () => {
  it("CFE 15/12 et CVAE acomptes / solde", () => {
    expect(nextCfeDue("2026-11-01")).toBe("2026-12-15");
    expect(nextCfeDue("2026-12-16")).toBe("2027-12-15");
    expect(nextCvaeDue("2026-05-20")).toBe("2026-06-15");
    expect(nextCvaeDue("2026-04-01")).toBe("2026-05-15");
  });
});

describe("buildDeadlines", () => {
  it("inclut TVA, DSN, clôture, AG, dépôt, e-facture, IS et liasse", () => {
    const items = buildDeadlines({
      today: "2026-05-01",
      fiscalYearEnd: "2026-12-31",
      vatRegime: "reel_mensuel",
    });
    expect(items.map((i) => i.kind).sort()).toEqual(
      ["ag", "cloture", "depot", "dsn", "einvoice", "is", "liasse", "tva"].sort(),
    );
    expect(items.find((i) => i.kind === "tva")?.dueDate).toBe("2026-05-19");
    expect(items.find((i) => i.kind === "dsn")?.dueDate).toBe("2026-05-05");
    expect(items.find((i) => i.kind === "is")?.dueDate).toBe("2026-06-15");
    expect(items.find((i) => i.kind === "liasse")?.dueDate).toBe("2027-05-15");
    expect(items.find((i) => i.kind === "cfe")).toBeUndefined();
    expect(items.find((i) => i.kind === "cvae")).toBeUndefined();
  });

  it("ajoute CFE/CVAE seulement si params société", () => {
    const items = buildDeadlines({
      today: "2026-12-01",
      fiscalYearEnd: "2026-12-31",
      vatRegime: "reel_mensuel",
      cfeEnabled: true,
      cvaeEnabled: true,
    });
    expect(items.find((i) => i.kind === "cfe")?.dueDate).toBe("2026-12-15");
    expect(items.find((i) => i.kind === "cvae")).toBeTruthy();
  });

  it("signale les urgences", () => {
    const items = buildDeadlines({
      today: "2026-05-15",
      fiscalYearEnd: "2026-12-31",
      vatRegime: "mensuel",
    });
    const urgent = urgentDeadlines(items);
    expect(urgent.some((i) => i.kind === "tva")).toBe(true);
  });
});

describe("deadlinePrepareNav / label", () => {
  it("mappe chaque kind vers un écran métier", () => {
    expect(deadlinePrepareNav("tva")).toBe("tva");
    expect(deadlinePrepareNav("dsn")).toBe("paie");
    expect(deadlinePrepareNav("cloture")).toBe("cloture");
    expect(deadlinePrepareNav("ag")).toBe("cloture");
    expect(deadlinePrepareNav("depot")).toBe("cloture");
    expect(deadlinePrepareNav("einvoice")).toBe("einvoice");
    expect(deadlinePrepareNav("is")).toBe("tva");
    expect(deadlinePrepareNav("liasse")).toBe("tva");
    expect(deadlinePrepareNav("cfe")).toBe("tva");
    expect(deadlinePrepareNav("cvae")).toBe("tva");
    expect(deadlinePrepareLabel("is")).toBe("Préparer IS");
    expect(deadlinePrepareLabel("liasse")).toBe("Préparer liasse");
    expect(deadlinePrepareLabel("cfe")).toBe("Préparer CFE");
    expect(deadlinePrepareLabel("cvae")).toBe("Préparer CVAE");
  });

  it("libellés CTA métier", () => {
    expect(deadlinePrepareLabel("tva")).toContain("CA3");
    expect(deadlinePrepareLabel("dsn")).toContain("DSN");
    expect(deadlinePrepareLabel("einvoice")).toContain("e-facture");
    expect(deadlinePrepareLabel("cloture")).toContain("clôture");
  });
});

describe("einvoicePeriodForDue", () => {
  it("année civile de l’échéance réception", () => {
    const p = einvoicePeriodForDue("2026-09-01");
    expect(p.periodKey).toBe("einvoice-2026");
    expect(p.periodFrom).toBe("2026-01-01");
    expect(p.periodTo).toBe("2026-12-31");
  });
});

describe("formatDueLabel", () => {
  it("formule le délai en français", () => {
    expect(formatDueLabel("2026-05-01", "2026-05-01")).toBe("aujourd’hui");
    expect(formatDueLabel("2026-05-01", "2026-05-02")).toBe("demain");
    expect(formatDueLabel("2026-05-10", "2026-05-01")).toContain("retard");
  });
});

describe("ca3PeriodForDue", () => {
  it("mensuel = mois civil précédent", () => {
    const p = ca3PeriodForDue("2026-05-19", "reel_mensuel");
    expect(p.periodKey).toBe("2026-04");
    expect(p.periodFrom).toBe("2026-04-01");
    expect(p.periodTo).toBe("2026-04-30");
  });

  it("trimestriel = trimestre civil précédent", () => {
    const p = ca3PeriodForDue("2026-04-19", "reel_trimestriel");
    expect(p.periodKey).toBe("2026-Q1");
    expect(p.periodFrom).toBe("2026-01-01");
    expect(p.periodTo).toBe("2026-03-31");
  });
});

describe("socialPeriodForDue", () => {
  it("DSN = mois civil précédent", () => {
    const p = socialPeriodForDue("2026-05-05");
    expect(p.periodKey).toBe("2026-04");
    expect(p.periodFrom).toBe("2026-04-01");
    expect(p.periodTo).toBe("2026-04-30");
  });
});

describe("closingPeriodForFy", () => {
  it("reprend le label et les bornes d’exercice", () => {
    const p = closingPeriodForFy({
      label: "2026",
      startDate: "2026-01-01",
      endDate: "2026-12-31",
      dueDate: "2026-12-31",
    });
    expect(p.periodKey).toBe("2026");
    expect(p.periodFrom).toBe("2026-01-01");
    expect(p.periodTo).toBe("2026-12-31");
  });
});
