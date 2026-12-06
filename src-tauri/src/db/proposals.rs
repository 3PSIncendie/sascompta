//! Phase A — Inbox de propositions + niveaux d’autonomie L0–L2.
//!
//! Les automations existantes (import → ACH, post VTE, OD paie, relances, deadlines,
//! anomalies d’intégrité) sont exposées comme `Proposal` persistées. Défaut L1 :
//! zéro écriture / envoi sans OK. L2 n’auto-applique que le faible risque listé
//! (jamais si confiance OCR basse ; jamais de paiement).

use super::{bank, billing, declarations, documents, hr, ledger, statements, DbResult};
use crate::models::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const AUTONOMY_META_KEY: &str = "autonomy_level";
const DEFAULT_AUTONOMY: &str = "L1";

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn today_ymd() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

pub fn migrate_proposals(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS proposal (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            type TEXT NOT NULL,
            title TEXT NOT NULL,
            rationale TEXT NOT NULL,
            rationale_detail TEXT,
            impact_json TEXT NOT NULL DEFAULT '{}',
            confidence TEXT NOT NULL
                CHECK (confidence IN ('high','medium','low')),
            status TEXT NOT NULL DEFAULT 'open'
                CHECK (status IN ('open','accepted','snoozed','dismissed','auto_applied')),
            provenance TEXT NOT NULL,
            provenance_key TEXT NOT NULL UNIQUE,
            domain TEXT NOT NULL,
            payload_json TEXT NOT NULL DEFAULT '{}',
            nav_target TEXT,
            risk_if_ignored TEXT,
            snooze_until TEXT,
            dismiss_reason TEXT,
            resolved_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_proposal_status ON proposal(status);
        CREATE INDEX IF NOT EXISTS idx_proposal_domain ON proposal(domain);
        "#,
    )?;
    Ok(())
}

pub fn get_autonomy_level(conn: &Connection) -> DbResult<String> {
    let level: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            params![AUTONOMY_META_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(normalize_autonomy(
        level.as_deref().unwrap_or(DEFAULT_AUTONOMY),
    ))
}

pub fn set_autonomy_level(conn: &Connection, level: &str) -> DbResult<String> {
    let normalized = parse_autonomy_level(level)?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![AUTONOMY_META_KEY, normalized],
    )?;
    Ok(normalized)
}

fn normalize_autonomy(raw: &str) -> String {
    parse_autonomy_level(raw).unwrap_or_else(|_| "L1".into())
}

fn parse_autonomy_level(raw: &str) -> DbResult<String> {
    match raw.trim().to_uppercase().as_str() {
        "L0" | "0" | "OBSERVATEUR" => Ok("L0".into()),
        "L1" | "1" | "CONSEILLER" => Ok("L1".into()),
        "L2" | "2" | "EXECUTANT" | "EXÉCUTANT" => Ok("L2".into()),
        "L3" | "L4" | "3" | "4" => Err(
            "L3/L4 ne sont pas un radio d’autonomie globale — utilisez les connecteurs \
             (HITL) et la délégation L4 opt-in (Ma SAS, Phase F). Choisissez L0, L1 ou L2."
                .into(),
        ),
        _ => Err(
            "Niveau d’autonomie invalide (L0, L1 ou L2 uniquement — L4 = délégation séparée)"
                .into(),
        ),
    }
}

fn ocr_confidence_label(score: f64) -> &'static str {
    if score >= 0.72 {
        "high"
    } else if score >= 0.45 {
        "medium"
    } else {
        "low"
    }
}

fn row_to_proposal(r: &rusqlite::Row<'_>) -> rusqlite::Result<Proposal> {
    let impact_raw: String = r.get(5)?;
    let payload_raw: String = r.get(11)?;
    let impact: Value = serde_json::from_str(&impact_raw).unwrap_or_else(|_| json!({}));
    let payload: Value = serde_json::from_str(&payload_raw).unwrap_or_else(|_| json!({}));
    Ok(Proposal {
        id: r.get(0)?,
        proposal_type: r.get(1)?,
        title: r.get(2)?,
        rationale: r.get(3)?,
        rationale_detail: r.get(4)?,
        impact,
        confidence: r.get(6)?,
        status: r.get(7)?,
        provenance: r.get(8)?,
        provenance_key: r.get(9)?,
        domain: r.get(10)?,
        payload,
        nav_target: r.get(12)?,
        risk_if_ignored: r.get(13)?,
        snooze_until: r.get(14)?,
        dismiss_reason: r.get(15)?,
        resolved_at: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
    })
}

const PROPOSAL_SELECT: &str = r#"
    SELECT id, type, title, rationale, rationale_detail, impact_json, confidence,
           status, provenance, provenance_key, domain, payload_json, nav_target,
           risk_if_ignored, snooze_until, dismiss_reason, resolved_at,
           created_at, updated_at
    FROM proposal
"#;

pub fn list_proposals(
    conn: &Connection,
    status: Option<&str>,
) -> DbResult<Vec<Proposal>> {
    let mut out = Vec::new();
    if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(&format!(
            "{PROPOSAL_SELECT} WHERE status = ?1
             ORDER BY
               CASE confidence WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END,
               created_at DESC, id DESC"
        ))?;
        for row in stmt.query_map(params![st], row_to_proposal)? {
            out.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(&format!(
            "{PROPOSAL_SELECT}
             ORDER BY
               CASE status
                 WHEN 'open' THEN 0 WHEN 'snoozed' THEN 1
                 WHEN 'accepted' THEN 2 WHEN 'auto_applied' THEN 3
                 ELSE 4 END,
               CASE confidence WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END,
               created_at DESC, id DESC"
        ))?;
        for row in stmt.query_map([], row_to_proposal)? {
            out.push(row?);
        }
    }
    Ok(out)
}

pub fn get_proposal(conn: &Connection, id: i64) -> DbResult<Proposal> {
    conn.query_row(
        &format!("{PROPOSAL_SELECT} WHERE id = ?1"),
        params![id],
        row_to_proposal,
    )
    .map_err(|_| format!("Proposition #{id} introuvable").into())
}

struct ProposalSeed {
    proposal_type: String,
    title: String,
    rationale: String,
    rationale_detail: Option<String>,
    impact: Value,
    confidence: String,
    provenance: String,
    provenance_key: String,
    domain: String,
    payload: Value,
    nav_target: Option<String>,
    risk_if_ignored: Option<String>,
}

