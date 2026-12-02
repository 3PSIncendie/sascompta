/** Calendrier local des échéances déclaratives (indicatives, SAS FR). */

export type DeadlineKind =
  | "tva"
  | "dsn"
  | "cloture"
  | "depot"
  | "ag"
  | "einvoice"
  | "is"
  | "liasse"
  | "cfe"
  | "cvae";

export type DeadlineItem = {
  id: string;
  kind: DeadlineKind;
  title: string;
  dueDate: string; // YYYY-MM-DD
  detail: string;
  severity: "info" | "soon" | "overdue";
};

/** Écran métier pour préparer le dossier brouillon (Phase B — deep-link). */
export type DeadlinePrepareNav =
  | "tva"
  | "paie"
  | "cloture"
  | "einvoice";

/** Acomptes IS : 15 mars / juin / septembre / décembre. */
export function nextIsAcompteDue(today: string): string {
  const t = parseYmd(today);
  const y = t.getFullYear();
  const candidates = [
    new Date(y, 2, 15),
    new Date(y, 5, 15),
    new Date(y, 8, 15),
    new Date(y, 11, 15),
    new Date(y + 1, 2, 15),
  ];
  for (const c of candidates) {
    if (t.getTime() <= c.getTime()) return formatYmd(c);
  }
  return formatYmd(new Date(y + 1, 2, 15));
}

/** Période acompte IS (alignée Rust `is_acompte_period_for_due`). */
export function isAcomptePeriodForDue(dueDate: string): Ca3PeriodInfo {
  const [yStr, mStr] = dueDate.split("-");
  const y = Number(yStr);
  const m = Number(mStr);
  let anum: number;
  let qStartM: number;
  if (m <= 3) {
    anum = 1;
    qStartM = 1;
  } else if (m <= 6) {
    anum = 2;
    qStartM = 4;
  } else if (m <= 9) {
    anum = 3;
    qStartM = 7;
  } else {
    anum = 4;
    qStartM = 10;
  }
  const qEndM = qStartM + 2;
  const last = lastDayOfMonth(y, qEndM);
  return {
    periodKey: `${y}-A${anum}`,
    periodFrom: `${y}-${String(qStartM).padStart(2, "0")}-01`,
    periodTo: `${y}-${String(qEndM).padStart(2, "0")}-${String(last).padStart(2, "0")}`,
    dueDate,
  };
}

/** Liasse / solde : 15 mai de l’année suivant la clôture. */
export function liasseDueForFyEnd(fyEnd: string): string {
  const y = Number(fyEnd.slice(0, 4));
  return `${y + 1}-05-15`;
}

export function liassePeriodForFy(input: {
  label: string;
  startDate: string;
  endDate: string;
  dueDate: string;
}): Ca3PeriodInfo {
  return {
    periodKey: `${input.label}-liasse`,
    periodFrom: input.startDate,
    periodTo: input.endDate,
    dueDate: input.dueDate,
  };
}

export type DeadlineInput = {
  today: string; // YYYY-MM-DD
  fiscalYearEnd: string;
  vatRegime: string; // mensuel | trimestriel | franchise | …
  /** Si false / omis : pas d’échéance CFE (param Ma SAS). */
  cfeEnabled?: boolean;
  /** Si false / omis : pas d’échéance CVAE (param Ma SAS). */
  cvaeEnabled?: boolean;
};

/** CFE : 15 décembre (indicatif). */
export function nextCfeDue(today: string): string {
  const t = parseYmd(today);
  const y = t.getFullYear();
  const candidate = new Date(y, 11, 15);
  if (t.getTime() <= candidate.getTime()) return formatYmd(candidate);
  return formatYmd(new Date(y + 1, 11, 15));
}

export function cfePeriodForDue(dueDate: string): Ca3PeriodInfo {
  const y = Number(dueDate.slice(0, 4));
  return {
    periodKey: `cfe-${y}`,
    periodFrom: `${y}-01-01`,
    periodTo: `${y}-12-31`,
    dueDate,
  };
}

/** CVAE : prochaine parmi 15/05 solde, 15/06 et 15/09 acomptes. */
export function nextCvaeDue(today: string): string {
  const t = parseYmd(today);
  const y = t.getFullYear();
  const candidates = [
    new Date(y, 4, 15),
    new Date(y, 5, 15),
    new Date(y, 8, 15),
    new Date(y + 1, 4, 15),
    new Date(y + 1, 5, 15),
  ];
  for (const c of candidates) {
    if (t.getTime() <= c.getTime()) return formatYmd(c);
  }
  return formatYmd(new Date(y + 1, 4, 15));
}

