import { describe, expect, it } from "vitest";
import {
  createActionLabel,
  DEFAULT_CUSTOMER_CODE,
  DEFAULT_CUSTOMER_NAME,
  excludeWorkspaceSelfCustomers,
  partyMatchesOrganization,
  submitActionLabel,
  suggestThirdPartyCode,
  toCreateThirdPartyInput,
  validateCreateThirdParty,
} from "./thirdParty";

const org3psi = {
  name: "3PSI",
  siren: "933627960",
  siret: "93362796000018",
};

describe("thirdParty helpers", () => {
  it("expose le client défaut Atlantique", () => {
    expect(DEFAULT_CUSTOMER_NAME).toMatch(/Atlantique Automatisme Incendie/i);
    expect(DEFAULT_CUSTOMER_CODE).toBe("CAAI");
  });

  it("suggère le prochain code client / fournisseur", () => {
    expect(suggestThirdPartyCode([], "customer")).toBe("C001");
    expect(
      suggestThirdPartyCode(
        [
          { code: "C001", kind: "customer" },
          { code: "C002", kind: "customer" },
          { code: "F001", kind: "supplier" },
        ],
        "customer",
      ),
    ).toBe("C003");
    expect(
      suggestThirdPartyCode([{ code: "F009", kind: "supplier" }], "supplier"),
    ).toBe("F010");
  });

  it("valide SIREN/SIRET et e-mail", () => {
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "Acme",
        kind: "customer",
        siret: "",
        email: "",
      }),
    ).toBeNull();
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "Acme",
        kind: "customer",
        siret: "123 456 782",
        email: "",
      }),
    ).toBeNull();
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "Acme",
        kind: "customer",
        siret: "12345678200045",
        email: "a@b.fr",
      }),
    ).toBeNull();
    expect(
      validateCreateThirdParty({
        code: "",
        name: "Acme",
        kind: "customer",
        siret: "",
        email: "",
      }),
    ).toMatch(/code/i);
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "A",
        kind: "customer",
        siret: "",
        email: "",
      }),
    ).toMatch(/raison sociale/i);
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "Acme",
        kind: "customer",
        siret: "12345",
        email: "",
      }),
    ).toMatch(/SIREN|SIRET/);
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "Acme",
        kind: "customer",
        siret: "",
        email: "pas-un-mail",
      }),
    ).toMatch(/e-mail/i);
  });

  it("sépare libellé d’ouverture et d’action Créer", () => {
    expect(createActionLabel("customer")).toBe("Nouveau client");
    expect(submitActionLabel("customer")).toBe("Créer le client");
    expect(submitActionLabel("supplier")).toBe("Créer le fournisseur");
    expect(submitActionLabel("any")).toBe("Créer le tiers");
  });

  it("normalise l’entrée API", () => {
    expect(
      toCreateThirdPartyInput({
        code: " C003 ",
        name: "  Gamma SAS ",
        kind: "customer",
        siret: "123 456 782 00045",
        email: " contact@gamma.fr ",
        address: " 12 rue du Port, 75001 Paris ",
        routingId: " ",
        iban: " FR76 3000 6000 0112 3456 7890 189 ",
        bic: " agrifrpp ",
      }),
    ).toEqual({
      code: "C003",
      name: "Gamma SAS",
      kind: "customer",
      siret: "12345678200045",
      email: "contact@gamma.fr",
      address: "12 rue du Port, 75001 Paris",
      routingId: null,
      iban: "FR7630006000011234567890189",
      bic: "AGRIFRPP",
    });
  });

  it("refuse Ma SAS / 3PSI comme client (nom ou SIRET)", () => {
    expect(
      partyMatchesOrganization(org3psi, "3PSI SAS", null),
    ).toBe(true);
    expect(
      partyMatchesOrganization(org3psi, "Autre", "93362796000018"),
    ).toBe(true);
    expect(
      partyMatchesOrganization(org3psi, "Client Gamma", "12345678200045"),
    ).toBe(false);
    expect(
      validateCreateThirdParty({
        code: "C003",
        name: "3PSI",
        kind: "customer",
        siret: "",
        email: "",
        organization: org3psi,
      }),
    ).toMatch(/Ma SAS|client/i);
    expect(
      validateCreateThirdParty({
        code: "F003",
        name: "3PSI",
        kind: "supplier",
        siret: "",
        email: "",
        organization: org3psi,
      }),
    ).toBeNull();
    const filtered = excludeWorkspaceSelfCustomers(
      [
        {
          kind: "customer" as const,
          name: "3PSI",
          siret: "93362796000018",
        },
        {
          kind: "customer" as const,
          name: "Client Gamma",
          siret: null,
        },
        {
          kind: "supplier" as const,
          name: "3PSI",
          siret: "93362796000018",
        },
      ],
      org3psi,
    );
    expect(filtered).toHaveLength(2);
    expect(filtered.map((t) => t.name)).toEqual(["Client Gamma", "3PSI"]);
  });
});