fn upsert_open_proposal(conn: &Connection, seed: &ProposalSeed) -> DbResult<()> {
    let now = now_iso();
    let existing: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, status FROM proposal WHERE provenance_key = ?1",
            params![seed.provenance_key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;

    if let Some((id, status)) = existing {
        if matches!(status.as_str(), "dismissed" | "accepted" | "auto_applied") {
            // Ne pas ressusciter une décision humaine / une application déjà faite
            // tant que la clé n’a pas changé. Si la source est encore active,
            // on ne recrée pas : sync fermera plus bas si besoin via active_keys.
            return Ok(());
        }
        // open ou snoozed → rafraîchir le contenu ; snooze passé → rouvrir
        let snooze_until: Option<String> = conn.query_row(
            "SELECT snooze_until FROM proposal WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        let reopen = status == "snoozed"
            && snooze_until
                .as_deref()
                .map(|d| d < today_ymd().as_str())
                .unwrap_or(true);
        let new_status = if reopen { "open" } else { status.as_str() };
        conn.execute(
            "UPDATE proposal SET type = ?1, title = ?2, rationale = ?3, rationale_detail = ?4,
             impact_json = ?5, confidence = ?6, provenance = ?7, domain = ?8,
             payload_json = ?9, nav_target = ?10, risk_if_ignored = ?11,
             status = ?12, updated_at = ?13,
             snooze_until = CASE WHEN ?12 = 'open' THEN NULL ELSE snooze_until END
             WHERE id = ?14",
            params![
                seed.proposal_type,
                seed.title,
                seed.rationale,
                seed.rationale_detail,
                seed.impact.to_string(),
                seed.confidence,
                seed.provenance,
                seed.domain,
                seed.payload.to_string(),
                seed.nav_target,
                seed.risk_if_ignored,
                new_status,
                now,
                id,
            ],
        )?;
        return Ok(());
    }

    conn.execute(
        "INSERT INTO proposal(
            type, title, rationale, rationale_detail, impact_json, confidence,
            status, provenance, provenance_key, domain, payload_json, nav_target,
            risk_if_ignored, created_at, updated_at
         ) VALUES (?1,?2,?3,?4,?5,?6,'open',?7,?8,?9,?10,?11,?12,?13,?13)",
        params![
            seed.proposal_type,
            seed.title,
            seed.rationale,
            seed.rationale_detail,
            seed.impact.to_string(),
            seed.confidence,
            seed.provenance,
            seed.provenance_key,
            seed.domain,
            seed.payload.to_string(),
            seed.nav_target,
            seed.risk_if_ignored,
            now,
        ],
    )?;
    Ok(())
}

fn resolve_stale_open(conn: &Connection, active_keys: &[String]) -> DbResult<()> {
    let open = list_proposals(conn, Some("open"))?;
    let snoozed = list_proposals(conn, Some("snoozed"))?;
    let now = now_iso();
    for p in open.into_iter().chain(snoozed.into_iter()) {
        if active_keys.iter().any(|k| k == &p.provenance_key) {
            continue;
        }
        // Conseils Hector : pas issus d’un capteur — restent jusqu’à HITL.
        // La purge `hector:purge-non-comptable` suit active_keys (disparaît si plus de bruit).
        if p.proposal_type == "brain_advice" || p.provenance_key.starts_with("brain:") {
            continue;
        }
        // Source disparue (import confirmé, VTE postée, etc.) → clôturer sans bruit
        conn.execute(
            "UPDATE proposal SET status = 'accepted', resolved_at = ?1, updated_at = ?1
             WHERE id = ?2 AND status IN ('open','snoozed')",
            params![now, p.id],
        )?;
    }
    Ok(())
}

/// Rafraîchit la file depuis les capteurs existants + applique L2 si autorisé.
pub fn sync_proposals(conn: &Connection) -> DbResult<ProposalInbox> {
    let mut active_keys: Vec<String> = Vec::new();

    sync_import_proposals(conn, &mut active_keys)?;
    sync_hector_purge_proposal(conn, &mut active_keys)?;
    sync_bank_match_proposals(conn, &mut active_keys)?;
    sync_bank_balance_ecart_proposals(conn, &mut active_keys)?;
    sync_invoice_post_proposals(conn, &mut active_keys)?;
    sync_reminder_proposals(conn, &mut active_keys)?;
    sync_payroll_od_proposals(conn, &mut active_keys)?;
    sync_deadline_proposals(conn, &mut active_keys)?;
    sync_integrity_proposals(conn, &mut active_keys)?;

    resolve_stale_open(conn, &active_keys)?;

    let auto_applied = apply_l2_autopilot(conn)?;
    // Phase F2 — CA3 délégué (sibling de L2 ; jamais via l2_allowed)
    let l4 = crate::db::l4::apply_l4_autopilot(conn).unwrap_or_default();
    let auto_applied = auto_applied + l4.submitted_run_ids.len() as i32;
    let open = list_open_actionable(conn)?;
    let health = ledger_health(conn)?;
    let autonomy_level = get_autonomy_level(conn)?;

    Ok(ProposalInbox {
        autonomy_level,
        proposals: open,
        health,
        auto_applied_count: auto_applied,
    })
}

fn list_open_actionable(conn: &Connection) -> DbResult<Vec<Proposal>> {
    let today = today_ymd();
    let mut out = Vec::new();
    let mut stmt = conn.prepare(&format!(
        "{PROPOSAL_SELECT}
         WHERE status = 'open'
            OR (status = 'snoozed' AND (snooze_until IS NULL OR snooze_until < ?1))
         ORDER BY
           CASE domain
             WHEN 'integrity' THEN 0 WHEN 'import' THEN 1 WHEN 'bank' THEN 2
             WHEN 'billing' THEN 3 WHEN 'hr' THEN 4 WHEN 'deadline' THEN 5 ELSE 6 END,
           CASE confidence WHEN 'low' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END,
           created_at ASC, id ASC"
    ))?;
    for row in stmt.query_map(params![today], row_to_proposal)? {
        let mut p = row?;
        if p.status == "snoozed" {
            // Rouvrir pour affichage / action
            conn.execute(
                "UPDATE proposal SET status = 'open', snooze_until = NULL, updated_at = ?1
                 WHERE id = ?2",
                params![now_iso(), p.id],
            )?;
            p.status = "open".into();
            p.snooze_until = None;
        }
        out.push(p);
    }
    Ok(out)
}

/// Hector : une proposition groupée « purge non-comptable » si bruit / devis parasites.
fn sync_hector_purge_proposal(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let noise = documents::scan_non_comptable_imports(conn, false)?;
    let orphan_imported = super::billing::list_quotes(conn)?
        .into_iter()
        .filter(|q| q.source == "import")
        .filter(|q| {
            // Déjà couverts via document_import confirmé lié.
            !noise.iter().any(|d| d.quote_id == Some(q.id))
        })
        .collect::<Vec<_>>();
    if noise.is_empty() && orphan_imported.is_empty() {
        return Ok(());
    }
    let mut ids: Vec<i64> = noise.iter().map(|d| d.id).collect();
    ids.sort_unstable();
    let mut quote_ids: Vec<i64> = orphan_imported.iter().map(|q| q.id).collect();
    quote_ids.sort_unstable();
    let total = noise.len() + orphan_imported.len();
    // Clé liée aux ids : une purge acceptée n’empêche pas une nouvelle vague de bruit.
    let key = format!(
        "hector:purge-non-comptable:{}:q{}",
        ids.iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("-"),
        quote_ids
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("-")
    );
    active.push(key.clone());
    let mut names: Vec<String> = noise
        .iter()
        .take(8)
        .map(|d| {
            format!(
                "{} ({})",
                d.source_file_name,
                documents::doc_type_fr_label(&d.doc_type)
            )
        })
        .collect();
    for q in orphan_imported.iter().take(8usize.saturating_sub(names.len())) {
        names.push(format!("{} (devis importé {})", q.number, q.id));
    }
    let more = if total > names.len() {
        format!("… +{} autre(s)", total - names.len())
    } else {
        String::new()
    };
    let list = if more.is_empty() {
        names.join(" · ")
    } else {
        format!("{} · {}", names.join(" · "), more)
    };
    upsert_open_proposal(
        conn,
        &ProposalSeed {
            proposal_type: "purge_non_comptable".into(),
            title: format!("Hector — purger {total} import(s) non comptable(s) / devis parasites"),
            rationale: format!(
                "Recontrôle Hector : {total} pièce(s) ne sont pas des éléments comptables \
                 (facture ACH/VTE, ticket, relevé, frais) ou sont des devis PDF importés \
                 (parasites). Accepter = purge + exclusion anti-réimport (watch/compagnon). \
                 Aucune écriture ledger. Les pièces validées (hors devis importés) et les \
                 commandes restent ; les devis natifs SasCompta ne sont pas touchés."
            ),
            rationale_detail: Some(list),
            impact: json!({
                "documentImportIds": ids,
                "importedQuoteIds": quote_ids,
                "count": total,
                "action": "purge_non_comptable",
                "hitl": true,
            }),
            confidence: "high".into(),
            provenance: "Hector — recontrôle imports".into(),
            provenance_key: key,
            domain: "import".into(),
            payload: json!({
                "documentImportIds": ids,
                "importedQuoteIds": quote_ids,
                "action": "purge_non_comptable",
            }),
            nav_target: Some("import-docs".into()),
            risk_if_ignored: Some(
                "Bruit de dossier / devis PDF parasites restent dans Import (et Commercial) et faussent la revue / les chiffres."
                    .into(),
            ),
        },
    )?;
    Ok(())
}

fn sync_import_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let docs = documents::list_document_imports(conn, Some("pending_review"))?;
    for doc in docs {
        // Bruit / devis PDF importés : couverts par la proposition Hector groupée.
        if documents::is_purge_candidate(&doc.doc_type) {
            continue;
        }
        let key = format!("import:{}", doc.id);
        active.push(key.clone());
        let conf = ocr_confidence_label(doc.confidence);
        let party = doc
            .extraction
            .get("matchedThirdPartyName")
            .or_else(|| doc.extraction.get("supplierName"))
            .and_then(|v| v.as_str())
            .unwrap_or("tiers à confirmer");
        let ht = doc
            .extraction
            .get("htCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let detail = doc
            .extraction
            .get("notes")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let type_label = documents::doc_type_fr_label(&doc.doc_type);
        let journal = documents::default_journal_for(&doc.doc_type);
        let (title, risk, accept_hint) = match doc.doc_type.as_str() {
            "customer_invoice" => (
                format!("Importer facture client (VTE) « {} »", doc.source_file_name),
                "Facture client hors ledger : produit / TVA collectée non comptabilisés (ne pas confondre avec un achat ACH).",
                "Accepter poste l’écriture VTE (HITL) — pas un brouillon silencieux.",
            ),
            "supplier_invoice" => (
                format!(
                    "Importer facture fournisseur (ACH) « {} »",
                    doc.source_file_name
                ),
                "Facture fournisseur hors ledger : charges / TVA déductible non comptabilisées (ne pas confondre avec une vente VTE).",
                "Accepter poste l’écriture ACH (HITL) — pas un brouillon silencieux.",
            ),
            "customer_quote" => (
                format!("Importer {} « {} »", type_label, doc.source_file_name),
                "Document commercial client non enregistré dans Commercial.",
                "Accepter crée le devis (pas d’écriture ledger).",
            ),
            "customer_order" => (
                format!("Importer {} « {} »", type_label, doc.source_file_name),
                "Document commercial client non enregistré dans Commercial.",
                "Accepter crée la commande (pas d’écriture ledger).",
            ),
            _ => (
                format!("Importer {} « {} »", type_label, doc.source_file_name),
                "La pièce reste hors ledger.",
                "Accepter poste l’écriture (HITL) — pas un brouillon silencieux.",
            ),
        };
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "create_entry_draft".into(),
                title,
                rationale: format!(
                    "Pièce en revue — {type_label}, journal {journal}, tiers « {party} ». {accept_hint} Ne jamais mélanger factures clients (VTE) et fournisseurs (ACH)."
                ),
                rationale_detail: detail,
                impact: json!({
                    "documentImportId": doc.id,
                    "docType": doc.doc_type,
                    "journalCode": journal,
                    "side": if journal == "VTE" { "customer" } else if journal == "ACH" { "supplier" } else { "other" },
                    "htCents": ht,
                    "ocrConfidence": doc.confidence,
                    "thirdPartyHint": party,
                }),
                confidence: conf.into(),
                provenance: format!("Import document — {type_label}"),
                provenance_key: key,
                domain: "import".into(),
                payload: json!({ "documentImportId": doc.id }),
                nav_target: Some("import-docs".into()),
                risk_if_ignored: Some(risk.into()),
            },
        )?;
    }
    Ok(())
}