export function cvaePeriodForDue(dueDate: string): Ca3PeriodInfo {
  const y = Number(dueDate.slice(0, 4));
  const m = Number(dueDate.slice(5, 7));
  if (m === 5) {
    const py = y - 1;
    return {
      periodKey: `cvae-${py}-solde`,
      periodFrom: `${py}-01-01`,
      periodTo: `${py}-12-31`,
      dueDate,
    };
  }
  if (m === 6) {
    return {
      periodKey: `cvae-${y}-A1`,
      periodFrom: `${y}-01-01`,
      periodTo: `${y}-06-30`,
      dueDate,
    };
  }
  return {
    periodKey: `cvae-${y}-A2`,
    periodFrom: `${y}-07-01`,
    periodTo: `${y}-12-31`,
    dueDate,
  };
}

function parseYmd(ymd: string): Date {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Date(y, m - 1, d);
}

function formatYmd(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function addMonths(d: Date, n: number): Date {
  const out = new Date(d.getFullYear(), d.getMonth() + n, d.getDate());
  return out;
}

function daysBetween(a: string, b: string): number {
  const ms = parseYmd(b).getTime() - parseYmd(a).getTime();
  return Math.round(ms / 86_400_000);
}

function severityFor(today: string, due: string): DeadlineItem["severity"] {
  const delta = daysBetween(today, due);
  if (delta < 0) return "overdue";
  if (delta <= 21) return "soon";
  return "info";
}

/** 19 du mois suivant (approx. échéance CA3 mensuelle hors week-ends). */
export function nextMonthlyVatDue(today: string): string {
  const t = parseYmd(today);
  // Déclare le mois civil précédent → échéance le 19 du mois courant ;
  // si on a déjà dépassé le 19, prochain = 19 du mois suivant.
  const candidate = new Date(t.getFullYear(), t.getMonth(), 19);
  if (t.getDate() <= 19) return formatYmd(candidate);
  return formatYmd(new Date(t.getFullYear(), t.getMonth() + 1, 19));
}

/** Trimestres civils : échéance ~19 du mois suivant la fin de trimestre. */
export function nextQuarterlyVatDue(today: string): string {
  const t = parseYmd(today);
  const quarterEnds = [2, 5, 8, 11]; // mars, juin, sept, déc (0-index months)
  for (let year = t.getFullYear(); year <= t.getFullYear() + 1; year++) {
    for (const m of quarterEnds) {
      const due = new Date(year, m + 1, 19); // mois suivant la fin de trimestre
      if (due >= t) return formatYmd(due);
    }
  }
  return formatYmd(addMonths(t, 3));
}

/**
 * DSN mensuelle indicative : ~5 du mois (dépôt net-entreprises hors scope).
 * Si on a déjà dépassé le 5, prochaine = 5 du mois suivant.
 */
export function nextMonthlyDsnDue(today: string): string {
  const t = parseYmd(today);
  const candidate = new Date(t.getFullYear(), t.getMonth(), 5);
  if (t.getDate() <= 5) return formatYmd(candidate);
  return formatYmd(new Date(t.getFullYear(), t.getMonth() + 1, 5));
}

/** Nav cible pour le CTA « Préparer » (écrans déjà livrés). */
export function deadlinePrepareNav(kind: DeadlineKind): DeadlinePrepareNav {
  switch (kind) {
    case "tva":
    case "is":
    case "liasse":
    case "cfe":
    case "cvae":
      return "tva";
    case "dsn":
      return "paie";
    case "einvoice":
      return "einvoice";
    case "cloture":
    case "ag":
    case "depot":
      return "cloture";
  }
}

/** Libellé court du CTA selon le type d’échéance. */
export function deadlinePrepareLabel(kind: DeadlineKind): string {
  switch (kind) {
    case "tva":
      return "Préparer CA3";
    case "dsn":
      return "Préparer DSN";
    case "einvoice":
      return "Préparer e-facture";
    case "is":
      return "Préparer IS";
    case "liasse":
      return "Préparer liasse";
    case "cfe":
      return "Préparer CFE";
    case "cvae":
      return "Préparer CVAE";
    case "cloture":
      return "Checklist clôture";
    case "ag":
    case "depot":
      return "Ouvrir clôture";
  }
}

export type Ca3PeriodInfo = {
  periodKey: string;
  periodFrom: string;
  periodTo: string;
  dueDate: string;
};

function lastDayOfMonth(year: number, month: number): number {
  return new Date(year, month, 0).getDate();
}

/**
 * Période CA3 couverte par une échéance (mois / trimestre civil précédent).
 * Aligné sur `declarations::ca3_period_for_due` (Rust).
 */
/** Période clôture / greffe : exercice fiscal (clé = label FY). */
export function closingPeriodForFy(input: {
  label: string;
  startDate: string;
  endDate: string;
  dueDate: string;
}): Ca3PeriodInfo {
  return {
    periodKey: input.label,
    periodFrom: input.startDate,
    periodTo: input.endDate,
    dueDate: input.dueDate,
  };
}

/** Période DSN : échéance ~5 du mois M → bulletins du mois M−1. */
export function socialPeriodForDue(dueDate: string): Ca3PeriodInfo {
  const [ys, ms] = dueDate.split("-");
  const y = Number(ys);
  const m = Number(ms);
  const py = m === 1 ? y - 1 : y;
  const pm = m === 1 ? 12 : m - 1;
  const last = lastDayOfMonth(py, pm);
  return {
    periodKey: `${py}-${String(pm).padStart(2, "0")}`,
    periodFrom: `${py}-${String(pm).padStart(2, "0")}-01`,
    periodTo: `${py}-${String(pm).padStart(2, "0")}-${String(last).padStart(2, "0")}`,
    dueDate,
  };
}

/** Période e-facture : année civile de l’échéance réception (aligné Rust). */
export function einvoicePeriodForDue(dueDate: string): Ca3PeriodInfo {
  const y = Number(dueDate.slice(0, 4));
  return {
    periodKey: `einvoice-${y}`,
    periodFrom: `${y}-01-01`,
    periodTo: `${y}-12-31`,
    dueDate,
  };
}

export function ca3PeriodForDue(
  dueDate: string,
  vatRegime: string,
): Ca3PeriodInfo {
  const [ys, ms] = dueDate.split("-");
  const y = Number(ys);
  const m = Number(ms);
  const regime = vatRegime.toLowerCase();
  if (regime.includes("trimest")) {
    let qy = y;
    let qStartM: number;
    let qNum: number;
    if (m >= 1 && m <= 3) {
      qy = y - 1;
      qStartM = 10;
      qNum = 4;
    } else if (m >= 4 && m <= 6) {
      qStartM = 1;
      qNum = 1;
    } else if (m >= 7 && m <= 9) {
      qStartM = 4;
      qNum = 2;
    } else {
      qStartM = 7;
      qNum = 3;
    }
    const qEndM = qStartM + 2;
    const last = lastDayOfMonth(qy, qEndM);
    return {
      periodKey: `${qy}-Q${qNum}`,
      periodFrom: `${qy}-${String(qStartM).padStart(2, "0")}-01`,
      periodTo: `${qy}-${String(qEndM).padStart(2, "0")}-${String(last).padStart(2, "0")}`,
      dueDate,
    };
  }
  const py = m === 1 ? y - 1 : y;
  const pm = m === 1 ? 12 : m - 1;
  const last = lastDayOfMonth(py, pm);
  return {
    periodKey: `${py}-${String(pm).padStart(2, "0")}`,
    periodFrom: `${py}-${String(pm).padStart(2, "0")}-01`,
    periodTo: `${py}-${String(pm).padStart(2, "0")}-${String(last).padStart(2, "0")}`,
    dueDate,
  };
}

/**
 * Construit la liste d’échéances à afficher.
 * Les dates sont indicatives (pas de calendrier fiscal officiel ni jours fériés).
 */
export function buildDeadlines(input: DeadlineInput): DeadlineItem[] {
  const { today, fiscalYearEnd, vatRegime, cfeEnabled, cvaeEnabled } = input;
  const items: DeadlineItem[] = [];
  const regime = vatRegime.toLowerCase();

  if (regime.includes("franchise")) {
    items.push({
      id: "tva-franchise",
      kind: "tva",
      title: "TVA — franchise en base",
      dueDate: fiscalYearEnd,
      detail:
        "Sous franchise, vous ne facturez pas de TVA. Surveillez le seuil de chiffre d’affaires.",
      severity: "info",
    });
  } else if (regime.includes("trimest")) {
    const due = nextQuarterlyVatDue(today);
    items.push({
      id: `tva-ca3-q-${due}`,
      kind: "tva",
      title: "Déclaration TVA (CA3 trimestrielle)",
      dueDate: due,
      detail:
        "Préparez le brouillon dans TVA & tiers, puis déclarez sur impots.gouv.fr.",
      severity: severityFor(today, due),
    });
  } else {
    // défaut : mensuel / réel
    const due = nextMonthlyVatDue(today);
    items.push({
      id: `tva-ca3-m-${due}`,
      kind: "tva",
      title: "Déclaration TVA (CA3 mensuelle)",
      dueDate: due,
      detail:
        "Échéance indicative au 19. Relisez le brouillon CA3 avant envoi.",
      severity: severityFor(today, due),
    });
  }

  const dsnDue = nextMonthlyDsnDue(today);
  items.push({
    id: `dsn-m-${dsnDue}`,
    kind: "dsn",
    title: "DSN mensuelle (export assisté)",
    dueDate: dsnDue,
    detail:
      "Préparez l’export DSN-oriented depuis Paie (bulletins validés). Dépôt net-entreprises = hors app.",
    severity: severityFor(today, dsnDue),
  });

  const fyEnd = parseYmd(fiscalYearEnd);
  const agDue = formatYmd(addMonths(fyEnd, 6)); // AG dans les 6 mois
  const depotDue = formatYmd(addMonths(fyEnd, 7)); // dépôt ~1 mois après AG max

  items.push({
    id: `cloture-${fiscalYearEnd}`,
    kind: "cloture",
    title: "Clôture de l’exercice",
    dueDate: fiscalYearEnd,
    detail:
      "Passez la checklist Clôture & FEC une fois les écritures à jour.",
    severity: severityFor(today, fiscalYearEnd),
  });

  items.push({
    id: `ag-${agDue}`,
    kind: "ag",
    title: "Assemblée d’approbation des comptes",
    dueDate: agDue,
    detail:
      "En principe dans les 6 mois suivant la clôture. Faites valider le bilan.",
    severity: severityFor(today, agDue),
  });

  items.push({
    id: `depot-${depotDue}`,
    kind: "depot",
    title: "Dépôt des comptes au greffe",
    dueDate: depotDue,
    detail:
      "Dépôt du bilan / compte de résultat / annexe (souvent via guichet unique).",
    severity: severityFor(today, depotDue),
  });

  // Calendrier e-facture indicatif (paramétrable dans Ma SAS — non juridique)
  const receiveDue = `${parseYmd(today).getFullYear()}-09-01`;
  items.push({
    id: `einvoice-receive-${receiveDue}`,
    kind: "einvoice",
    title: "E-facture — phase réception (indicatif)",
    dueDate: receiveDue,
    detail:
      "Préparez imports CII/UBL et la file inbound. Dates ajustables dans Ma SAS ; SasCompta n’est pas une PDP.",
    severity: severityFor(today, receiveDue),
  });

  const isDue = nextIsAcompteDue(today);
  items.push({
    id: `is-acompte-${isDue}`,
    kind: "is",
    title: "Acompte IS (estimation simplifiée)",
    dueDate: isDue,
    detail:
      "Dossier local : résultat comptable → IS PME indicatif (15 % / 25 %). Paiement = HITL hors app.",
    severity: severityFor(today, isDue),
  });

  const liasseDue = liasseDueForFyEnd(fiscalYearEnd);
  items.push({
    id: `liasse-${liasseDue}`,
    kind: "liasse",
    title: "Liasse / solde IS (brouillon orienté)",
    dueDate: liasseDue,
    detail:
      "Synthèse annuelle locale (CR + IS estimé). Pas une liasse 2065 certifiée — dépôt = HITL / EC.",
    severity: severityFor(today, liasseDue),
  });

  if (cfeEnabled) {
    const cfeDue = nextCfeDue(today);
    items.push({
      id: `cfe-${cfeDue}`,
      kind: "cfe",
      title: "CFE (avis / paiement)",
      dueDate: cfeDue,
      detail:
        "Dossier local — reportez le montant de l’avis. Paiement = HITL hors app.",
      severity: severityFor(today, cfeDue),
    });
  }

  if (cvaeEnabled) {
    const cvaeDue = nextCvaeDue(today);
    items.push({
      id: `cvae-${cvaeDue}`,
      kind: "cvae",
      title: "CVAE (acompte / solde)",
      dueDate: cvaeDue,
      detail:
        "Dossier local si CVAE activée (Ma SAS). Pas de calcul auto — paiement HITL.",
      severity: severityFor(today, cvaeDue),
    });
  }

  return items.sort((a, b) => a.dueDate.localeCompare(b.dueDate));
}

export function urgentDeadlines(items: DeadlineItem[]): DeadlineItem[] {
  return items.filter((i) => i.severity === "soon" || i.severity === "overdue");
}

export function formatDueLabel(today: string, due: string): string {
  const d = daysBetween(today, due);
  if (d === 0) return "aujourd’hui";
  if (d === 1) return "demain";
  if (d < 0) return `en retard de ${Math.abs(d)} j`;
  return `dans ${d} j`;
}
