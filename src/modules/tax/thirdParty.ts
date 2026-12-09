import type {
  CreateThirdPartyInput,
  Organization,
  ThirdParty,
  UpdateThirdPartyInput,
} from "../../lib/types";

export type ThirdPartyKind = "customer" | "supplier";

/** Client par défaut si la facture ne permet pas de reconnaître le tiers. */
export const DEFAULT_CUSTOMER_NAME = "Atlantique Automatisme Incendie";
/** Code réservé côté workspace (migration / ensure). */
export const DEFAULT_CUSTOMER_CODE = "CAAI";

/** Chiffres seuls (SIREN/SIRET). */
export function digitsOnly(value: string): string {
  return value.replace(/\D/g, "");
}

/** Raison sociale normalisée pour comparer Ma SAS vs un tiers. */
export function normalizePartyName(value: string): string {
  let out = value.trim().toLowerCase().replace(/\s+/g, " ");
  for (const suf of [" sasu", " sas", " sarl", " eurl", " sci", " sa"]) {
    if (out.endsWith(suf) && out.length > suf.length + 1) {
      out = out.slice(0, -suf.length).trimEnd();
      break;
    }
  }
  return out;
}

/** Match SIRET/SIREN ou raison sociale contre la société du workspace. */
export function partyMatchesOrganization(
  org: Pick<Organization, "name" | "siren" | "siret">,
  name?: string | null,
  siret?: string | null,
): boolean {
  const partyDigits = siret ? digitsOnly(siret) : "";
  const siren = digitsOnly(org.siren);
  if (partyDigits.length >= 9 && siren.length === 9 && partyDigits.startsWith(siren)) {
    return true;
  }
  if (org.siret) {
    const orgDigits = digitsOnly(org.siret);
    if (
      partyDigits &&
      orgDigits &&
      (partyDigits === orgDigits ||
        (partyDigits.length >= 9 &&
          orgDigits.length >= 9 &&
          partyDigits.slice(0, 9) === orgDigits.slice(0, 9)))
    ) {
      return true;
    }
  }
  if (name) {
    const a = normalizePartyName(name);
    const b = normalizePartyName(org.name);
    if (a.length >= 2 && a === b) return true;
  }
  return false;
}

/** Client = société du workspace (« moi ») — à exclure des listes. */
export function isWorkspaceSelfCustomer(
  org: Pick<Organization, "name" | "siren" | "siret"> | null | undefined,
  tp: Pick<ThirdParty, "kind" | "name" | "siret">,
): boolean {
  if (!org || tp.kind !== "customer") return false;
  return partyMatchesOrganization(org, tp.name, tp.siret);
}

export function excludeWorkspaceSelfCustomers<T extends Pick<ThirdParty, "kind" | "name" | "siret">>(
  tiers: T[],
  org: Pick<Organization, "name" | "siren" | "siret"> | null | undefined,
): T[] {
  if (!org) return tiers;
  return tiers.filter((t) => !isWorkspaceSelfCustomer(org, t));
}

export function kindLabel(kind: ThirdPartyKind): string {
  return kind === "customer" ? "Client" : "Fournisseur";
}

export function createActionLabel(kind: ThirdPartyKind | "any"): string {
  if (kind === "customer") return "Nouveau client";
  if (kind === "supplier") return "Nouveau fournisseur";
  return "Nouveau tiers";
}

/** Primary action inside the create modal (not the opener). */
export function submitActionLabel(kind: ThirdPartyKind | "any"): string {
  if (kind === "customer") return "Créer le client";
  if (kind === "supplier") return "Créer le fournisseur";
  return "Créer le tiers";
}

export function modalTitle(kind: ThirdPartyKind | "any"): string {
  if (kind === "customer") return "Nouveau client";
  if (kind === "supplier") return "Nouveau fournisseur";
  return "Nouveau tiers";
}

/** Suggest next C001 / F001 style code from existing tiers. */
export function suggestThirdPartyCode(
  existing: Pick<ThirdParty, "code" | "kind">[],
  kind: ThirdPartyKind,
): string {
  const prefix = kind === "customer" ? "C" : "F";
  let max = 0;
  const re = new RegExp(`^${prefix}(\\d+)$`, "i");
  for (const t of existing) {
    const m = t.code.trim().match(re);
    if (m) {
      max = Math.max(max, Number(m[1]));
    }
  }
  return `${prefix}${String(max + 1).padStart(3, "0")}`;
}

export function validateCreateThirdParty(input: {
  code: string;
  name: string;
  kind: string;
  siret: string;
  email: string;
  organization?: Pick<Organization, "name" | "siren" | "siret"> | null;
}): string | null {
  if (!input.code.trim()) {
    return "Indiquez un code tiers (ex. C003).";
  }
  if (input.name.trim().length < 2) {
    return "Indiquez la raison sociale ou le nom (au moins 2 caractères).";
  }
  if (input.kind !== "customer" && input.kind !== "supplier") {
    return "Type de tiers invalide.";
  }
  const id = digitsOnly(input.siret);
  if (id && id.length !== 9 && id.length !== 14) {
    return "SIREN (9 chiffres) ou SIRET (14 chiffres), sinon laissez vide.";
  }
  const email = input.email.trim();
  if (email && !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email)) {
    return "Adresse e-mail invalide.";
  }
  if (
    input.kind === "customer" &&
    input.organization &&
    partyMatchesOrganization(input.organization, input.name, input.siret)
  ) {
    return "La société du workspace (Ma SAS) ne peut pas être un client — c’est vous.";
  }
  return null;
}

function normalizeIbanOrBic(value: string): string | null {
  const cleaned = value.replace(/[^a-zA-Z0-9]/g, "").toUpperCase();
  return cleaned || null;
}

export function toCreateThirdPartyInput(form: {
  code: string;
  name: string;
  kind: ThirdPartyKind;
  siret: string;
  email: string;
  address: string;
  routingId: string;
  iban: string;
  bic: string;
}): CreateThirdPartyInput {
  const siret = digitsOnly(form.siret) || null;
  const email = form.email.trim() || null;
  const address = form.address.trim() || null;
  const routingId = form.routingId.trim() || null;
  return {
    code: form.code.trim(),
    name: form.name.trim(),
    kind: form.kind,
    siret,
    email,
    address,
    routingId,
    iban: normalizeIbanOrBic(form.iban),
    bic: normalizeIbanOrBic(form.bic),
  };
}

export function toUpdateThirdPartyInput(form: {
  name: string;
  active: boolean;
  siret: string;
  email: string;
  address: string;
  routingId: string;
  iban: string;
  bic: string;
}): UpdateThirdPartyInput {
  return {
    name: form.name.trim(),
    active: form.active,
    siret: digitsOnly(form.siret) || null,
    email: form.email.trim() || null,
    address: form.address.trim() || null,
    routingId: form.routingId.trim() || null,
    iban: normalizeIbanOrBic(form.iban),
    bic: normalizeIbanOrBic(form.bic),
  };
}

export function editModalTitle(kind: ThirdPartyKind | "any"): string {
  if (kind === "customer") return "Modifier le client";
  if (kind === "supplier") return "Modifier le fournisseur";
  return "Modifier le tiers";
}