/// SC-184 — écart solde relevé ↔ ledger 512 (HITL ack, jamais auto-post).
fn sync_bank_balance_ecart_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let ecarts = bank::list_bank_balance_ecarts(conn)?;
    for e in ecarts {
        // Clé inclut l’écart : un montant différent → nouvelle alerte après ack.
        let key = format!(
            "bank_balance_ecart:{}:{}",
            e.document_import_id, e.ecart_cents
        );
        active.push(key.clone());
        let euros_stmt = format!("{:.2}", e.statement_balance_cents as f64 / 100.0);
        let euros_led = format!("{:.2}", e.ledger_balance_cents as f64 / 100.0);
        let euros_ecart = format!("{:.2}", e.ecart_cents as f64 / 100.0);
        let as_of = e
            .statement_balance_date
            .clone()
            .unwrap_or_else(|| "aujourd’hui".into());
        let pending_bit = if e.pending_movements > 0 {
            format!(
                " · {} mouvement(s) encore pending (lettrage incomplet)",
                e.pending_movements
            )
        } else {
            String::new()
        };
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "bank_balance_ecart".into(),
                title: format!(
                    "Écart solde banque {} : {euros_ecart} € (relevé « {} »)",
                    e.bank_account, e.source_file_name
                ),
                rationale: format!(
                    "Solde clôture relevé {euros_stmt} € au {as_of} ≠ solde ledger {} \
                     ({euros_led} €). Écart {euros_ecart} € — à investiguer (mouvements non \
                     lettrés, OD manquante, date as-of). Accepter = prise en compte HITL, \
                     **aucun** auto-post.",
                    e.bank_account
                ),
                rationale_detail: Some(format!(
                    "Import #{} ({}){pending_bit} · compte {} · statement − ledger",
                    e.document_import_id, e.import_status, e.bank_account
                )),
                impact: json!({
                    "documentImportId": e.document_import_id,
                    "bankAccount": e.bank_account,
                    "statementBalanceCents": e.statement_balance_cents,
                    "ledgerBalanceCents": e.ledger_balance_cents,
                    "ecartCents": e.ecart_cents,
                    "asOf": e.statement_balance_date,
                    "hitl": true,
                    "noAutoPost": true,
                }),
                confidence: if e.pending_movements > 0 {
                    "medium".into()
                } else {
                    "high".into()
                },
                provenance: "Banque — rapprochement solde relevé / ledger".into(),
                provenance_key: key,
                domain: "bank".into(),
                payload: json!({
                    "documentImportId": e.document_import_id,
                    "action": "bank_balance_ecart",
                    "ecartCents": e.ecart_cents,
                }),
                nav_target: Some("banque".into()),
                risk_if_ignored: Some(
                    "Solde banque non rapproché : risque d’écritures manquantes avant clôture."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

/// Phase E4 — propositions de lettrage relevé ↔ facture (jamais auto L2).
fn sync_bank_match_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let candidates = bank::list_bank_match_candidates(conn)?;
    for c in candidates {
        let key = match c.movement_index {
            Some(i) => format!(
                "match_bank:{}:mvt{}:{}",
                c.document_import_id, i, c.invoice_id
            ),
            None => format!("match_bank:{}:{}", c.document_import_id, c.invoice_id),
        };
        active.push(key.clone());
        let inv_label = c
            .invoice_number
            .clone()
            .unwrap_or_else(|| format!("#{}", c.invoice_id));
        let euros = format!("{:.2}", c.amount_cents as f64 / 100.0);
        let mvt_bit = match (c.movement_index, c.movement_label.as_ref()) {
            (Some(i), Some(l)) => format!(" · mouvement #{i} « {l} »"),
            (Some(i), None) => format!(" · mouvement #{i}"),
            _ => String::new(),
        };
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "match_bank".into(),
                title: format!(
                    "Lettrer relevé « {} »{mvt_bit} → facture {inv_label} ({euros} €)",
                    c.source_file_name
                ),
                rationale: format!(
                    "Montant exact ({euros} €) entre mouvement de relevé en revue et reste dû de {inv_label} \
                     ({}) — client {}. Accepter poste BQ 512/411 + lie le paiement \
                     (sans double écriture). Jamais d’auto L2.",
                    c.third_party_code, c.third_party_name
                ),
                rationale_detail: Some(format!(
                    "Import #{}{} · facture #{} · confiance {}{}",
                    c.document_import_id,
                    mvt_bit,
                    c.invoice_id,
                    c.confidence,
                    if c.party_matched {
                        " · tiers = client"
                    } else {
                        " · tiers non confirmé"
                    }
                )),
                impact: json!({
                    "documentImportId": c.document_import_id,
                    "invoiceId": c.invoice_id,
                    "movementIndex": c.movement_index,
                    "amountCents": c.amount_cents,
                    "thirdParty": c.third_party_name,
                    "accounts": ["512", "411"],
                    "hitl": true,
                }),
                confidence: c.confidence.clone(),
                provenance: "Banque — match relevé / facture".into(),
                provenance_key: key,
                domain: "bank".into(),
                payload: json!({
                    "documentImportId": c.document_import_id,
                    "invoiceId": c.invoice_id,
                    "movementIndex": c.movement_index,
                    "action": "match_bank",
                }),
                nav_target: Some("banque".into()),
                risk_if_ignored: Some(
                    "Encaissement non lettré : 411 ouvert et relevé hors Grand livre."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

fn sync_invoice_post_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let invoices = billing::list_invoices(conn)?;
    for inv in invoices {
        if !matches!(
            inv.status.as_str(),
            "issued" | "sent" | "partially_paid"
        ) {
            continue;
        }
        let Some(entry_id) = inv.entry_id else {
            // Émise sans brouillon : proposer de (re)générer puis poster
            let key = format!("invoice_draft:{}", inv.id);
            active.push(key.clone());
            upsert_open_proposal(
                conn,
                &ProposalSeed {
                    proposal_type: "create_entry_draft".into(),
                    title: format!(
                        "Générer l’écriture VTE — {}",
                        inv.number.as_deref().unwrap_or(&format!("#{}", inv.id))
                    ),
                    rationale: format!(
                        "Facture {} ({}) émise sans brouillon VTE lié.",
                        inv.number.as_deref().unwrap_or("—"),
                        inv.third_party_name
                    ),
                    rationale_detail: None,
                    impact: json!({
                        "invoiceId": inv.id,
                        "ttcCents": inv.ttc_cents,
                        "thirdParty": inv.third_party_name,
                        "accounts": ["411", "70x", "4457"],
                    }),
                    confidence: "high".into(),
                    provenance: "Facturation — émission".into(),
                    provenance_key: key,
                    domain: "billing".into(),
                    payload: json!({ "invoiceId": inv.id, "action": "build_draft" }),
                    nav_target: Some("factures".into()),
                    risk_if_ignored: Some(
                        "CA et TVA collectée absents du ledger jusqu’au post."
                            .into(),
                    ),
                },
            )?;
            continue;
        };
        let status: String = match conn.query_row(
            "SELECT status FROM entry WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        ) {
            Ok(s) => s,
            Err(_) => continue,
        };
        if status != "draft" {
            continue;
        }
        let key = format!("invoice_post:{}", inv.id);
        active.push(key.clone());
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "post_entry".into(),
                title: format!(
                    "Valider l’écriture VTE — {}",
                    inv.number.as_deref().unwrap_or(&format!("#{}", inv.id))
                ),
                rationale: format!(
                    "Facture émise pour {} ({} € TTC) : brouillon VTE prêt à poster.",
                    inv.third_party_name,
                    format_euros_approx(inv.ttc_cents)
                ),
                rationale_detail: Some(
                    "Écriture équilibrée liée à la facture — pas de double post possible."
                        .into(),
                ),
                impact: json!({
                    "invoiceId": inv.id,
                    "entryId": entry_id,
                    "ttcCents": inv.ttc_cents,
                    "htCents": inv.ht_cents,
                    "vatCents": inv.vat_cents,
                    "journal": "VTE",
                    "thirdParty": inv.third_party_name,
                }),
                confidence: "high".into(),
                provenance: "Facturation — posting VTE".into(),
                provenance_key: key,
                domain: "billing".into(),
                payload: json!({
                    "invoiceId": inv.id,
                    "entryId": entry_id,
                    "action": "post"
                }),
                nav_target: Some("factures".into()),
                risk_if_ignored: Some(
                    "Le chiffre d’affaires reste en brouillon : états et TVA incomplets."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

fn sync_reminder_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    // Peuple la file relances (idempotent) puis propose les non envoyées
    let _ = billing::generate_due_reminders(conn);
    let reminders = billing::list_reminders(conn)?;
    for rem in reminders {
        if rem.sent_at.is_some() {
            continue;
        }
        let key = format!("reminder:{}", rem.id);
        active.push(key.clone());
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "issue_reminder".into(),
                title: format!(
                    "Relance niveau {} — {}",
                    rem.level, rem.third_party_name
                ),
                rationale: format!(
                    "Facture {} en retard de {} j ({} € dus).",
                    rem.invoice_number.as_deref().unwrap_or("—"),
                    rem.days_overdue,
                    format_euros_approx(rem.amount_due_cents)
                ),
                rationale_detail: rem.body_snapshot.clone(),
                impact: json!({
                    "reminderId": rem.id,
                    "invoiceId": rem.invoice_id,
                    "invoiceNumber": rem.invoice_number,
                    "amountDueCents": rem.amount_due_cents,
                    "daysOverdue": rem.days_overdue,
                    "level": rem.level,
                }),
                confidence: "medium".into(),
                provenance: "Relances clients".into(),
                provenance_key: key,
                domain: "billing".into(),
                payload: json!({
                    "reminderId": rem.id,
                    "invoiceId": rem.invoice_id,
                    "invoiceNumber": rem.invoice_number,
                    "level": rem.level,
                }),
                nav_target: Some("relances".into()),
                risk_if_ignored: Some(
                    "Créance non relancée : risque d’impayé et trésorerie dégradée."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

fn sync_payroll_od_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let slips = hr::list_payslips(conn, None)?;
    for slip in slips {
        // Bulletins validés sans écriture, ou avec brouillon OD non posté
        let needs = match slip.entry_id {
            None => slip.status == "validated" || slip.status == "draft",
            Some(eid) => {
                let st: Result<String, _> = conn.query_row(
                    "SELECT status FROM entry WHERE id = ?1",
                    params![eid],
                    |r| r.get(0),
                );
                matches!(st.as_deref(), Ok("draft"))
                    && (slip.status == "validated" || slip.status == "draft")
            }
        };
        // Ne proposer OD que si bulletin au moins calculé ; prioriser validés
        if slip.entry_id.is_some() {
            let st: String = conn
                .query_row(
                    "SELECT status FROM entry WHERE id = ?1",
                    params![slip.entry_id.unwrap()],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            if st == "posted" {
                continue;
            }
            // Draft existant : pas de nouvelle proposition « générer », déjà fait
            // (le post OD reste manuel / futur — Phase A = générer draft)
            continue;
        }
        if !needs {
            continue;
        }
        // Uniquement bulletins validés pour la proposition OD (évite bruit draft)
        if slip.status != "validated" {
            continue;
        }
        let key = format!("payslip_od:{}", slip.id);
        active.push(key.clone());
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "create_entry_draft".into(),
                title: format!(
                    "OD paie {} — {}",
                    slip.period_ym, slip.employee_name
                ),
                rationale: format!(
                    "Bulletin validé pour {} : générer le brouillon d’OD de paie.",
                    slip.employee_name
                ),
                rationale_detail: Some(
                    "L’OD reste en brouillon — validation ledger séparée."
                        .into(),
                ),
                impact: json!({
                    "payslipId": slip.id,
                    "periodYm": slip.period_ym,
                    "grossCents": slip.gross_cents,
                    "netCents": slip.net_cents,
                    "journal": "OD",
                }),
                confidence: "high".into(),
                provenance: "RH — paie".into(),
                provenance_key: key,
                domain: "hr".into(),
                payload: json!({ "payslipId": slip.id, "action": "build_od_draft" }),
                nav_target: Some("paie".into()),
                risk_if_ignored: Some(
                    "Charges de personnel absentes du ledger pour la période."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

fn sync_deadline_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let org = super::load_organization(conn)?;
    let fy = conn.query_row(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year
         ORDER BY start_date DESC, id DESC LIMIT 1",
        [],
        |r| {
            Ok(FiscalYear {
                id: r.get(0)?,
                label: r.get(1)?,
                start_date: r.get(2)?,
                end_date: r.get(3)?,
                status: r.get(4)?,
            })
        },
    )?;
    let today = today_ymd();
    // Phase C / E : dossiers fisc + banque-calendrier générés à J−N (idempotent).
    let _ = declarations::ensure_ca3_dossiers(conn, &today)?;
    let _ = declarations::ensure_social_dossiers(conn, &today)?;
    let _ = declarations::ensure_closing_dossiers(conn, &today)?;
    let _ = declarations::ensure_einvoice_dossiers(conn, &today)?;
    let _ = declarations::ensure_is_dossiers(conn, &today)?;
    let _ = declarations::ensure_liasse_dossiers(conn, &today)?;
    let _ = declarations::ensure_cfe_dossiers(conn, &today)?;
    let _ = declarations::ensure_cvae_dossiers(conn, &today)?;
    for item in build_deadline_seeds(&today, &fy, &org) {
        // Ne garder que soon / overdue dans la file « à traiter »
        if item.severity == "info" {
            continue;
        }
        let key = format!("deadline:{}", item.id);
        active.push(key.clone());
        let conf = if item.severity == "overdue" {
            "high"
        } else {
            "medium"
        };
        let mut payload = json!({ "deadlineId": item.id, "kind": item.kind, "dueDate": item.due_date });
        let mut impact = json!({
            "deadlineId": item.id,
            "dueDate": item.due_date,
            "severity": item.severity,
            "kind": item.kind,
        });
        if item.kind == "tva" {
            if let Ok(period) = declarations::ca3_period_for_due(&item.due_date, &org.vat_regime) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "ca3", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        if item.kind == "dsn" {
            if let Ok(period) = declarations::social_period_for_due(&item.due_date) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "social", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        if item.kind == "cloture" || item.kind == "ag" || item.kind == "depot" {
            if let Ok(period) = declarations::closing_period_for_due(conn, &item.due_date) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "closing", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        if item.kind == "einvoice" {
            if let Ok(period) = declarations::einvoice_period_for_due(&item.due_date) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "einvoice", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        if item.kind == "is" {
            if let Ok(period) = declarations::is_acompte_period_for_due(&item.due_date) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "is", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        if item.kind == "liasse" {
            let period = declarations::liasse_period_for_fy(&fy, &item.due_date);
            payload["periodKey"] = json!(period.period_key);
            payload["periodFrom"] = json!(period.period_from);
            payload["periodTo"] = json!(period.period_to);
            impact["periodKey"] = json!(period.period_key);
            if let Ok(Some(dossier)) =
                declarations::get_dossier_by_key(conn, "liasse", &period.period_key)
            {
                payload["dossierId"] = json!(dossier.id);
                impact["dossierId"] = json!(dossier.id);
                impact["missingCount"] = json!(dossier.missing.len());
            }
        }
        if item.kind == "cfe" {
            if let Ok(period) = declarations::cfe_period_for_due(&item.due_date) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "cfe", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        if item.kind == "cvae" {
            if let Ok(period) = declarations::cvae_period_for_due(&item.due_date) {
                payload["periodKey"] = json!(period.period_key);
                payload["periodFrom"] = json!(period.period_from);
                payload["periodTo"] = json!(period.period_to);
                impact["periodKey"] = json!(period.period_key);
                if let Ok(Some(dossier)) =
                    declarations::get_dossier_by_key(conn, "cvae", &period.period_key)
                {
                    payload["dossierId"] = json!(dossier.id);
                    impact["dossierId"] = json!(dossier.id);
                    impact["missingCount"] = json!(dossier.missing.len());
                }
            }
        }
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: item.proposal_type,
                title: item.title,
                rationale: item.detail,
                rationale_detail: Some(format!("Échéance indicative : {}", item.due_date)),
                impact,
                confidence: conf.into(),
                provenance: "Calendrier déclaratif".into(),
                provenance_key: key,
                domain: "deadline".into(),
                payload,
                nav_target: Some(item.nav.into()),
                risk_if_ignored: Some(
                    "Échéance légale : ignorez seulement avec un report daté."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

struct DeadlineSeed {
    id: String,
    kind: String,
    proposal_type: String,
    title: String,
    due_date: String,
    detail: String,
    severity: String,
    nav: String,
}

fn build_deadline_seeds(
    today: &str,
    fy: &FiscalYear,
    org: &Organization,
) -> Vec<DeadlineSeed> {
    let fy_end = fy.end_date.as_str();
    let vat_regime = org.vat_regime.as_str();
    let mut items = Vec::new();
    let regime = vat_regime.to_lowercase();
    if regime.contains("franchise") {
        // pas de CA3 urgente
    } else if regime.contains("trimest") {
        let due = next_quarterly_vat_due(today);
        items.push(DeadlineSeed {
            id: format!("tva-ca3-q-{due}"),
            kind: "tva".into(),
            proposal_type: "prepare_ca3".into(),
            title: "Préparer la CA3 trimestrielle".into(),
            due_date: due.clone(),
            detail: "Relisez le brouillon TVA avant dépôt sur impots.gouv.fr.".into(),
            severity: severity_for(today, &due),
            nav: "tva".into(),
        });
    } else {
        let due = next_monthly_vat_due(today);
        items.push(DeadlineSeed {
            id: format!("tva-ca3-m-{due}"),
            kind: "tva".into(),
            proposal_type: "prepare_ca3".into(),
            title: "Préparer la CA3 mensuelle".into(),
            due_date: due.clone(),
            detail: "Échéance indicative au 19 — brouillon CA3 dans TVA & tiers.".into(),
            severity: severity_for(today, &due),
            nav: "tva".into(),
        });
    }

    // DSN mensuelle indicative (~5 du mois) — export assisté Paie, pas de dépôt live.
    let dsn_due = next_monthly_dsn_due(today);
    items.push(DeadlineSeed {
        id: format!("dsn-m-{dsn_due}"),
        kind: "dsn".into(),
        proposal_type: "prepare_dsn".into(),
        title: "Préparer la DSN mensuelle".into(),
        due_date: dsn_due.clone(),
        detail: "Export DSN enrichi assisté depuis Paie (bulletins validés). Dépôt = HITL / hors app."
            .into(),
        severity: severity_for(today, &dsn_due),
        nav: "paie".into(),
    });

    if let Some((y, m, d)) = parse_ymd(fy_end) {
        let cloture_due = fy_end.to_string();
        items.push(DeadlineSeed {
            id: format!("cloture-{cloture_due}"),
            kind: "cloture".into(),
            proposal_type: "close_checklist".into(),
            title: "Préparer la clôture d’exercice".into(),
            due_date: cloture_due.clone(),
            detail: "Checklist Clôture & FEC une fois les écritures à jour.".into(),
            severity: severity_for(today, &cloture_due),
            nav: "cloture".into(),
        });

        let ag = add_months(y, m, d, 6);
        let depot = add_months(y, m, d, 7);
        let ag_due = format!("{:04}-{:02}-{:02}", ag.0, ag.1, ag.2);
        let depot_due = format!("{:04}-{:02}-{:02}", depot.0, depot.1, depot.2);
        items.push(DeadlineSeed {
            id: format!("ag-{ag_due}"),
            kind: "ag".into(),
            proposal_type: "close_checklist".into(),
            title: "AG ordinaire (dans les 6 mois)".into(),
            due_date: ag_due.clone(),
            detail: "Checklist clôture / états annuels avant AG.".into(),
            severity: severity_for(today, &ag_due),
            nav: "cloture".into(),
        });
        items.push(DeadlineSeed {
            id: format!("depot-{depot_due}"),
            kind: "depot".into(),
            proposal_type: "close_checklist".into(),
            title: "Dépôt des comptes".into(),
            due_date: depot_due.clone(),
            detail: "Pack greffe local — dépôt = validation humaine.".into(),
            severity: severity_for(today, &depot_due),
            nav: "cloture".into(),
        });
    }

    // E-facture — calendrier indicatif (aligné deadlines.ts)
    if let Some((ty, _, _)) = parse_ymd(today) {
        let receive_due = format!("{ty:04}-09-01");
        items.push(DeadlineSeed {
            id: format!("einvoice-receive-{receive_due}"),
            kind: "einvoice".into(),
            proposal_type: "einvoice_queue".into(),
            title: "Préparer la phase e-facture".into(),
            due_date: receive_due.clone(),
            detail:
                "Imports CII/UBL + file inbound. Dates ajustables Ma SAS ; pas une PDP."
                    .into(),
            severity: severity_for(today, &receive_due),
            nav: "einvoice".into(),
        });
    }

    // Phase E — IS / liasse (toujours) + CFE / CVAE si params Ma SAS.
    let is_due = declarations::next_is_acompte_due(today);
    items.push(DeadlineSeed {
        id: format!("is-acompte-{is_due}"),
        kind: "is".into(),
        proposal_type: "prepare_is".into(),
        title: "Préparer l’acompte IS (estimation simplifiée)".into(),
        due_date: is_due.clone(),
        detail: "Dossier local : résultat → IS PME indicatif. Paiement = HITL hors app."
            .into(),
        severity: severity_for(today, &is_due),
        nav: "tva".into(),
    });

    if let Ok(liasse_due) = declarations::liasse_due_for_fy_end(fy_end) {
        items.push(DeadlineSeed {
            id: format!("liasse-{liasse_due}"),
            kind: "liasse".into(),
            proposal_type: "prepare_liasse".into(),
            title: "Préparer la liasse / solde IS (brouillon)".into(),
            due_date: liasse_due.clone(),
            detail: format!(
                "Synthèse annuelle locale ({}) — pas une liasse 2065 certifiée.",
                fy.label
            ),
            severity: severity_for(today, &liasse_due),
            nav: "tva".into(),
        });
    }

    if org.cfe_enabled {
        let cfe_due = declarations::next_cfe_due(today);
        items.push(DeadlineSeed {
            id: format!("cfe-{cfe_due}"),
            kind: "cfe".into(),
            proposal_type: "prepare_cfe".into(),
            title: "Préparer la CFE (avis / paiement)".into(),
            due_date: cfe_due.clone(),
            detail: "Dossier local — reportez le montant de l’avis. Paiement = HITL."
                .into(),
            severity: severity_for(today, &cfe_due),
            nav: "tva".into(),
        });
    }

    if org.cvae_enabled {
        let cvae_due = declarations::next_cvae_due(today);
        items.push(DeadlineSeed {
            id: format!("cvae-{cvae_due}"),
            kind: "cvae".into(),
            proposal_type: "prepare_cvae".into(),
            title: "Préparer la CVAE (acompte / solde)".into(),
            due_date: cvae_due.clone(),
            detail: "Dossier local si CVAE activée (Ma SAS). Paiement HITL.".into(),
            severity: severity_for(today, &cvae_due),
            nav: "tva".into(),
        });
    }

    items
}

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let parts: Vec<_> = s.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn days_between(a: &str, b: &str) -> i32 {
    let (Some(pa), Some(pb)) = (parse_ymd(a), parse_ymd(b)) else {
        return 0;
    };
    let da = chrono::NaiveDate::from_ymd_opt(pa.0, pa.1, pa.2);
    let db = chrono::NaiveDate::from_ymd_opt(pb.0, pb.1, pb.2);
    match (da, db) {
        (Some(x), Some(y)) => (y - x).num_days() as i32,
        _ => 0,
    }
}

fn severity_for(today: &str, due: &str) -> String {
    let delta = days_between(today, due);
    if delta < 0 {
        "overdue".into()
    } else if delta <= 21 {
        "soon".into()
    } else {
        "info".into()
    }
}

fn next_monthly_vat_due(today: &str) -> String {
    let Some((y, m, d)) = parse_ymd(today) else {
        return today.to_string();
    };
    if d <= 19 {
        format!("{:04}-{:02}-19", y, m)
    } else if m == 12 {
        format!("{:04}-01-19", y + 1)
    } else {
        format!("{:04}-{:02}-19", y, m + 1)
    }
}

fn next_monthly_dsn_due(today: &str) -> String {
    let Some((y, m, d)) = parse_ymd(today) else {
        return today.to_string();
    };
    if d <= 5 {
        format!("{:04}-{:02}-05", y, m)
    } else if m == 12 {
        format!("{:04}-01-05", y + 1)
    } else {
        format!("{:04}-{:02}-05", y, m + 1)
    }
}

fn next_quarterly_vat_due(today: &str) -> String {
    let Some((y, m, _d)) = parse_ymd(today) else {
        return today.to_string();
    };
    // Fin trimestres civils : 3,6,9,12 → échéance 19 du mois suivant
    let ends = [3u32, 6, 9, 12];
    for year in y..=y + 1 {
        for &em in &ends {
            let due_m = if em == 12 { 1 } else { em + 1 };
            let due_y = if em == 12 { year + 1 } else { year };
            // only for year==y we need em such that due >= today
            let due = format!("{:04}-{:02}-19", due_y, due_m);
            if days_between(today, &due) >= 0 {
                return due;
            }
        }
    }
    format!("{:04}-{:02}-19", y, m)
}

fn add_months(y: i32, m: u32, d: u32, n: i32) -> (i32, u32, u32) {
    let total = (y * 12) + (m as i32 - 1) + n;
    let ny = total.div_euclid(12);
    let nm = (total.rem_euclid(12) as u32) + 1;
    let max_d = match nm {
        2 => {
            if chrono::NaiveDate::from_ymd_opt(ny, 2, 29).is_some() {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (ny, nm, d.min(max_d))
}

fn sync_integrity_proposals(conn: &Connection, active: &mut Vec<String>) -> DbResult<()> {
    let fy = conn.query_row(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year
         ORDER BY start_date DESC, id DESC LIMIT 1",
        [],
        |r| {
            Ok(FiscalYear {
                id: r.get(0)?,
                label: r.get(1)?,
                start_date: r.get(2)?,
                end_date: r.get(3)?,
                status: r.get(4)?,
            })
        },
    )?;
    let filter = LedgerFilter {
        from_date: Some(fy.start_date.clone()),
        to_date: Some(today_ymd()),
        journal_code: None,
        account_number: None,
        fiscal_year_id: Some(fy.id),
    };
    if let Ok(pack) = statements::build_annual_pack(conn, &filter) {
        if pack.bilan.ecart_cents != 0 {
            let key = "integrity:bilan_ecart".to_string();
            active.push(key.clone());
            upsert_open_proposal(
                conn,
                &ProposalSeed {
                    proposal_type: "correct_integrity".into(),
                    title: "Balance / bilan déséquilibré".into(),
                    rationale: format!(
                        "Écart actif−passif de {} cts sur l’exercice {}. À investiguer avant clôture.",
                        pack.bilan.ecart_cents, fy.label
                    ),
                    rationale_detail: Some(
                        "Contrôlez les écritures validées et les comptes de bilan."
                            .into(),
                    ),
                    impact: json!({
                        "ecartCents": pack.bilan.ecart_cents,
                        "fiscalYear": fy.label,
                    }),
                    confidence: "high".into(),
                    provenance: "Contrôle d’intégrité".into(),
                    provenance_key: key,
                    domain: "integrity".into(),
                    payload: json!({ "kind": "bilan_ecart" }),
                    nav_target: Some("etats".into()),
                    risk_if_ignored: Some(
                        "États annuels et FEC non fiables tant que l’écart subsiste."
                            .into(),
                    ),
                },
            )?;
        }
    }

    // Brouillons orphelins nombreux = signal santé (pas une mutation)
    let draft_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry WHERE status = 'draft'",
        [],
        |r| r.get(0),
    )?;
    if draft_count >= 8 {
        let key = "integrity:many_drafts".to_string();
        active.push(key.clone());
        upsert_open_proposal(
            conn,
            &ProposalSeed {
                proposal_type: "correct_integrity".into(),
                title: format!("{draft_count} écritures en brouillon"),
                rationale:
                    "Beaucoup de brouillons non validés — revue inbox / journaux recommandée."
                        .into(),
                rationale_detail: None,
                impact: json!({ "draftCount": draft_count }),
                confidence: "medium".into(),
                provenance: "Contrôle d’intégrité".into(),
                provenance_key: key,
                domain: "integrity".into(),
                payload: json!({ "kind": "many_drafts", "draftCount": draft_count }),
                nav_target: Some("ecritures".into()),
                risk_if_ignored: Some(
                    "Les états (CA, TVA) n’incluent que les écritures validées."
                        .into(),
                ),
            },
        )?;
    }
    Ok(())
}

/// Santé ledger exposée à Hector (résumé contexte, pas de mutation).
pub fn ledger_health_public(conn: &Connection) -> DbResult<LedgerHealth> {
    ledger_health(conn)
}

pub struct AdvisoryProposalInput {
    pub title: String,
    pub rationale: String,
    pub rationale_detail: Option<String>,
    pub domain: String,
    pub nav_target: Option<String>,
    pub confidence: String,
    pub provenance_key: String,
    pub impact: Value,
}

/// Proposition de conseil (Hector) — Accepter = ack HITL, zéro écriture.
pub fn upsert_advisory_proposal(
    conn: &Connection,
    input: AdvisoryProposalInput,
) -> DbResult<Proposal> {
    let domain = match input.domain.as_str() {
        "import" | "billing" | "hr" | "deadline" | "integrity" | "advice" => {
            input.domain.clone()
        }
        _ => "advice".into(),
    };
    let confidence = match input.confidence.as_str() {
        "high" | "medium" | "low" => input.confidence.clone(),
        _ => "medium".into(),
    };
    let seed = ProposalSeed {
        proposal_type: "brain_advice".into(),
        title: input.title,
        rationale: input.rationale,
        rationale_detail: input.rationale_detail,
        impact: input.impact,
        confidence,
        provenance: "Hector".into(),
        provenance_key: input.provenance_key,
        domain,
        payload: json!({ "source": "hector", "hitlOnly": true }),
        nav_target: input.nav_target,
        risk_if_ignored: Some(
            "Conseil non traité — aucune écriture automatique, mais l’action métier peut rester en retard."
                .into(),
        ),
    };
    upsert_open_proposal(conn, &seed)?;
    let id: i64 = conn.query_row(
        "SELECT id FROM proposal WHERE provenance_key = ?1",
        params![seed.provenance_key],
        |r| r.get(0),
    )?;
    get_proposal(conn, id)
}

fn ledger_health(conn: &Connection) -> DbResult<LedgerHealth> {
    let draft_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry WHERE status = 'draft'",
        [],
        |r| r.get(0),
    )?;
    let posted_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry WHERE status = 'posted'",
        [],
        |r| r.get(0),
    )?;
    let pending_imports: i64 = conn.query_row(
        "SELECT COUNT(*) FROM document_import WHERE status = 'pending_review'",
        [],
        |r| r.get(0),
    )?;
    let fy = conn.query_row(
        "SELECT id, start_date, end_date FROM fiscal_year
         ORDER BY start_date DESC, id DESC LIMIT 1",
        [],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )?;
    let filter = LedgerFilter {
        from_date: Some(fy.1),
        to_date: Some(today_ymd()),
        journal_code: None,
        account_number: None,
        fiscal_year_id: Some(fy.0),
    };
    let bilan_ecart_cents = statements::build_annual_pack(conn, &filter)
        .map(|p| p.bilan.ecart_cents)
        .unwrap_or(0);
    Ok(LedgerHealth {
        draft_count,
        posted_count,
        pending_imports,
        bilan_ecart_cents,
        ok: bilan_ecart_cents == 0,
    })
}

/// L2 : auto-applique uniquement le faible risque + confiance haute.
fn apply_l2_autopilot(conn: &Connection) -> DbResult<i32> {
    let level = get_autonomy_level(conn)?;
    if level != "L2" {
        return Ok(0);
    }
    let open = list_proposals(conn, Some("open"))?;
    let mut count = 0i32;
    for p in open {
        if p.confidence != "high" {
            continue; // OCR basse / moyenne → jamais auto
        }
        if !l2_allowed(&p) {
            continue;
        }
        match apply_proposal(conn, &p, true) {
            Ok(_) => {
                mark_resolved(conn, p.id, "auto_applied", None)?;
                count += 1;
            }
            Err(_) => {
                // Laisser en open pour revue humaine
            }
        }
    }
    Ok(count)
}

fn l2_allowed(p: &Proposal) -> bool {
    match p.proposal_type.as_str() {
        // Post VTE depuis facture émise ; OD paie draft ; import → post si high conf
        "post_entry" => p.domain == "billing",
        "create_entry_draft" => {
            matches!(p.domain.as_str(), "billing" | "hr" | "import")
        }
        // Relances, deadlines, intégrité : jamais auto en Phase A
        _ => false,
    }
}

pub fn accept_proposal(conn: &Connection, id: i64) -> DbResult<Proposal> {
    let level = get_autonomy_level(conn)?;
    if level == "L0" {
        return Err(
            "Autonomie L0 (Observateur) : consultation seule — passez en L1 pour accepter."
                .into(),
        );
    }
    let p = get_proposal(conn, id)?;
    if p.status != "open" && p.status != "snoozed" {
        return Err("Cette proposition n’est plus à traiter".into());
    }
    // HITL ferme : confiance basse = acceptation humaine OK en L1, mais on n’auto jamais.
    // Accepter manuellement une confiance basse est autorisé (le dirigeant assume).
    apply_proposal(conn, &p, false)?;
    mark_resolved(conn, id, "accepted", None)?;
    get_proposal(conn, id)
}

pub fn snooze_proposal(
    conn: &Connection,
    id: i64,
    until: &str,
) -> DbResult<Proposal> {
    let p = get_proposal(conn, id)?;
    if p.status != "open" && p.status != "snoozed" {
        return Err("Cette proposition n’est plus à traiter".into());
    }
    if parse_ymd(until).is_none() {
        return Err("Date de report invalide (AAAA-MM-JJ)".into());
    }
    if until < today_ymd().as_str() {
        return Err("La date de report doit être aujourd’hui ou plus tard".into());
    }
    // Obligations légales (deadlines) : report daté obligatoire — déjà le cas ici
    conn.execute(
        "UPDATE proposal SET status = 'snoozed', snooze_until = ?1, updated_at = ?2
         WHERE id = ?3",
        params![until, now_iso(), id],
    )?;
    get_proposal(conn, id)
}

pub fn dismiss_proposal(
    conn: &Connection,
    id: i64,
    reason: &str,
) -> DbResult<Proposal> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("Indiquez un motif pour ignorer la proposition".into());
    }
    let p = get_proposal(conn, id)?;
    if p.status != "open" && p.status != "snoozed" {
        return Err("Cette proposition n’est plus à traiter".into());
    }
    // Échéances légales : on peut ignorer la *proposition UI* seulement avec motif
    // (le calendrier resync pourra la recréer si toujours due — clé stable + dismissed
    //  bloque la résurrection : pour deadlines, on autorise snooze plutôt).
    if p.domain == "deadline" {
        return Err(
            "Une échéance ne peut pas être ignorée sans report daté — utilisez Reporter."
                .into(),
        );
    }
    mark_resolved(conn, id, "dismissed", Some(reason))?;
    get_proposal(conn, id)
}

fn mark_resolved(
    conn: &Connection,
    id: i64,
    status: &str,
    reason: Option<&str>,
) -> DbResult<()> {
    let now = now_iso();
    conn.execute(
        "UPDATE proposal SET status = ?1, dismiss_reason = COALESCE(?2, dismiss_reason),
         resolved_at = ?3, updated_at = ?3 WHERE id = ?4",
        params![status, reason, now, id],
    )?;
    Ok(())
}

fn apply_proposal(conn: &Connection, p: &Proposal, auto: bool) -> DbResult<()> {
    if auto && p.confidence == "low" {
        return Err("Confiance basse : auto L2 interdit".into());
    }
    match p.proposal_type.as_str() {
        "post_entry" => {
            let entry_id = p
                .payload
                .get("entryId")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| "Proposition post_entry sans entryId".to_string())?;
            ledger::post_entry(conn, entry_id)?;
            Ok(())
        }
        "create_entry_draft" => {
            if let Some(import_id) = p.payload.get("documentImportId").and_then(|v| v.as_i64())
            {
                if auto && p.confidence != "high" {
                    return Err("Import OCR : auto seulement si confiance haute".into());
                }
                confirm_import_from_extraction(conn, import_id)?;
                return Ok(());
            }
            if let Some(invoice_id) = p.payload.get("invoiceId").and_then(|v| v.as_i64()) {
                let action = p
                    .payload
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("build_draft");
                if action == "build_draft" {
                    let entry = billing::build_invoice_entry_draft(conn, invoice_id)?;
                    // En L2, enchaîner le post si confiance haute (faible risque)
                    if auto {
                        ledger::post_entry(conn, entry.id)?;
                    }
                    return Ok(());
                }
            }
            if let Some(payslip_id) = p.payload.get("payslipId").and_then(|v| v.as_i64()) {
                hr::build_payslip_entry_draft(conn, payslip_id)?;
                return Ok(());
            }
            Err("Proposition create_entry_draft sans cible connue".into())
        }
        "issue_reminder" => {
            // Accueil HITL : le front propose d’abord le PDF local (même chemin
            // Relances / export_reminder_pdf), puis appelle accept → marque sent.
            // Jamais d’email automatique ; pas d’auto L2.
            if auto {
                return Err("Relance : pas d’auto-envoi en Phase A".into());
            }
            let rem_id = p
                .payload
                .get("reminderId")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| "Proposition relance sans reminderId".to_string())?;
            billing::mark_reminder_sent(conn, rem_id)?;
            Ok(())
        }
        "prepare_ca3" => {
            // Phase C : accepter = préparer le dossier période (snapshot + baseline).
            // Aucun post ledger / envoi — HITL pour la déclaration réelle.
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_ca3_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_ca3_dossiers(conn, &today_ymd())?;
                declarations::prepare_ca3_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_ca3_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "prepare_dsn" => {
            // Phase C2 : accepter = préparer le dossier social / DSN (snapshot).
            // Aucun export fichier ni dépôt — HITL pour l’export DSN enrichi (M10).
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_social_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_social_dossiers(conn, &today_ymd())?;
                declarations::prepare_social_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_social_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "close_checklist" => {
            // Phase C3 : accepter = préparer dossier clôture / pack greffe (snapshot).
            // Aucun verrouillage exercice ni dépôt — HITL pour clôture / ZIP / greffe.
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_closing_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_closing_dossiers(conn, &today_ymd())?;
                declarations::prepare_closing_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_closing_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "einvoice_queue" => {
            // Phase C5 : accepter = préparer dossier e-facture (file local_ready +
            // brouillons e-reporting). Aucun stub PDP submit / aucun réseau.
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            if let Some(due) = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                declarations::prepare_einvoice_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_einvoice_dossiers(conn, &today_ymd())?;
                declarations::prepare_einvoice_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_einvoice_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "prepare_is" => {
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_is_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_is_dossiers(conn, &today_ymd())?;
                declarations::prepare_is_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_is_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "prepare_liasse" => {
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_liasse_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_liasse_dossiers(conn, &today_ymd())?;
                declarations::prepare_liasse_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_liasse_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "prepare_cfe" => {
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_cfe_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_cfe_dossiers(conn, &today_ymd())?;
                declarations::prepare_cfe_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_cfe_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "prepare_cvae" => {
            if auto {
                return Err("Deadline : pas d’auto".into());
            }
            let due = p
                .payload
                .get("dueDate")
                .and_then(|v| v.as_str())
                .or_else(|| p.impact.get("dueDate").and_then(|v| v.as_str()));
            if let Some(due) = due {
                declarations::prepare_cvae_for_due_date(conn, due)?;
            } else if let Some(period_key) = p.payload.get("periodKey").and_then(|v| v.as_str()) {
                let _ = declarations::ensure_cvae_dossiers(conn, &today_ymd())?;
                declarations::prepare_cvae_dossier(conn, period_key)?;
            } else {
                let _ = declarations::ensure_cvae_dossiers(conn, &today_ymd())?;
            }
            Ok(())
        }
        "correct_integrity" => {
            if auto {
                return Err("Intégrité : pas d’auto".into());
            }
            // Accepter = dirigent a pris connaissance / va traiter dans l’écran métier
            Ok(())
        }
        "brain_advice" => {
            // Conseil Hector : ack seulement — jamais de mutation ledger / envoi
            if auto {
                return Err("Conseil Hector : pas d’auto".into());
            }
            Ok(())
        }
        "match_bank" => {
            // Phase E4 : lettrage relevé ↔ facture — HITL forever, jamais L2.
            if auto {
                return Err("Match banque : pas d’auto (HITL)".into());
            }
            let import_id = p
                .payload
                .get("documentImportId")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| "Proposition match_bank sans documentImportId".to_string())?;
            let invoice_id = p
                .payload
                .get("invoiceId")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| "Proposition match_bank sans invoiceId".to_string())?;
            let movement_index = p.payload.get("movementIndex").and_then(|v| v.as_i64());
            let _ = bank::apply_bank_match(conn, import_id, invoice_id, movement_index)?;
            Ok(())
        }
        "bank_balance_ecart" => {
            // SC-184 : écart solde relevé ↔ 512 — prise en compte HITL, zéro mutation ledger.
            if auto {
                return Err("Écart solde banque : pas d’auto (HITL)".into());
            }
            Ok(())
        }
        "purge_non_comptable" => {
            // HITL explicite : purge imports non comptables + exclusion — zéro ledger.
            if auto {
                return Err("Purge non-comptable : pas d’auto".into());
            }
            let ids: Vec<i64> = p
                .payload
                .get("documentImportIds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_i64())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let quote_ids: Vec<i64> = p
                .payload
                .get("importedQuoteIds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_i64())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if ids.is_empty() && quote_ids.is_empty() {
                return Err("Purge non-comptable : aucune pièce listée".into());
            }
            let _ = documents::purge_non_comptable_imports(conn, &ids)?;
            for qid in quote_ids {
                let _ = super::billing::purge_imported_quote(conn, qid);
            }
            // Ceinture : tout devis source=import restant.
            let _ = documents::purge_orphan_imported_quotes(conn)?;
            Ok(())
        }
        other => Err(format!("Type de proposition non géré : {other}").into()),
    }
}

/// Hector — recontrôle + (re)création de la proposition de purge. Pas de mutation ledger.
pub fn hector_recheck_imports(conn: &Connection) -> DbResult<ProposalInbox> {
    let _ = documents::scan_non_comptable_imports(conn, true)?;
    sync_proposals(conn)
}

fn confirm_import_from_extraction(conn: &Connection, import_id: i64) -> DbResult<()> {
    let doc = documents::get_document_import(conn, import_id)?;
    if doc.status != "pending_review" {
        return Err("Import déjà traité".into());
    }
    let ext = &doc.extraction;
    let doc_type = ext
        .get("docType")
        .and_then(|v| v.as_str())
        .unwrap_or(doc.doc_type.as_str())
        .to_string();
    let ht = ext
        .get("htCents")
        .and_then(|v| v.as_i64())
        .filter(|h| *h > 0)
        .ok_or_else(|| {
            "Montant HT manquant ou ambigu — ouvrez Modifier (Import) pour corriger"
                .to_string()
        })?;
    // Date de comptabilisation = date sur la pièce. Jamais la date du jour /
    // d’acceptation proposition (sinon l’import « force » la date d’import).
    let entry_date = ext
        .get("issueDate")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && parse_ymd(s).is_some())
        .map(|s| s.to_string())
        .ok_or_else(|| {
            "Date facture / pièce manquante — ouvrez Modifier (Import) et saisissez la date figurant sur le document"
                .to_string()
        })?;
    let piece = ext
        .get("invoiceNumber")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("IMP-{}", doc.id));
    let label = format!("Import {}", doc.source_file_name);
    let journal = ext
        .get("journalCode")
        .and_then(|v| v.as_str())
        .unwrap_or("ACH")
        .to_string();
    let vat_mode = ext
        .get("vatMode")
        .and_then(|v| v.as_str())
        .unwrap_or("normale")
        .to_string();
    let rate_bp = ext.get("rateBp").and_then(|v| v.as_i64()).unwrap_or(2000) as i32;
    let vat_code = ext
        .get("vatCode")
        .and_then(|v| v.as_str())
        .unwrap_or(if doc_type.starts_with("customer") {
            "T20C"
        } else {
            "T20D"
        })
        .to_string();
    let ht_account = ext
        .get("htAccount")
        .and_then(|v| v.as_str())
        .unwrap_or(if doc_type.starts_with("customer") {
            "706"
        } else {
            "607"
        })
        .to_string();
    let counterpart = ext
        .get("counterpartAccount")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let bank_direction = ext
        .get("bankDirection")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let third_party_id = ext.get("matchedThirdPartyId").and_then(|v| v.as_i64());
    let create_name = if third_party_id.is_some() {
        None
    } else {
        ext.get("supplierName")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    let create_siret = ext
        .get("supplierSiret")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let vat_cents = ext.get("vatCents").and_then(|v| v.as_i64());
    let is_credit = ext
        .get("creditNoteHint")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // Cas ambigus : pas d’acceptation silencieuse
    if matches!(vat_mode.as_str(), "autoliquidation_sous_traitance" | "autoliquidation_chantier")
    {
        return Err(
            "Autoliquidation détectée — ouvrez Modifier pour confirmer le régime TVA"
                .into(),
        );
    }
    if third_party_id.is_none() && create_name.is_none() {
        let needs_party = matches!(
            doc_type.as_str(),
            "supplier_invoice" | "customer_invoice" | "customer_quote" | "customer_order"
        );
        if needs_party {
            return Err(
                "Tiers inconnu — ouvrez Modifier pour rattacher ou créer le tiers"
                    .into(),
            );
        }
    }

    let input = ConfirmDocumentImportInput {
        doc_type,
        entry_date,
        piece_ref: piece,
        label,
        journal_code: journal,
        ht_cents: ht,
        vat_cents,
        rate_bp,
        vat_mode,
        vat_code,
        ht_account,
        counterpart_account: counterpart,
        bank_direction,
        third_party_id,
        create_supplier_name: create_name,
        create_supplier_code: None,
        create_supplier_siret: create_siret,
        is_credit_note: is_credit,
    };
    documents::confirm_document_import(conn, import_id, &input)?;
    Ok(())
}

fn format_euros_approx(cents: i64) -> String {
    let neg = cents < 0;
    let abs = cents.unsigned_abs();
    let euros = abs / 100;
    let rem = abs % 100;
    let s = format!("{euros},{rem:02}");
    if neg {
        format!("-{s}")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, SCHEMA_VERSION};
    use tempfile::tempdir;

    fn open_ws() -> (tempfile::TempDir, Connection) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p.sascompta");
        let info = db::create_workspace(&CreateWorkspaceInput {
            path: Some(path.display().to_string()),
            password: "SecretPass1".into(),
            org_name: "Test SAS".into(),
            siren: "123456782".into(),
            fiscal_year_label: "2026".into(),
            start_date: "2026-01-01".into(),
            end_date: "2026-12-31".into(),
            display_name: "Test".into(),
        })
        .unwrap();
        let conn = db::open_connection(std::path::Path::new(&info.path)).unwrap();
        (dir, conn)
    }

    #[test]
    fn schema_includes_proposals_and_default_l1() {
        let (_dir, conn) = open_ws();
        let version: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION.to_string());
        let level = get_autonomy_level(&conn).unwrap();
        assert_eq!(level, "L1");
        set_autonomy_level(&conn, "L2").unwrap();
        assert_eq!(get_autonomy_level(&conn).unwrap(), "L2");
        assert!(set_autonomy_level(&conn, "L4").is_err());
    }

    #[test]
    fn ocr_confidence_thresholds() {
        assert_eq!(ocr_confidence_label(0.9), "high");
        assert_eq!(ocr_confidence_label(0.5), "medium");
        assert_eq!(ocr_confidence_label(0.2), "low");
    }

    #[test]
    fn l0_blocks_accept() {
        let (_dir, conn) = open_ws();
        set_autonomy_level(&conn, "L0").unwrap();
        upsert_open_proposal(
            &conn,
            &ProposalSeed {
                proposal_type: "correct_integrity".into(),
                title: "Test".into(),
                rationale: "r".into(),
                rationale_detail: None,
                impact: json!({}),
                confidence: "high".into(),
                provenance: "test".into(),
                provenance_key: "test:1".into(),
                domain: "integrity".into(),
                payload: json!({ "kind": "test" }),
                nav_target: None,
                risk_if_ignored: None,
            },
        )
        .unwrap();
        let p = list_proposals(&conn, Some("open")).unwrap();
        assert_eq!(p.len(), 1);
        assert!(accept_proposal(&conn, p[0].id).is_err());
    }

    #[test]
    fn dismiss_requires_reason_and_blocks_deadline() {
        let (_dir, conn) = open_ws();
        upsert_open_proposal(
            &conn,
            &ProposalSeed {
                proposal_type: "prepare_ca3".into(),
                title: "CA3".into(),
                rationale: "r".into(),
                rationale_detail: None,
                impact: json!({}),
                confidence: "medium".into(),
                provenance: "cal".into(),
                provenance_key: "deadline:tva-test".into(),
                domain: "deadline".into(),
                payload: json!({}),
                nav_target: Some("tva".into()),
                risk_if_ignored: None,
            },
        )
        .unwrap();
        let id = list_proposals(&conn, Some("open")).unwrap()[0].id;
        assert!(dismiss_proposal(&conn, id, "").is_err());
        assert!(dismiss_proposal(&conn, id, "plus tard").is_err());
        let snoozed = snooze_proposal(&conn, id, "2099-12-31").unwrap();
        assert_eq!(snoozed.status, "snoozed");
    }

    #[test]
    fn low_confidence_never_l2_auto() {
        let (_dir, conn) = open_ws();
        set_autonomy_level(&conn, "L2").unwrap();
        upsert_open_proposal(
            &conn,
            &ProposalSeed {
                proposal_type: "create_entry_draft".into(),
                title: "Import flou".into(),
                rationale: "r".into(),
                rationale_detail: None,
                impact: json!({}),
                confidence: "low".into(),
                provenance: "import".into(),
                provenance_key: "import:999".into(),
                domain: "import".into(),
                payload: json!({ "documentImportId": 999 }),
                nav_target: Some("import-docs".into()),
                risk_if_ignored: None,
            },
        )
        .unwrap();
        let n = apply_l2_autopilot(&conn).unwrap();
        assert_eq!(n, 0);
        let still = list_proposals(&conn, Some("open")).unwrap();
        assert_eq!(still.len(), 1);
        assert_eq!(still[0].status, "open");
    }

    #[test]
    fn confirm_import_rejects_missing_piece_date() {
        let (_dir, conn) = open_ws();
        let now = now_iso();
        conn.execute(
            "INSERT INTO document_import(
                doc_type, source_file_name, stored_path, mime_type, extraction_method,
                extraction_json, confidence, status, entry_id, created_at, confirmed_at
             ) VALUES (
                'supplier_invoice', 'fa.pdf', '/tmp/fa.pdf', 'application/pdf', 'manual',
                ?1, 0.95, 'pending_review', NULL, ?2, NULL
             )",
            params![
                json!({
                    "docType": "supplier_invoice",
                    "htCents": 10_000,
                    "vatCents": 2_000,
                    "rateBp": 2000,
                    "vatMode": "normale",
                    "vatCode": "T20D",
                    "htAccount": "606",
                    "counterpartAccount": "401",
                    "journalCode": "ACH",
                    "supplierName": "Fournisseur X",
                    "matchedThirdPartyId": null
                })
                .to_string(),
                now
            ],
        )
        .unwrap();
        let import_id = conn.last_insert_rowid();
        upsert_open_proposal(
            &conn,
            &ProposalSeed {
                proposal_type: "create_entry_draft".into(),
                title: "Import sans date".into(),
                rationale: "r".into(),
                rationale_detail: None,
                impact: json!({}),
                confidence: "high".into(),
                provenance: "import".into(),
                provenance_key: format!("import:{import_id}"),
                domain: "import".into(),
                payload: json!({ "documentImportId": import_id }),
                nav_target: Some("import-docs".into()),
                risk_if_ignored: None,
            },
        )
        .unwrap();
        let id = list_proposals(&conn, Some("open")).unwrap()[0].id;
        let err = accept_proposal(&conn, id).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("Date facture") || msg.contains("pièce") || msg.contains("Modifier"),
            "attendu rejet date pièce, got: {msg}"
        );
    }

    #[test]
    fn sync_runs_on_empty_workspace() {
        let (_dir, conn) = open_ws();
        let inbox = sync_proposals(&conn).unwrap();
        assert_eq!(inbox.autonomy_level, "L1");
        assert!(inbox.health.ok || inbox.health.bilan_ecart_cents == 0);
    }

    #[test]
    fn hector_purge_proposal_hitl_no_ledger() {
        use crate::db::documents;

        let (_dir, conn) = open_ws();
        let now = now_iso();
        conn.execute(
            "INSERT INTO document_import(
                doc_type, source_file_name, stored_path, mime_type,
                extraction_method, extraction_json, confidence, status,
                created_at, source_fingerprint, source_origin_path
             ) VALUES (
                'unknown', 'bruit-cgv.pdf', '', 'application/pdf',
                'none', '{}', 0.05, 'pending_review',
                ?1, 'fp-hector-noise', '/tmp/bruit-cgv.pdf'
             )",
            params![now],
        )
        .unwrap();
        let doc_id = conn.last_insert_rowid();

        let inbox = hector_recheck_imports(&conn).unwrap();
        let purge = inbox
            .proposals
            .iter()
            .find(|p| p.proposal_type == "purge_non_comptable")
            .expect("purge proposal");
        assert!(purge.title.contains("Hector"));
        let before_entries: i64 = conn
            .query_row("SELECT COUNT(*) FROM entry", [], |r| r.get(0))
            .unwrap();
        accept_proposal(&conn, purge.id).unwrap();
        assert!(documents::get_document_import(&conn, doc_id).is_err());
        let after_entries: i64 = conn
            .query_row("SELECT COUNT(*) FROM entry", [], |r| r.get(0))
            .unwrap();
        assert_eq!(before_entries, after_entries);
        assert!(documents::is_excluded(&conn, Some("fp-hector-noise"), None).unwrap());
    }

    #[test]
    fn deadline_seeds_include_dsn_cloture_einvoice() {
        let fy = FiscalYear {
            id: 1,
            label: "2026".into(),
            start_date: "2026-01-01".into(),
            end_date: "2026-12-31".into(),
            status: "open".into(),
        };
        let org = Organization {
            id: 1,
            name: "Demo".into(),
            siren: "123456782".into(),
            siret: None,
            legal_form: "SAS".into(),
            vat_regime: "reel_mensuel".into(),
            address: None,
            capital_cents: 0,
            email: None,
            iban: None,
            bic: None,
            invoice_billing_notes: None,
            cfe_enabled: false,
            cvae_enabled: false,
        };
        let seeds = build_deadline_seeds("2026-08-20", &fy, &org);
        let kinds: Vec<_> = seeds.iter().map(|s| s.kind.as_str()).collect();
        assert!(kinds.contains(&"tva"));
        assert!(kinds.contains(&"dsn"));
        assert!(kinds.contains(&"cloture"));
        assert!(kinds.contains(&"einvoice"));
        assert!(kinds.contains(&"ag"));
        assert!(kinds.contains(&"depot"));
        assert!(kinds.contains(&"is"));
        assert!(kinds.contains(&"liasse"));
        assert!(!kinds.contains(&"cfe"));
        assert!(!kinds.contains(&"cvae"));
        let dsn = seeds.iter().find(|s| s.kind == "dsn").unwrap();
        assert_eq!(dsn.proposal_type, "prepare_dsn");
        assert_eq!(dsn.nav, "paie");
        assert_eq!(dsn.due_date, "2026-09-05");
        let cloture = seeds.iter().find(|s| s.kind == "cloture").unwrap();
        assert_eq!(cloture.nav, "cloture");
        let einv = seeds.iter().find(|s| s.kind == "einvoice").unwrap();
        assert_eq!(einv.nav, "einvoice");
        assert_eq!(einv.proposal_type, "einvoice_queue");
        let is = seeds.iter().find(|s| s.kind == "is").unwrap();
        assert_eq!(is.proposal_type, "prepare_is");
        assert_eq!(is.nav, "tva");
        assert_eq!(is.due_date, "2026-09-15");
    }

    #[test]
    fn deadline_seeds_include_cfe_cvae_when_enabled() {
        let fy = FiscalYear {
            id: 1,
            label: "2026".into(),
            start_date: "2026-01-01".into(),
            end_date: "2026-12-31".into(),
            status: "open".into(),
        };
        let org = Organization {
            id: 1,
            name: "Demo".into(),
            siren: "123456782".into(),
            siret: None,
            legal_form: "SAS".into(),
            vat_regime: "reel_mensuel".into(),
            address: None,
            capital_cents: 0,
            email: None,
            iban: None,
            bic: None,
            invoice_billing_notes: None,
            cfe_enabled: true,
            cvae_enabled: true,
        };
        let seeds = build_deadline_seeds("2026-11-20", &fy, &org);
        let kinds: Vec<_> = seeds.iter().map(|s| s.kind.as_str()).collect();
        assert!(kinds.contains(&"cfe"));
        assert!(kinds.contains(&"cvae"));
        let cfe = seeds.iter().find(|s| s.kind == "cfe").unwrap();
        assert_eq!(cfe.proposal_type, "prepare_cfe");
        assert_eq!(cfe.due_date, "2026-12-15");
    }
}
