import { useEffect, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { PageChrome } from "../components/PageChrome";
import { api } from "../lib/api";
import { formatEuros, parseEurosToCents } from "../lib/money";
import { isTauriRuntime } from "../lib/updater";
import type {
  BankBalanceEcart,
  BankMatchCandidate,
  BankPendingMovement,
  BankReconciliationSnapshot,
  Organization,
  SepaOutboundRun,
} from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

function previewSnapshot(): BankReconciliationSnapshot {
  return {
    bankAccount: "512",
    ledgerDebitCents: 45_000_00,
    ledgerCreditCents: 12_000_00,
    ledgerBalanceCents: 33_000_00,
    pendingBankImports: 1,
    openMatchCandidates: 2,
    sepaRunsCount: 0,
    pendingBankMovements: 3,
    openBalanceEcarts: 1,
    primaryBalanceEcartCents: 12_34,
    primaryStatementBalanceCents: 33_012_34,
    notes: "Aperçu — instantané 512 vs file relevés OFX/CSV + écart solde HITL.",
  };
}

function previewEcarts(): BankBalanceEcart[] {
  return [
    {
      documentImportId: 42,
      sourceFileName: "releve-avril.ofx",
      importStatus: "pending_review",
      bankAccount: "512",
      statementBalanceCents: 33_012_34,
      statementBalanceDate: "2026-04-30",
      ledgerBalanceCents: 33_000_00,
      ecartCents: 12_34,
      pendingMovements: 2,
    },
  ];
}

function previewCandidates(): BankMatchCandidate[] {
  return [
    {
      documentImportId: 42,
      sourceFileName: "releve-avril.ofx",
      amountCents: 1_200_00,
      bankDirection: "credit",
      issueDate: "2026-04-15",
      invoiceId: 7,
      invoiceNumber: "F2026-0012",
      invoiceRemainingCents: 1_200_00,
      thirdPartyId: 2,
      thirdPartyCode: "C001",
      thirdPartyName: "Client Gamma",
      confidence: "high",
      partyMatched: true,
      movementIndex: 0,
      movementLabel: "Client Gamma — Facture F2026-0012",
    },
    {
      documentImportId: 42,
      sourceFileName: "releve-avril.ofx",
      amountCents: 89_99,
      bankDirection: "credit",
      issueDate: "2026-04-20",
      invoiceId: 8,
      invoiceNumber: "F2026-0018",
      invoiceRemainingCents: 89_99,
      thirdPartyId: 3,
      thirdPartyCode: "C002",
      thirdPartyName: "Autre client",
      confidence: "medium",
      partyMatched: false,
      movementIndex: 2,
      movementLabel: "Autre client",
    },
  ];
}

function previewPendingMovements(): BankPendingMovement[] {
  return [
    {
      documentImportId: 42,
      sourceFileName: "releve-avril.ofx",
      movementIndex: 1,
      amountCents: 12_34,
      bankDirection: "debit",
      movementDate: "2026-04-16",
      movementLabel: "URSSAF cotisations",
      status: "pending",
      hasMatchCandidate: false,
    },
    {
      documentImportId: 42,
      sourceFileName: "releve-avril.ofx",
      movementIndex: 3,
      amountCents: 5_00,
      bankDirection: "debit",
      movementDate: "2026-04-18",
      movementLabel: "Frais carte",
      status: "ignored",
      ignoreReason: "Frais hors facture client",
      hasMatchCandidate: false,
    },
  ];
}

interface Props {
  organization: Organization;
}

export function BankScreen({ organization }: Props) {
  const [snap, setSnap] = useState<BankReconciliationSnapshot | null>(null);
  const [candidates, setCandidates] = useState<BankMatchCandidate[]>([]);
  const [pendingMvts, setPendingMvts] = useState<BankPendingMovement[]>([]);
  const [ecarts, setEcarts] = useState<BankBalanceEcart[]>([]);
  const [runs, setRuns] = useState<SepaOutboundRun[]>([]);
  const [hints, setHints] = useState<Record<string, unknown>[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [creditorName, setCreditorName] = useState("");
  const [creditorIban, setCreditorIban] = useState("");
  const [creditorBic, setCreditorBic] = useState("");
  const [amountEur, setAmountEur] = useState("");
  const [remittance, setRemittance] = useState("");
  const [execDate, setExecDate] = useState(
    () => new Date().toISOString().slice(0, 10),
  );
  const [hitl, setHitl] = useState(false);

  async function refresh() {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setSnap(previewSnapshot());
      setCandidates(previewCandidates());
      setPendingMvts(previewPendingMovements());
      setEcarts(previewEcarts());
      setRuns([]);
      setHints([]);
      return;
    }
    try {
      const [s, c, m, e, r, h] = await Promise.all([
        api.bankReconciliationSnapshot(),
        api.listBankMatchCandidates(),
        api.listPendingBankMovements(),
        api.listBankBalanceEcarts(),
        api.listSepaRuns(),
        api.listSepaPayablesHint(),
      ]);
      setSnap(s);
      setCandidates(c);
      setPendingMvts(m);
      setEcarts(e);
      setRuns(r);
      setHints(h);
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    void refresh();
  }, []);

  async function onIgnoreMovement(m: BankPendingMovement) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        `Ignore aperçu : relevé #${m.documentImportId} mvt #${m.movementIndex}`,
      );
      setPendingMvts((prev) =>
        prev.map((x) =>
          x.documentImportId === m.documentImportId &&
          x.movementIndex === m.movementIndex
            ? { ...x, status: "ignored", ignoreReason: "Aperçu HITL" }
            : x,
        ),
      );
      return;
    }
    const reason = window.prompt(
      "Motif d’ignore (optionnel) — aucun post ledger :",
      m.movementLabel ?? "",
    );
    if (reason === null) return;
    setBusy(true);
    setError(null);
    try {
      const res = await api.ignoreBankMovement(
        m.documentImportId,
        m.movementIndex,
        reason.trim() || null,
      );
      const pendingBit = res.importStillPending
        ? " Relevé encore en revue."
        : " Relevé confirmé (plus de mouvements pending).";
      setStatus(
        `Mouvement #${res.movementIndex} ignoré (HITL, 0 écriture).${pendingBit}`,
      );
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onRestoreMovement(m: BankPendingMovement) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(`Restore aperçu : mvt #${m.movementIndex}`);
      setPendingMvts((prev) =>
        prev.map((x) =>
          x.documentImportId === m.documentImportId &&
          x.movementIndex === m.movementIndex
            ? { ...x, status: "pending", ignoreReason: null }
            : x,
        ),
      );
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await api.restoreBankMovement(
        m.documentImportId,
        m.movementIndex,
      );
      setStatus(`Mouvement #${res.movementIndex} remis en pending.`);
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onAcceptMatch(c: BankMatchCandidate) {
    if (PREVIEW || !isTauriRuntime()) {
      setStatus(
        `Match aperçu : relevé #${c.documentImportId} → ${c.invoiceNumber ?? c.invoiceId}`,
      );
      setCandidates((prev) =>
        prev.filter(
          (x) =>
            !(
              x.documentImportId === c.documentImportId &&
              x.invoiceId === c.invoiceId
            ),
        ),
      );
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await api.applyBankMatch(
        c.documentImportId,
        c.invoiceId,
        c.movementIndex ?? null,
      );
      const pendingBit = res.importStillPending
        ? " Relevé encore en revue (autres mouvements)."
        : "";
      setStatus(
        `Lettré : BQ #${res.entryId} + paiement ${formatEuros(res.payment.amountCents)} sur facture #${res.invoiceId}.${pendingBit}`,
      );
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onExportSepa() {
    const cents = parseEurosToCents(amountEur);
    if (cents <= 0) {
      setError("Montant SEPA invalide.");
      return;
    }
    if (!creditorName.trim() || !creditorIban.trim()) {
      setError("Nom et IBAN créditeur requis.");
      return;
    }
    if (!hitl) {
      setError("Confirmation HITL obligatoire avant export SEPA.");
      return;
    }
    if (PREVIEW || !isTauriRuntime()) {
      setStatus("Export SEPA (aperçu) — fichier pain.001 disponible en bureau.");
      return;
    }
    const path = await save({
      defaultPath: `sepa-${execDate || "export"}.xml`,
      filters: [{ name: "SEPA XML", extensions: ["xml"] }],
    });
    if (!path) return;
    setBusy(true);
    setError(null);
    try {
      const run = await api.exportSepaCreditTransfer({
        creditorName: creditorName.trim(),
        creditorIban: creditorIban.trim(),
        creditorBic: creditorBic.trim() || null,
        amountCents: cents,
        remittance: remittance.trim() || null,
        executionDate: execDate || null,
        outputPath: String(path),
        hitlConfirmed: true,
        invoiceId: null,
      });
      setStatus(`SEPA exporté (HITL) : ${run.payloadPath}`);
      setHitl(false);
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <PageChrome
      className="panel"
      header={
        <header className="panel-head">
          <div>
            <h1>Banque</h1>
            <p className="muted">
              Lettrage relevés OFX/CSV ↔ factures, ignore HITL des mouvements hors
              facture, rapprochement solde 512, export SEPA pain.001 — toujours
              HITL, jamais auto. Debiteur : {organization.name}
              {organization.iban ? ` · ${organization.iban}` : " · IBAN Ma SAS manquant"}.
            </p>
          </div>
          <button type="button" className="btn" disabled={busy} onClick={() => void refresh()}>
            Actualiser
          </button>
        </header>
      }
    >
      {error && <p className="error">{error}</p>}
      {status && <p className="ok">{status}</p>}

      {snap && (
        <section className="stack gap">
          <h2>Instantané 512</h2>
          <p className="muted">{snap.notes}</p>
          <ul className="plain-list">
            <li>
              Solde ledger {snap.bankAccount} :{" "}
              <strong>{formatEuros(snap.ledgerBalanceCents)}</strong> (D{" "}
              {formatEuros(snap.ledgerDebitCents)} / C{" "}
              {formatEuros(snap.ledgerCreditCents)})
            </li>
            <li>Relevés en revue : {snap.pendingBankImports}</li>
            <li>
              Mouvements pending : {snap.pendingBankMovements ?? "—"}
            </li>
            <li>Candidats de lettrage : {snap.openMatchCandidates}</li>
            <li>
              Écarts solde relevé : {snap.openBalanceEcarts ?? 0}
              {snap.primaryBalanceEcartCents != null
                ? ` · principal ${formatEuros(snap.primaryBalanceEcartCents)}`
                : ""}
            </li>
            <li>Exports SEPA : {snap.sepaRunsCount}</li>
          </ul>
        </section>
      )}

      <section className="stack gap">
        <h2>Rapprochement solde (HITL)</h2>
        <p className="muted">
          Solde de clôture OFX/CSV vs ledger 512 (ou compte configuré sur le
          relevé) — détection seule, aucun auto-post.
        </p>
        {ecarts.length === 0 ? (
          <p className="muted">Aucun écart solde détecté.</p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>Relevé</th>
                <th>Compte</th>
                <th>Solde relevé</th>
                <th>Solde ledger</th>
                <th>Écart</th>
                <th>As-of</th>
              </tr>
            </thead>
            <tbody>
              {ecarts.map((e) => (
                <tr key={e.documentImportId}>
                  <td>
                    {e.sourceFileName}
                    <br />
                    <span className="muted">
                      #{e.documentImportId} · {e.importStatus}
                      {e.pendingMovements > 0
                        ? ` · ${e.pendingMovements} mvt pending`
                        : ""}
                    </span>
                  </td>
                  <td>{e.bankAccount}</td>
                  <td>{formatEuros(e.statementBalanceCents)}</td>
                  <td>{formatEuros(e.ledgerBalanceCents)}</td>
                  <td>
                    <strong>{formatEuros(e.ecartCents)}</strong>
                  </td>
                  <td>{e.statementBalanceDate ?? "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="stack gap">
        <h2>Propositions de lettrage</h2>
        {candidates.length === 0 ? (
          <p className="muted">
            Aucun match exact montant mouvement pending ↔ reste dû facture.
          </p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>Relevé / mouvement</th>
                <th>Facture</th>
                <th>Client</th>
                <th>Montant</th>
                <th>Confiance</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {candidates.map((c) => (
                <tr
                  key={`${c.documentImportId}-${c.movementIndex ?? "x"}-${c.invoiceId}`}
                >
                  <td>
                    {c.sourceFileName}
                    {c.movementIndex != null ? (
                      <>
                        <br />
                        <span className="muted">
                          mvt #{c.movementIndex}
                          {c.movementLabel ? ` — ${c.movementLabel}` : ""}
                        </span>
                      </>
                    ) : null}
                  </td>
                  <td>{c.invoiceNumber ?? `#${c.invoiceId}`}</td>
                  <td>
                    {c.thirdPartyCode} — {c.thirdPartyName}
                  </td>
                  <td>{formatEuros(c.amountCents)}</td>
                  <td>
                    {c.confidence}
                    {c.partyMatched ? " · tiers OK" : ""}
                  </td>
                  <td>
                    <button
                      type="button"
                      className="btn primary"
                      disabled={busy}
                      onClick={() => void onAcceptMatch(c)}
                    >
                      Lettrer (HITL)
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="stack gap">
        <h2>Mouvements à traiter (ignore HITL)</h2>
        <p className="muted">
          Frais, prélèvements, virements sans facture client : ignorer retire le
          mouvement de la file — <strong>aucun</strong> post ledger. Quand plus
          aucun pending, le relevé se confirme.
        </p>
        {pendingMvts.length === 0 ? (
          <p className="muted">Aucun mouvement pending / ignoré en revue.</p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>Relevé / mouvement</th>
                <th>Sens</th>
                <th>Montant</th>
                <th>Statut</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {pendingMvts.map((m) => (
                <tr key={`${m.documentImportId}-${m.movementIndex}`}>
                  <td>
                    {m.sourceFileName}
                    <br />
                    <span className="muted">
                      mvt #{m.movementIndex}
                      {m.movementDate ? ` · ${m.movementDate}` : ""}
                      {m.movementLabel ? ` — ${m.movementLabel}` : ""}
                    </span>
                  </td>
                  <td>
                    {m.bankDirection === "credit" ? "entrée" : "sortie"}
                  </td>
                  <td>{formatEuros(m.amountCents)}</td>
                  <td>
                    {m.status}
                    {m.hasMatchCandidate ? " · candidat lettrage" : ""}
                    {m.ignoreReason ? (
                      <>
                        <br />
                        <span className="muted">{m.ignoreReason}</span>
                      </>
                    ) : null}
                  </td>
                  <td>
                    {m.status === "pending" ? (
                      <button
                        type="button"
                        className="btn"
                        disabled={busy}
                        onClick={() => void onIgnoreMovement(m)}
                      >
                        Ignorer (HITL)
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="btn"
                        disabled={busy}
                        onClick={() => void onRestoreMovement(m)}
                      >
                        Remettre pending
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="stack gap">
        <h2>Export SEPA sortant</h2>
        <p className="muted">
          Fichier local pain.001.001.03 — confirmation humaine obligatoire. Aucun
          envoi réseau.
        </p>
        {hints.length > 0 && (
          <div className="stack stack-tight">
            <p className="muted small">
              Soldes 401 suggérés — clic pour préremplir (HITL obligatoire, jamais
              auto-pay) :
            </p>
            <div className="btn-row wrap">
              {hints.slice(0, 6).map((h) => {
                const id = Number(h.thirdPartyId ?? 0);
                const name = String(h.thirdPartyName ?? "");
                const cents = Number(h.payableCents ?? 0);
                const iban = h.creditorIban
                  ? String(h.creditorIban)
                  : "";
                const bic = h.creditorBic ? String(h.creditorBic) : "";
                return (
                  <button
                    key={id || name}
                    type="button"
                    className="ghost"
                    disabled={busy}
                    title={
                      iban
                        ? `Préremplir ${name} · ${iban}`
                        : `Préremplir ${name} (IBAN à saisir)`
                    }
                    onClick={() => {
                      setCreditorName(name);
                      setCreditorIban(iban);
                      setCreditorBic(bic);
                      setAmountEur((cents / 100).toFixed(2).replace(".", ","));
                      setRemittance(
                        `Règlement ${String(h.thirdPartyCode ?? name)}`,
                      );
                      setHitl(false);
                      setStatus(
                        iban
                          ? `Prérempli depuis ${name} (IBAN tiers) — confirmez HITL avant export.`
                          : `Prérempli depuis ${name} — saisissez l’IBAN, puis confirmez HITL.`,
                      );
                    }}
                  >
                    {name} ({formatEuros(cents)}
                    {iban ? " · IBAN" : ""})
                  </button>
                );
              })}
            </div>
          </div>
        )}
        <div className="form-grid">
          <label>
            Créditeur
            <input
              value={creditorName}
              onChange={(e) => setCreditorName(e.target.value)}
              placeholder="URSSAF / fournisseur"
            />
          </label>
          <label>
            IBAN
            <input
              value={creditorIban}
              onChange={(e) => setCreditorIban(e.target.value)}
              placeholder="FR76…"
            />
          </label>
          <label>
            BIC
            <input
              value={creditorBic}
              onChange={(e) => setCreditorBic(e.target.value)}
              placeholder="optionnel"
            />
          </label>
          <label>
            Montant (€)
            <input
              value={amountEur}
              onChange={(e) => setAmountEur(e.target.value)}
              placeholder="123,45"
            />
          </label>
          <label>
            Date d’exécution
            <input
              type="date"
              value={execDate}
              onChange={(e) => setExecDate(e.target.value)}
            />
          </label>
          <label>
            Libellé
            <input
              value={remittance}
              onChange={(e) => setRemittance(e.target.value)}
              placeholder="Cotisations / facture…"
            />
          </label>
        </div>
        <label className="check-row">
          <input
            type="checkbox"
            checked={hitl}
            onChange={(e) => setHitl(e.target.checked)}
          />
          Je confirme l’export SEPA (HITL) — fichier local uniquement
        </label>
        <button
          type="button"
          className="btn primary"
          disabled={busy || !hitl}
          onClick={() => void onExportSepa()}
        >
          Exporter pain.001
        </button>
      </section>

      <section className="stack gap">
        <h2>Historique SEPA</h2>
        {runs.length === 0 ? (
          <p className="muted">Aucun export pour l’instant.</p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>Date</th>
                <th>Créditeur</th>
                <th>Montant</th>
                <th>Fichier</th>
                <th>HITL</th>
              </tr>
            </thead>
            <tbody>
              {runs.map((r) => (
                <tr key={r.id}>
                  <td>{r.executionDate}</td>
                  <td>
                    {r.creditorName}
                    <br />
                    <span className="muted">{r.creditorIban}</span>
                  </td>
                  <td>{formatEuros(r.amountCents)}</td>
                  <td className="muted">{r.payloadPath}</td>
                  <td>{r.hitlConfirmed ? "oui" : "non"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </PageChrome>
  );
}
