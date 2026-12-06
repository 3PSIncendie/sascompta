//! Phase E4 / SC-181 / SC-184 — banque avancée : match, SEPA HITL, solde relevé ↔ 512.
//!
//! - `match_bank` : relevé `bank_statement` pending + facture ouverte, montant exact ;
//!   acceptation = BQ 512/411 postée + paiement lié (**sans** 2ᵉ écriture BQ).
//! - SC-181 : OFX/CSV multi-mouvements → un candidat / proposition par mouvement pending.
//! - SC-184 : solde de clôture relevé vs ledger 512 (ou compte configuré) → proposition
//!   `bank_balance_ecart` (HITL ack, **jamais** auto-post).
//! - Ignore mouvement : marque `ignored` (HITL) — **aucun** post ledger ; confirme le relevé
//!   quand plus aucun `pending` (entry_id = dernier match ou NULL si tout ignoré).
//! - SEPA sortant : fichier local pain.001.001.03, **jamais** sans `hitl_confirmed`.
//! - Jamais d’auto L2 sur match, ignore, écart solde ou SEPA.

use super::bank_statement_parse::{
    bank_account_from_extraction, closing_balance_from_extraction, movements_from_extraction,
    write_movements_to_extraction,
};
use super::{billing, documents, ledger, tax, DbResult};
use crate::models::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn today_ymd() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

pub fn migrate_bank(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS sepa_outbound_run (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            created_at TEXT NOT NULL,
            execution_date TEXT NOT NULL,
            amount_cents INTEGER NOT NULL CHECK (amount_cents > 0),
            creditor_name TEXT NOT NULL,
            creditor_iban TEXT NOT NULL,
            creditor_bic TEXT,
            remittance TEXT,
            payload_path TEXT NOT NULL,
            hitl_confirmed INTEGER NOT NULL DEFAULT 0
                CHECK (hitl_confirmed IN (0, 1)),
            status TEXT NOT NULL DEFAULT 'exported'
                CHECK (status IN ('exported','cancelled')),
            invoice_id INTEGER REFERENCES invoice(id),
            end_to_end_id TEXT NOT NULL UNIQUE
        );

        CREATE INDEX IF NOT EXISTS idx_sepa_outbound_created
            ON sepa_outbound_run(created_at DESC);
        "#,
    )?;
    Ok(())
}

fn json_i64(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| {
        x.as_i64()
            .or_else(|| x.as_f64().map(|f| f as i64))
            .or_else(|| x.as_str().and_then(|s| s.replace(',', ".").parse().ok()))
    })
}

fn json_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

fn bank_amount_cents(extraction: &Value) -> i64 {
    json_i64(extraction, "ttcCents")
        .or_else(|| json_i64(extraction, "htCents"))
        .or_else(|| json_i64(extraction, "confirmedHtCents"))
        .unwrap_or(0)
        .abs()
}

fn bank_direction_hint(extraction: &Value) -> String {
    json_str(extraction, "bankDirection")
        .or_else(|| json_str(extraction, "confirmedBankDirection"))
        .unwrap_or("credit")
        .to_lowercase()
}

fn normalize_iban(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn validate_iban(iban: &str) -> DbResult<()> {
    let iban = normalize_iban(iban);
    if iban.len() < 15 || iban.len() > 34 {
        return Err("IBAN créditeur invalide (longueur)".into());
    }
    if !iban.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("IBAN créditeur invalide".into());
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

struct MovementMatchSlice {
    amount_cents: i64,
    direction: String,
    issue_date: Option<String>,
    label: Option<String>,
    name: Option<String>,
    movement_index: Option<i64>,
}

fn match_slices_for_doc(doc: &DocumentImport) -> Vec<MovementMatchSlice> {
    let movements = movements_from_extraction(&doc.extraction);
    if !movements.is_empty() {
        return movements
            .into_iter()
            .filter(|m| m.status == "pending" && m.amount_cents > 0)
            .map(|m| MovementMatchSlice {
                amount_cents: m.amount_cents,
                direction: m.direction.clone(),
                issue_date: m.date.clone(),
                label: m.label.clone(),
                name: m.name.clone(),
                movement_index: Some(m.index),
            })
            .collect();
    }
    let amount = bank_amount_cents(&doc.extraction);
    if amount <= 0 {
        return Vec::new();
    }
    vec![MovementMatchSlice {
        amount_cents: amount,
        direction: bank_direction_hint(&doc.extraction),
        issue_date: json_str(&doc.extraction, "issueDate").map(|s| s.to_string()),
        label: json_str(&doc.extraction, "invoiceNumber").map(|s| s.to_string()),
        name: json_str(&doc.extraction, "matchedThirdPartyName")
            .or_else(|| json_str(&doc.extraction, "supplierName"))
            .map(|s| s.to_string()),
        movement_index: None,
    }]
}

/// Liste les candidats exacts relevé pending ↔ reste dû facture (crédits clients).
/// Un candidat par **mouvement** (OFX/CSV multi-lignes) ou mono-ligne legacy.
pub fn list_bank_match_candidates(conn: &Connection) -> DbResult<Vec<BankMatchCandidate>> {
    let docs = documents::list_document_imports(conn, Some("pending_review"))?;
    let invoices = billing::list_invoices(conn)?;
    let mut out = Vec::new();

    for doc in docs {
        if doc.doc_type != "bank_statement" {
            continue;
        }
        let matched_tp = json_i64(&doc.extraction, "matchedThirdPartyId");
        let doc_matched_name = json_str(&doc.extraction, "matchedThirdPartyName")
            .or_else(|| json_str(&doc.extraction, "supplierName"))
            .map(|s| s.to_lowercase());

        for slice in match_slices_for_doc(&doc) {
            let direction = slice.direction.to_lowercase();
            let mov_name = slice
                .name
                .as_ref()
                .or(slice.label.as_ref())
                .map(|s| s.to_lowercase());
            let matched_name = mov_name.or_else(|| doc_matched_name.clone());

            for inv in &invoices {
                if inv.kind == "credit_note" {
                    continue;
                }
                if !matches!(
                    inv.status.as_str(),
                    "issued" | "sent" | "partially_paid"
                ) {
                    continue;
                }
                let remaining = inv.ttc_cents - inv.paid_cents;
                if remaining <= 0 || remaining != slice.amount_cents {
                    continue;
                }
                // Direction debit stricte sans indice de tiers → ignorer (évite faux positifs sorties).
                if direction == "debit" && matched_tp.is_none() && matched_name.is_none() {
                    continue;
                }
                let party_matched = matched_tp == Some(inv.third_party_id)
                    || matched_name
                        .as_ref()
                        .map(|n| {
                            inv.third_party_name.to_lowercase().contains(n)
                                || n.contains(&inv.third_party_name.to_lowercase())
                        })
                        .unwrap_or(false);
                if direction == "debit" && !party_matched && matched_tp.is_none() {
                    continue;
                }
                let confidence = if party_matched { "high" } else { "medium" };
                out.push(BankMatchCandidate {
                    document_import_id: doc.id,
                    source_file_name: doc.source_file_name.clone(),
                    amount_cents: slice.amount_cents,
                    bank_direction: "credit".into(),
                    issue_date: slice.issue_date.clone(),
                    invoice_id: inv.id,
                    invoice_number: inv.number.clone(),
                    invoice_remaining_cents: remaining,
                    third_party_id: inv.third_party_id,
                    third_party_code: inv.third_party_code.clone(),
                    third_party_name: inv.third_party_name.clone(),
                    confidence: confidence.into(),
                    party_matched,
                    movement_index: slice.movement_index,
                    movement_label: slice.label.clone().or(slice.name.clone()),
                });
            }
        }
    }

    out.sort_by(|a, b| {
        b.party_matched
            .cmp(&a.party_matched)
            .then(a.document_import_id.cmp(&b.document_import_id))
            .then(
                a.movement_index
                    .unwrap_or(-1)
                    .cmp(&b.movement_index.unwrap_or(-1)),
            )
            .then(a.invoice_id.cmp(&b.invoice_id))
    });
    Ok(out)
}

/// Applique le match : BQ 512/411 postée + paiement lié (pas de 2ᵉ BQ).
/// Multi-lignes : lettre un mouvement (`movement_index`) ; le relevé reste en revue
/// tant qu’il reste des mouvements `pending`. Mono-ligne : confirme l’import.
pub fn apply_bank_match(
    conn: &Connection,
    import_id: i64,
    invoice_id: i64,
    movement_index: Option<i64>,
) -> DbResult<BankMatchResult> {
    let doc = documents::get_document_import(conn, import_id)?;
    if doc.doc_type != "bank_statement" {
        return Err("Match banque réservé aux relevés (bank_statement)".into());
    }
    if doc.status != "pending_review" {
        return Err("Relevé déjà confirmé ou non en revue — match impossible".into());
    }
    let mut movements = movements_from_extraction(&doc.extraction);
    let multi = !movements.is_empty();
    // Mono-ligne legacy : une seule confirmation (entry_id déjà posé = interdit).
    if !multi && doc.entry_id.is_some() {
        return Err("Relevé déjà confirmé ou non en revue — match impossible".into());
    }

    let inv = billing::get_invoice(conn, invoice_id)?;
    if matches!(inv.status.as_str(), "draft" | "cancelled" | "paid") {
        return Err("Facture non éligible au lettrage banque".into());
    }
    if inv.kind == "credit_note" {
        return Err("Match banque non applicable aux avoirs".into());
    }
    let remaining = inv.ttc_cents - inv.paid_cents;

    let (amount, entry_date, piece_hint, resolved_index) = if multi {
        let idx = match movement_index {
            Some(i) => i,
            None if movements.iter().filter(|m| m.status == "pending").count() == 1 => {
                movements
                    .iter()
                    .find(|m| m.status == "pending")
                    .map(|m| m.index)
                    .unwrap()
            }
            None => {
                return Err(
                    "Relevé multi-lignes : précisez movementIndex pour le lettrage".into(),
                );
            }
        };
        let mov = movements
            .iter()
            .find(|m| m.index == idx)
            .ok_or_else(|| format!("Mouvement #{idx} introuvable sur le relevé"))?;
        if mov.status != "pending" {
            return Err(format!("Mouvement #{idx} déjà traité ({})", mov.status).into());
        }
        if mov.amount_cents <= 0 || mov.amount_cents != remaining {
            return Err(format!(
                "Montant mouvement ({}) ≠ reste dû facture ({remaining})",
                mov.amount_cents
            )
            .into());
        }
        let date = mov
            .date
            .clone()
            .or_else(|| json_str(&doc.extraction, "issueDate").map(|s| s.to_string()))
            .unwrap_or_else(today_ymd);
        let piece = mov
            .fitid
            .clone()
            .or_else(|| mov.label.clone())
            .unwrap_or_else(|| format!("BQ-IMP-{}-{}", doc.id, idx));
        (mov.amount_cents, date, piece, Some(idx))
    } else {
        let amount = bank_amount_cents(&doc.extraction);
        if amount <= 0 || amount != remaining {
            return Err(format!(
                "Montant relevé ({amount}) ≠ reste dû facture ({remaining})"
            )
            .into());
        }
        let entry_date = json_str(&doc.extraction, "issueDate")
            .map(|s| s.to_string())
            .unwrap_or_else(today_ymd);
        let piece = json_str(&doc.extraction, "invoiceNumber")
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("BQ-IMP-{}", doc.id));
        (amount, entry_date, piece, None)
    };

    let inv_label = inv
        .number
        .clone()
        .unwrap_or_else(|| format!("FAC-{}", inv.id));
    let label = match resolved_index {
        Some(i) => format!(
            "Encaissement {inv_label} (relevé {} · mvt #{i})",
            doc.source_file_name
        ),
        None => format!("Encaissement {inv_label} (relevé {})", doc.source_file_name),
    };

    let lines = vec![
        EntryLineInput {
            account_number: "512".into(),
            label: Some("Banque".into()),
            debit_cents: amount,
            credit_cents: 0,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        },
        EntryLineInput {
            account_number: "411".into(),
            label: Some(format!("Client {}", inv.third_party_code)),
            debit_cents: 0,
            credit_cents: amount,
            vat_code: None,
            third_party_id: Some(inv.third_party_id),
            comp_aux_type: Some("client".into()),
            comp_aux_num: Some(inv.third_party_code.clone()),
        },
    ];

    super::closing::ensure_open_fiscal_years_for_import(conn, &entry_date)?;

    let tx = conn.unchecked_transaction()?;
    let draft = ledger::create_draft(
        &tx,
        &CreateEntryInput {
            journal_code: "BQ".into(),
            entry_date: entry_date.clone(),
            piece_ref: piece_hint.clone(),
            label: label.clone(),
            lines,
        },
    )?;
    if !doc.stored_path.trim().is_empty() {
        let mime = doc.mime_type.clone();
        if let Err(e) = ledger::add_attachment(
            &tx,
            draft.id,
            &doc.source_file_name,
            &doc.stored_path,
            mime,
        ) {
            let _ = ledger::delete_draft(&tx, draft.id);
            return Err(e);
        }
    }
    let entry = match ledger::post_entry(&tx, draft.id) {
        Ok(e) => e,
        Err(e) => {
            let _ = ledger::delete_draft(&tx, draft.id);
            return Err(e);
        }
    };

    let mut extraction = doc.extraction.clone();
    let mut still_pending = false;
    if multi {
        if let Some(idx) = resolved_index {
            if let Some(mov) = movements.iter_mut().find(|m| m.index == idx) {
                mov.status = "matched".into();
                mov.matched_invoice_id = Some(invoice_id);
                mov.entry_id = Some(entry.id);
            }
        }
        write_movements_to_extraction(&mut extraction, &movements);
        still_pending = movements.iter().any(|m| m.status == "pending");
        if let Some(obj) = extraction.as_object_mut() {
            obj.insert("lastMatchedInvoiceId".into(), json!(invoice_id));
            obj.insert("lastMatchedEntryId".into(), json!(entry.id));
            obj.insert("lastMatchedMovementIndex".into(), json!(resolved_index));
            if let Some(ref num) = entry.ecriture_num {
                obj.insert("lastMatchedEcritureNum".into(), json!(num));
            }
            if !still_pending {
                obj.insert("confirmedDocType".into(), json!("bank_statement"));
                obj.insert("confirmedHtCents".into(), json!(amount));
                obj.insert("confirmedJournal".into(), json!("BQ"));
                obj.insert("confirmedEntryId".into(), json!(entry.id));
                obj.insert("confirmedBankDirection".into(), json!("credit"));
                obj.insert("confirmedMatchInvoiceId".into(), json!(invoice_id));
                obj.insert("confirmedVatMode".into(), json!("sans"));
                if let Some(ref num) = entry.ecriture_num {
                    obj.insert("confirmedEcritureNum".into(), json!(num));
                }
            }
        }
    } else if let Some(obj) = extraction.as_object_mut() {
        obj.insert("confirmedDocType".into(), json!("bank_statement"));
        obj.insert("confirmedHtCents".into(), json!(amount));
        obj.insert("confirmedJournal".into(), json!("BQ"));
        obj.insert("confirmedEntryId".into(), json!(entry.id));
        obj.insert("confirmedBankDirection".into(), json!("credit"));
        obj.insert("confirmedMatchInvoiceId".into(), json!(invoice_id));
        obj.insert("confirmedVatMode".into(), json!("sans"));
        if let Some(ref num) = entry.ecriture_num {
            obj.insert("confirmedEcritureNum".into(), json!(num));
        }
    }

    let now = now_iso();
    let updated = if still_pending {
        tx.execute(
            "UPDATE document_import SET
                doc_type = 'bank_statement',
                extraction_json = ?1
             WHERE id = ?2 AND status = 'pending_review'",
            params![extraction.to_string(), import_id],
        )?
    } else {
        tx.execute(
            "UPDATE document_import SET
                doc_type = 'bank_statement',
                extraction_json = ?1,
                status = 'confirmed',
                entry_id = ?2,
                confirmed_at = ?3
             WHERE id = ?4 AND status = 'pending_review'",
            params![extraction.to_string(), entry.id, now, import_id],
        )?
    };
    if updated != 1 {
        return Err(
            "Confirmation concurrente — aucun double post n'a été créé".into(),
        );
    }

    let payment = billing::link_bank_payment(
        &tx,
        invoice_id,
        entry.id,
        amount,
        &entry_date,
        Some(&piece_hint),
    )?;
    tx.commit()?;

    Ok(BankMatchResult {
        document_import_id: import_id,
        invoice_id,
        entry_id: entry.id,
        payment,
        movement_index: resolved_index,
        import_still_pending: still_pending,
    })
}

/// Liste les mouvements `pending` / `ignored` des relevés encore en revue (HITL).
pub fn list_pending_bank_movements(conn: &Connection) -> DbResult<Vec<BankPendingMovement>> {
    let docs = documents::list_document_imports(conn, Some("pending_review"))?;
    let candidates = list_bank_match_candidates(conn)?;
    let mut out = Vec::new();
    for doc in docs {
        if doc.doc_type != "bank_statement" {
            continue;
        }
        let movements = movements_from_extraction(&doc.extraction);
        for m in movements {
            if m.status != "pending" && m.status != "ignored" {
                continue;
            }
            let has_match = candidates.iter().any(|c| {
                c.document_import_id == doc.id && c.movement_index == Some(m.index)
            });
            out.push(BankPendingMovement {
                document_import_id: doc.id,
                source_file_name: doc.source_file_name.clone(),
                movement_index: m.index,
                amount_cents: m.amount_cents,
                bank_direction: m.direction.clone(),
                movement_date: m.date.clone(),
                movement_label: m.label.clone().or_else(|| m.name.clone()),
                status: m.status.clone(),
                ignore_reason: m.ignore_reason.clone(),
                has_match_candidate: has_match,
            });
        }
    }
    out.sort_by(|a, b| {
        a.document_import_id
            .cmp(&b.document_import_id)
            .then(a.movement_index.cmp(&b.movement_index))
    });
    Ok(out)
}

fn last_matched_entry_id(
    movements: &[super::bank_statement_parse::BankStatementMovement],
) -> Option<i64> {
    movements
        .iter()
        .rev()
        .find(|m| m.status == "matched")
        .and_then(|m| m.entry_id)
}

/// Ignore un mouvement OFX/CSV — **aucun** post ledger (HITL forever).
pub fn ignore_bank_movement(
    conn: &Connection,
    import_id: i64,
    movement_index: i64,
    reason: Option<&str>,
) -> DbResult<BankIgnoreResult> {
    let doc = documents::get_document_import(conn, import_id)?;
    if doc.doc_type != "bank_statement" {
        return Err("Ignore mouvement réservé aux relevés (bank_statement)".into());
    }
    if doc.status != "pending_review" {
        return Err("Relevé déjà confirmé ou non en revue — ignore impossible".into());
    }
    let mut movements = movements_from_extraction(&doc.extraction);
    if movements.is_empty() {
        return Err(
            "Relevé mono-ligne legacy : ignore multi-mouvements uniquement (OFX/CSV)".into(),
        );
    }
    let mov = movements
        .iter_mut()
        .find(|m| m.index == movement_index)
        .ok_or_else(|| format!("Mouvement #{movement_index} introuvable sur le relevé"))?;
    if mov.status == "matched" {
        return Err(format!(
            "Mouvement #{movement_index} déjà lettré — ignore interdit (contrepassation séparée)"
        )
        .into());
    }
    if mov.status == "ignored" {
        return Err(format!("Mouvement #{movement_index} déjà ignoré").into());
    }
    if mov.status != "pending" {
        return Err(format!(
            "Mouvement #{movement_index} non ignoreable (status {})",
            mov.status
        )
        .into());
    }
    let reason_trim = reason.map(str::trim).filter(|s| !s.is_empty()).map(|s| s.to_string());
    mov.status = "ignored".into();
    mov.matched_invoice_id = None;
    mov.entry_id = None;
    mov.ignore_reason = reason_trim;

    let mut extraction = doc.extraction.clone();
    write_movements_to_extraction(&mut extraction, &movements);
    if let Some(obj) = extraction.as_object_mut() {
        obj.insert("lastIgnoredMovementIndex".into(), json!(movement_index));
        obj.insert("lastIgnoredAt".into(), json!(now_iso()));
        obj.insert("lastIgnoredHitl".into(), json!(true));
    }

    let still_pending = movements.iter().any(|m| m.status == "pending");
    let now = now_iso();
    let (import_status, entry_id) = if still_pending {
        let updated = conn.execute(
            "UPDATE document_import SET extraction_json = ?1
             WHERE id = ?2 AND status = 'pending_review'",
            params![extraction.to_string(), import_id],
        )?;
        if updated != 1 {
            return Err("Mise à jour concurrente — ignore non appliqué".into());
        }
        ("pending_review".into(), None)
    } else {
        let entry_id = last_matched_entry_id(&movements);
        if let Some(obj) = extraction.as_object_mut() {
            obj.insert("confirmedDocType".into(), json!("bank_statement"));
            obj.insert("confirmedJournal".into(), json!("BQ"));
            obj.insert("confirmedVatMode".into(), json!("sans"));
            obj.insert("confirmedViaIgnore".into(), json!(true));
            if let Some(eid) = entry_id {
                obj.insert("confirmedEntryId".into(), json!(eid));
            }
        }
        let updated = match entry_id {
            Some(eid) => conn.execute(
                "UPDATE document_import SET
                    extraction_json = ?1,
                    status = 'confirmed',
                    entry_id = ?2,
                    confirmed_at = ?3
                 WHERE id = ?4 AND status = 'pending_review'",
                params![extraction.to_string(), eid, now, import_id],
            )?,
            None => conn.execute(
                "UPDATE document_import SET
                    extraction_json = ?1,
                    status = 'confirmed',
                    entry_id = NULL,
                    confirmed_at = ?2
                 WHERE id = ?3 AND status = 'pending_review'",
                params![extraction.to_string(), now, import_id],
            )?,
        };
        if updated != 1 {
            return Err("Mise à jour concurrente — ignore non appliqué".into());
        }
        ("confirmed".into(), entry_id)
    };
    let _ = entry_id;

    Ok(BankIgnoreResult {
        document_import_id: import_id,
        movement_index,
        status: "ignored".into(),
        import_still_pending: still_pending,
        import_status,
    })
}

/// Restaure un mouvement `ignored` → `pending` tant que le relevé est en revue.
pub fn restore_bank_movement(
    conn: &Connection,
    import_id: i64,
    movement_index: i64,
) -> DbResult<BankIgnoreResult> {
    let doc = documents::get_document_import(conn, import_id)?;
    if doc.doc_type != "bank_statement" {
        return Err("Restore mouvement réservé aux relevés (bank_statement)".into());
    }
    if doc.status != "pending_review" {
        return Err(
            "Relevé déjà confirmé — restore impossible (réouvrir la revue non supporté)".into(),
        );
    }
    let mut movements = movements_from_extraction(&doc.extraction);
    let mov = movements
        .iter_mut()
        .find(|m| m.index == movement_index)
        .ok_or_else(|| format!("Mouvement #{movement_index} introuvable sur le relevé"))?;
    if mov.status != "ignored" {
        return Err(format!(
            "Mouvement #{movement_index} n’est pas ignoré (status {})",
            mov.status
        )
        .into());
    }
    mov.status = "pending".into();
    mov.ignore_reason = None;

    let mut extraction = doc.extraction.clone();
    write_movements_to_extraction(&mut extraction, &movements);

    let updated = conn.execute(
        "UPDATE document_import SET extraction_json = ?1
         WHERE id = ?2 AND status = 'pending_review'",
        params![extraction.to_string(), import_id],
    )?;
    if updated != 1 {
        return Err("Mise à jour concurrente — restore non appliqué".into());
    }

    Ok(BankIgnoreResult {
        document_import_id: import_id,
        movement_index,
        status: "pending".into(),
        import_still_pending: true,
        import_status: "pending_review".into(),
    })
}

fn account_bank_totals(
    conn: &Connection,
    account_prefix: &str,
    as_of: Option<&str>,
) -> DbResult<(i64, i64)> {
    let like = format!("{}%", account_prefix.trim());
    let row: Result<(i64, i64), _> = if let Some(as_of) = as_of.filter(|s| !s.is_empty()) {
        conn.query_row(
            "SELECT COALESCE(SUM(el.debit_cents), 0), COALESCE(SUM(el.credit_cents), 0)
             FROM entry_line el
             JOIN entry e ON e.id = el.entry_id
             JOIN account a ON a.id = el.account_id
             WHERE e.status = 'posted' AND a.number LIKE ?1 AND e.entry_date <= ?2",
            params![like, as_of],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    } else {
        conn.query_row(
            "SELECT COALESCE(SUM(el.debit_cents), 0), COALESCE(SUM(el.credit_cents), 0)
             FROM entry_line el
             JOIN entry e ON e.id = el.entry_id
             JOIN account a ON a.id = el.account_id
             WHERE e.status = 'posted' AND a.number LIKE ?1",
            params![like],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    };
    Ok(row.unwrap_or((0, 0)))
}

fn account_512_totals(conn: &Connection) -> DbResult<(i64, i64)> {
    account_bank_totals(conn, "512", None)
}

/// Liste les écarts solde de clôture relevé ↔ ledger (HITL, jamais auto).
/// Sources : relevés `pending_review` / `confirmed` avec `bankClosingBalanceCents`.
pub fn list_bank_balance_ecarts(conn: &Connection) -> DbResult<Vec<BankBalanceEcart>> {
    let mut docs = documents::list_document_imports(conn, Some("pending_review"))?;
    docs.extend(documents::list_document_imports(conn, Some("confirmed"))?);
    let mut out = Vec::new();

    for doc in docs {
        if doc.doc_type != "bank_statement" {
            continue;
        }
        let (Some(statement_cents), statement_date) =
            closing_balance_from_extraction(&doc.extraction)
        else {
            continue;
        };
        let bank_account = bank_account_from_extraction(&doc.extraction);
        let (debit, credit) =
            account_bank_totals(conn, &bank_account, statement_date.as_deref())?;
        let ledger_cents = debit - credit;
        let ecart = statement_cents - ledger_cents;
        if ecart == 0 {
            continue;
        }
        let movs = movements_from_extraction(&doc.extraction);
        let pending_movements = if movs.is_empty() {
            if doc.status == "pending_review" {
                1
            } else {
                0
            }
        } else {
            movs.iter().filter(|m| m.status == "pending").count() as i64
        };
        out.push(BankBalanceEcart {
            document_import_id: doc.id,
            source_file_name: doc.source_file_name.clone(),
            import_status: doc.status.clone(),
            bank_account,
            statement_balance_cents: statement_cents,
            statement_balance_date: statement_date,
            ledger_balance_cents: ledger_cents,
            ecart_cents: ecart,
            pending_movements,
        });
    }

    out.sort_by(|a, b| {
        b.ecart_cents
            .abs()
            .cmp(&a.ecart_cents.abs())
            .then(a.document_import_id.cmp(&b.document_import_id))
    });
    Ok(out)
}

pub fn bank_reconciliation_snapshot(conn: &Connection) -> DbResult<BankReconciliationSnapshot> {
    let (debit, credit) = account_512_totals(conn)?;
    let pending_docs: Vec<_> = documents::list_document_imports(conn, Some("pending_review"))?
        .into_iter()
        .filter(|d| d.doc_type == "bank_statement")
        .collect();
    let pending = pending_docs.len() as i64;
    let mut pending_movements: i64 = 0;
    for d in &pending_docs {
        let movs = movements_from_extraction(&d.extraction);
        if movs.is_empty() {
            pending_movements += 1;
        } else {
            pending_movements += movs.iter().filter(|m| m.status == "pending").count() as i64;
        }
    }
    let matches = list_bank_match_candidates(conn)?.len() as i64;
    let ecarts = list_bank_balance_ecarts(conn)?;
    let open_balance_ecarts = ecarts.len() as i64;
    let primary = ecarts.first();
    let sepa_n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sepa_outbound_run WHERE status = 'exported'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let notes = if open_balance_ecarts > 0 {
        format!(
            "Instantané 512 posté vs file relevés — {open_balance_ecarts} écart(s) solde relevé ↔ ledger (HITL, jamais auto)."
        )
    } else {
        "Instantané 512 posté vs file relevés — OFX/CSV multi-mouvements lettrables unitairement (HITL)."
            .into()
    };
    Ok(BankReconciliationSnapshot {
        bank_account: "512".into(),
        ledger_debit_cents: debit,
        ledger_credit_cents: credit,
        ledger_balance_cents: debit - credit,
        pending_bank_imports: pending,
        open_match_candidates: matches,
        sepa_runs_count: sepa_n,
        pending_bank_movements: pending_movements,
        open_balance_ecarts,
        primary_balance_ecart_cents: primary.map(|e| e.ecart_cents),
        primary_statement_balance_cents: primary.map(|e| e.statement_balance_cents),
        notes,
    })
}

fn build_pain001(
    org: &Organization,
    input: &SepaExportInput,
    end_to_end: &str,
    msg_id: &str,
    exec_date: &str,
    amount_eur: &str,
) -> DbResult<String> {
    let debtor_iban = org
        .iban
        .as_deref()
        .map(normalize_iban)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "IBAN société manquant (Ma SAS) pour SEPA débiteur".to_string())?;
    let debtor_bic = org
        .bic
        .as_deref()
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty());
    let creditor_iban = normalize_iban(&input.creditor_iban);
    validate_iban(&creditor_iban)?;
    if let Some(ref bic) = input.creditor_bic {
        let b = bic.trim().to_uppercase();
        if !(8..=11).contains(&b.len()) {
            return Err("BIC créditeur invalide".into());
        }
    }
    let name = xml_escape(org.name.trim());
    let creditor = xml_escape(input.creditor_name.trim());
    let remittance = input
        .remittance
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(xml_escape)
        .unwrap_or_else(|| end_to_end.to_string());

    let debtor_agent = if let Some(bic) = debtor_bic {
        format!(
            "<DbtrAgt><FinInstnId><BIC>{}</BIC></FinInstnId></DbtrAgt>",
            xml_escape(&bic)
        )
    } else {
        String::new()
    };
    let creditor_agent = if let Some(bic) = input.creditor_bic.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        format!(
            "<CdtrAgt><FinInstnId><BIC>{}</BIC></FinInstnId></CdtrAgt>",
            xml_escape(&bic.to_uppercase())
        )
    } else {
        String::new()
    };

    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pain.001.001.03">
  <CstmrCdtTrfInitn>
    <GrpHdr>
      <MsgId>{msg_id}</MsgId>
      <CreDtTm>{created}</CreDtTm>
      <NbOfTxs>1</NbOfTxs>
      <CtrlSum>{amount}</CtrlSum>
      <InitgPty><Nm>{name}</Nm></InitgPty>
    </GrpHdr>
    <PmtInf>
      <PmtInfId>{msg_id}-P1</PmtInfId>
      <PmtMtd>TRF</PmtMtd>
      <BtchBookg>false</BtchBookg>
      <NbOfTxs>1</NbOfTxs>
      <CtrlSum>{amount}</CtrlSum>
      <PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl></PmtTpInf>
      <ReqdExctnDt>{exec}</ReqdExctnDt>
      <Dbtr><Nm>{name}</Nm></Dbtr>
      <DbtrAcct><Id><IBAN>{debtor_iban}</IBAN></Id></DbtrAcct>
      {debtor_agent}
      <CdtTrfTxInf>
        <PmtId><EndToEndId>{e2e}</EndToEndId></PmtId>
        <Amt><InstdAmt Ccy="EUR">{amount}</InstdAmt></Amt>
        {creditor_agent}
        <Cdtr><Nm>{creditor}</Nm></Cdtr>
        <CdtrAcct><Id><IBAN>{creditor_iban}</IBAN></Id></CdtrAcct>
        <RmtInf><Ustrd>{remittance}</Ustrd></RmtInf>
      </CdtTrfTxInf>
    </PmtInf>
  </CstmrCdtTrfInitn>
</Document>
"#,
        msg_id = xml_escape(msg_id),
        created = now_iso(),
        amount = amount_eur,
        name = name,
        exec = xml_escape(exec_date),
        debtor_iban = debtor_iban,
        debtor_agent = debtor_agent,
        e2e = xml_escape(end_to_end),
        creditor_agent = creditor_agent,
        creditor = creditor,
        creditor_iban = creditor_iban,
        remittance = remittance,
    ))
}

fn default_sepa_path(workspace_path: &Path, end_to_end: &str) -> PathBuf {
    let parent = workspace_path
        .parent()
        .unwrap_or_else(|| Path::new("."));
    parent.join("sepa").join(format!("{end_to_end}.xml"))
}

/// Export SEPA credit transfer local — exige `hitl_confirmed`, aucun réseau.
pub fn export_sepa_credit_transfer(
    conn: &Connection,
    workspace_path: &Path,
    input: &SepaExportInput,
) -> DbResult<SepaOutboundRun> {
    if !input.hitl_confirmed {
        return Err(
            "SEPA sortant : confirmation HITL obligatoire (cochez hitlConfirmed)"
                .into(),
        );
    }
    if input.amount_cents <= 0 {
        return Err("Montant SEPA invalide".into());
    }
    let creditor_name = input.creditor_name.trim();
    if creditor_name.is_empty() {
        return Err("Nom créditeur requis".into());
    }
    validate_iban(&input.creditor_iban)?;
    let org = super::load_organization(conn)?;
    if org.iban.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return Err("Renseignez l’IBAN société dans Ma SAS avant un export SEPA".into());
    }

    let exec_date = input
        .execution_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&today_ymd())
        .to_string();
    let run_id_hint = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    let end_to_end = format!("SCSEPA{run_id_hint}");
    let msg_id = format!("MSG{run_id_hint}");
    let amount_eur = format!("{:.2}", input.amount_cents as f64 / 100.0);

    let xml = build_pain001(
        &org,
        input,
        &end_to_end,
        &msg_id,
        &exec_date,
        &amount_eur,
    )?;

    let out_path = if let Some(p) = input
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        PathBuf::from(p)
    } else {
        default_sepa_path(workspace_path, &end_to_end)
    };
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&out_path, xml.as_bytes())?;

    let now = now_iso();
    let creditor_iban = normalize_iban(&input.creditor_iban);
    let creditor_bic = input
        .creditor_bic
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_uppercase());
    let remittance = input
        .remittance
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    conn.execute(
        "INSERT INTO sepa_outbound_run(
            created_at, execution_date, amount_cents, creditor_name, creditor_iban,
            creditor_bic, remittance, payload_path, hitl_confirmed, status,
            invoice_id, end_to_end_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, 'exported', ?9, ?10)",
        params![
            now,
            exec_date,
            input.amount_cents,
            creditor_name,
            creditor_iban,
            creditor_bic,
            remittance,
            out_path.display().to_string(),
            input.invoice_id,
            end_to_end,
        ],
    )?;
    let id = conn.last_insert_rowid();
    get_sepa_run(conn, id)
}

fn row_to_sepa(r: &rusqlite::Row<'_>) -> rusqlite::Result<SepaOutboundRun> {
    Ok(SepaOutboundRun {
        id: r.get(0)?,
        created_at: r.get(1)?,
        execution_date: r.get(2)?,
        amount_cents: r.get(3)?,
        creditor_name: r.get(4)?,
        creditor_iban: r.get(5)?,
        creditor_bic: r.get(6)?,
        remittance: r.get(7)?,
        payload_path: r.get(8)?,
        hitl_confirmed: r.get::<_, i64>(9)? != 0,
        status: r.get(10)?,
        invoice_id: r.get(11)?,
        end_to_end_id: r.get(12)?,
    })
}

const SEPA_SELECT: &str = "SELECT id, created_at, execution_date, amount_cents, creditor_name,
    creditor_iban, creditor_bic, remittance, payload_path, hitl_confirmed, status,
    invoice_id, end_to_end_id FROM sepa_outbound_run";

fn get_sepa_run(conn: &Connection, id: i64) -> DbResult<SepaOutboundRun> {
    conn.query_row(
        &format!("{SEPA_SELECT} WHERE id = ?1"),
        params![id],
        row_to_sepa,
    )
    .map_err(|_| format!("Run SEPA #{id} introuvable").into())
}

pub fn list_sepa_runs(conn: &Connection) -> DbResult<Vec<SepaOutboundRun>> {
    let mut stmt = conn.prepare(&format!(
        "{SEPA_SELECT} ORDER BY created_at DESC, id DESC"
    ))?;
    let rows = stmt.query_map([], row_to_sepa)?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// Suggestions SEPA : factures fournisseur / ACH ouvertes (saisie IBAN manuelle).
pub fn list_sepa_payables_hint(conn: &Connection) -> DbResult<Vec<Value>> {
    let invoices = billing::list_invoices(conn)?;
    let mut out = Vec::new();
    // Pas de facture fournisseur native : on expose les tiers fournisseurs actifs
    // + soldes 401 si présents pour guider la saisie HITL.
    for tp in tax::list_third_parties(conn)? {
        if tp.kind != "supplier" || !tp.active {
            continue;
        }
        let bal: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(el.credit_cents - el.debit_cents), 0)
                 FROM entry_line el
                 JOIN entry e ON e.id = el.entry_id
                 JOIN account a ON a.id = el.account_id
                 WHERE e.status = 'posted' AND a.number LIKE '401%'
                   AND el.third_party_id = ?1",
                params![tp.id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if bal <= 0 {
            continue;
        }
        let has_iban = tp.iban.as_ref().map(|s| !s.is_empty()).unwrap_or(false);
        out.push(json!({
            "thirdPartyId": tp.id,
            "thirdPartyCode": tp.code,
            "thirdPartyName": tp.name,
            "payableCents": bal,
            "creditorIban": tp.iban,
            "creditorBic": tp.bic,
            "hint": if has_iban {
                "IBAN tiers disponible — confirmer HITL avant export (jamais auto)"
            } else {
                "Saisir IBAN créditeur manuellement — SEPA jamais auto"
            },
        }));
    }
    // Factures clients en trop-perçu ? Non — SEPA = sortant.
    let _ = invoices;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::bank_statement_parse;
    use crate::db::{create_demo_workspace, open_connection, SCHEMA_VERSION};
    use tempfile::tempdir;

    fn insert_pending_bank(
        conn: &Connection,
        amount: i64,
        direction: &str,
        tp_id: Option<i64>,
        name: Option<&str>,
    ) -> i64 {
        let mut ext = json!({
            "docType": "bank_statement",
            "htCents": amount,
            "ttcCents": amount,
            "bankDirection": direction,
            "issueDate": "2026-04-15",
            "invoiceNumber": "VIR-TEST-1",
            "vatMode": "sans",
            "journalCode": "BQ",
            "notes": "test",
        });
        if let Some(id) = tp_id {
            ext.as_object_mut()
                .unwrap()
                .insert("matchedThirdPartyId".into(), json!(id));
        }
        if let Some(n) = name {
            ext.as_object_mut()
                .unwrap()
                .insert("matchedThirdPartyName".into(), json!(n));
        }
        let path = format!(
            "/tmp/bank-test-{}-{}.pdf",
            std::process::id(),
            conn.last_insert_rowid()
        );
        conn.execute(
            "INSERT INTO document_import(
                doc_type, source_file_name, stored_path, mime_type,
                extraction_method, extraction_json, confidence, status,
                entry_id, created_at, confirmed_at, source_fingerprint, source_origin_path
             ) VALUES ('bank_statement', 'releve.pdf', ?1, 'application/pdf',
                       'pdf_text', ?2, 0.9, 'pending_review', NULL, ?3, NULL, NULL, NULL)",
            params![path, ext.to_string(), now_iso()],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn schema_v32_and_match_bank_no_double_bq() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("e4.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let version: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION.to_string());

        let draft = billing::list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo draft invoice");
        let issued = billing::issue_invoice(&conn, draft.id).unwrap();
        let vte = issued.entry_id.unwrap();
        ledger::post_entry(&conn, vte).unwrap();
        let remaining = issued.ttc_cents;

        let import_id = insert_pending_bank(
            &conn,
            remaining,
            "credit",
            Some(issued.third_party_id),
            Some(&issued.third_party_name),
        );
        let cands = list_bank_match_candidates(&conn).unwrap();
        assert!(
            cands.iter().any(|c| c.document_import_id == import_id
                && c.invoice_id == issued.id
                && c.confidence == "high"),
            "expected high-confidence match, got {cands:?}"
        );

        let result = apply_bank_match(&conn, import_id, issued.id, None).unwrap();
        assert_eq!(result.invoice_id, issued.id);
        assert_eq!(result.payment.amount_cents, remaining);
        assert_eq!(result.payment.entry_id, Some(result.entry_id));
        assert!(!result.import_still_pending);

        let doc = documents::get_document_import(&conn, import_id).unwrap();
        assert_eq!(doc.status, "confirmed");
        assert_eq!(doc.entry_id, Some(result.entry_id));

        // Une seule écriture BQ pour ce paiement (pas de double post).
        let bq_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry e
                 JOIN journal j ON j.id = e.journal_id
                 WHERE j.code = 'BQ' AND e.id = ?1 AND e.status = 'posted'",
                params![result.entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(bq_count, 1);

        let inv = billing::get_invoice(&conn, issued.id).unwrap();
        assert_eq!(inv.status, "paid");
        assert_eq!(inv.paid_cents, remaining);

        // Re-match impossible
        let err = apply_bank_match(&conn, import_id, issued.id, None).unwrap_err();
        assert!(err.to_string().contains("confirmé") || err.to_string().contains("revue"));
    }

    #[test]
    fn ofx_multi_movements_match_one_keeps_import_pending() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("e4-ofx.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = billing::list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo draft invoice");
        let issued = billing::issue_invoice(&conn, draft.id).unwrap();
        let vte = issued.entry_id.unwrap();
        ledger::post_entry(&conn, vte).unwrap();
        let remaining = issued.ttc_cents;

        let ofx = format!(
            r#"OFXHEADER:100
<OFX>
<BANKTRANLIST>
<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260415120000
<TRNAMT>{euros:.2}
<FITID>M0
<NAME>{name}
<MEMO>Facture match
</STMTTRN>
<STMTTRN>
<TRNTYPE>DEBIT
<DTPOSTED>20260416120000
<TRNAMT>-12.34
<FITID>M1
<NAME>URSSAF
</STMTTRN>
<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260420120000
<TRNAMT>50.00
<FITID>M2
<NAME>Autre
</STMTTRN>
</BANKTRANLIST>
</OFX>"#,
            euros = remaining as f64 / 100.0,
            name = issued.third_party_name
        );
        let parsed = bank_statement_parse::parse_bank_statement_text(
            &ofx,
            Path::new("releve.ofx"),
        )
        .unwrap();
        assert_eq!(parsed.movements.len(), 3);

        let mut ext = json!({
            "docType": "bank_statement",
            "vatMode": "sans",
            "journalCode": "BQ",
            "bankStatementFormat": "ofx",
        });
        bank_statement_parse::enrich_extraction_with_movements(&mut ext, &parsed);
        let import_path = dir.path().join("releve.ofx");
        fs::write(&import_path, &ofx).unwrap();
        conn.execute(
            "INSERT INTO document_import(
                doc_type, source_file_name, stored_path, mime_type,
                extraction_method, extraction_json, confidence, status,
                entry_id, created_at, confirmed_at, source_fingerprint, source_origin_path
             ) VALUES ('bank_statement', 'releve.ofx', ?1, 'application/x-ofx',
                       'manual', ?2, 0.95, 'pending_review', NULL, ?3, NULL, NULL, NULL)",
            params![
                import_path.display().to_string(),
                ext.to_string(),
                now_iso()
            ],
        )
        .unwrap();
        let import_id = conn.last_insert_rowid();

        let cands = list_bank_match_candidates(&conn).unwrap();
        let hit = cands
            .iter()
            .find(|c| {
                c.document_import_id == import_id
                    && c.invoice_id == issued.id
                    && c.movement_index == Some(0)
            })
            .expect("expected movement #0 match");
        assert_eq!(hit.amount_cents, remaining);

        let result =
            apply_bank_match(&conn, import_id, issued.id, Some(0)).unwrap();
        assert!(result.import_still_pending);
        assert_eq!(result.movement_index, Some(0));

        let doc = documents::get_document_import(&conn, import_id).unwrap();
        assert_eq!(doc.status, "pending_review");
        assert!(doc.entry_id.is_none());
        let movs = bank_statement_parse::movements_from_extraction(&doc.extraction);
        assert_eq!(movs[0].status, "matched");
        assert_eq!(movs[1].status, "pending");
        assert_eq!(movs[2].status, "pending");

        let snap = bank_reconciliation_snapshot(&conn).unwrap();
        assert!(snap.pending_bank_movements >= 2);

        // Re-lettrer le même mouvement → erreur (mouvement traité et/ou facture payée)
        let err = apply_bank_match(&conn, import_id, issued.id, Some(0))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("déjà traité")
                || err.contains("reste dû")
                || err.contains("non éligible")
                || err.contains("payé"),
            "unexpected rematch error: {err}"
        );
    }

    #[test]
    fn ignore_bank_movement_no_ledger_post_and_confirms() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("ignore-mvt.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let ofx = r#"OFXHEADER:100
<OFX>
<BANKTRANLIST>
<STMTTRN>
<TRNTYPE>DEBIT
<DTPOSTED>20260416120000
<TRNAMT>-12.34
<FITID>M0
<NAME>URSSAF
<MEMO>Cotisations
</STMTTRN>
<STMTTRN>
<TRNTYPE>DEBIT
<DTPOSTED>20260417120000
<TRNAMT>-5.00
<FITID>M1
<NAME>FRAIS
</STMTTRN>
</BANKTRANLIST>
</OFX>"#;
        let parsed = bank_statement_parse::parse_bank_statement_text(
            ofx,
            Path::new("releve-ignore.ofx"),
        )
        .unwrap();
        assert_eq!(parsed.movements.len(), 2);
        let mut ext = json!({
            "docType": "bank_statement",
            "vatMode": "sans",
            "journalCode": "BQ",
            "bankStatementFormat": "ofx",
        });
        bank_statement_parse::enrich_extraction_with_movements(&mut ext, &parsed);
        let import_path = dir.path().join("releve-ignore.ofx");
        fs::write(&import_path, ofx).unwrap();
        conn.execute(
            "INSERT INTO document_import(
                doc_type, source_file_name, stored_path, mime_type,
                extraction_method, extraction_json, confidence, status,
                entry_id, created_at, confirmed_at, source_fingerprint, source_origin_path
             ) VALUES ('bank_statement', 'releve-ignore.ofx', ?1, 'application/x-ofx',
                       'manual', ?2, 0.95, 'pending_review', NULL, ?3, NULL, NULL, NULL)",
            params![
                import_path.display().to_string(),
                ext.to_string(),
                now_iso()
            ],
        )
        .unwrap();
        let import_id = conn.last_insert_rowid();

        let posted_before: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry WHERE status = 'posted'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let pending = list_pending_bank_movements(&conn).unwrap();
        assert_eq!(pending.len(), 2);
        assert!(!pending[0].has_match_candidate);

        let ign = ignore_bank_movement(&conn, import_id, 0, Some("Cotisations hors facture VTE"))
            .unwrap();
        assert_eq!(ign.status, "ignored");
        assert!(ign.import_still_pending);
        assert_eq!(ign.import_status, "pending_review");

        let posted_mid: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry WHERE status = 'posted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(posted_mid, posted_before, "ignore must never post ledger");

        let restored = restore_bank_movement(&conn, import_id, 0).unwrap();
        assert_eq!(restored.status, "pending");
        let _ = ignore_bank_movement(&conn, import_id, 0, Some("Cotisations hors facture VTE"))
            .unwrap();

        let ign2 = ignore_bank_movement(&conn, import_id, 1, None).unwrap();
        assert!(!ign2.import_still_pending);
        assert_eq!(ign2.import_status, "confirmed");

        let doc = documents::get_document_import(&conn, import_id).unwrap();
        assert_eq!(doc.status, "confirmed");
        assert!(doc.entry_id.is_none());
        let movs = bank_statement_parse::movements_from_extraction(&doc.extraction);
        assert!(movs.iter().all(|m| m.status == "ignored"));
        assert_eq!(
            movs[0].ignore_reason.as_deref(),
            Some("Cotisations hors facture VTE")
        );

        let posted_after: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry WHERE status = 'posted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(posted_after, posted_before);

        // Restore impossible une fois confirmé
        let err = restore_bank_movement(&conn, import_id, 0)
            .unwrap_err()
            .to_string();
        assert!(err.contains("confirmé"), "unexpected: {err}");
    }

    #[test]
    fn sepa_requires_hitl_and_writes_pain001() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sepa.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        // Demo org already has IBAN from seed updates in some paths — ensure set.
        conn.execute(
            "UPDATE organization SET iban = 'FR7616958000014398156414622', bic = 'QNTOFRP1XXX' WHERE id = 1",
            [],
        )
        .unwrap();

        let denied = export_sepa_credit_transfer(
            &conn,
            &path,
            &SepaExportInput {
                creditor_name: "URSSAF".into(),
                creditor_iban: "FR7630006000011234567890189".into(),
                creditor_bic: Some("AGRIFRPP".into()),
                amount_cents: 12_345,
                remittance: Some("Cotisations".into()),
                execution_date: Some("2026-05-02".into()),
                output_path: None,
                hitl_confirmed: false,
                invoice_id: None,
            },
        )
        .unwrap_err();
        assert!(denied.to_string().contains("HITL"));

        let out = dir.path().join("out-sepa.xml");
        let run = export_sepa_credit_transfer(
            &conn,
            &path,
            &SepaExportInput {
                creditor_name: "URSSAF".into(),
                creditor_iban: "FR76 3000 6000 0112 3456 7890 189".into(),
                creditor_bic: Some("AGRIFRPP".into()),
                amount_cents: 12_345,
                remittance: Some("Cotisations T1".into()),
                execution_date: Some("2026-05-02".into()),
                output_path: Some(out.display().to_string()),
                hitl_confirmed: true,
                invoice_id: None,
            },
        )
        .unwrap();
        assert!(run.hitl_confirmed);
        assert_eq!(run.amount_cents, 12_345);
        assert!(PathBuf::from(&run.payload_path).exists());
        let xml = fs::read_to_string(&run.payload_path).unwrap();
        assert!(xml.contains("pain.001.001.03"));
        assert!(xml.contains("FR7630006000011234567890189"));
        assert!(xml.contains("123.45"));
        assert!(xml.contains("Cotisations T1"));

        let listed = list_sepa_runs(&conn).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, run.id);

        let snap = bank_reconciliation_snapshot(&conn).unwrap();
        assert_eq!(snap.sepa_runs_count, 1);
        assert_eq!(snap.bank_account, "512");
    }

    #[test]
    fn sepa_payables_hint_prefills_iban_from_supplier() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sepa-hint.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let supplier = tax::create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "F777".into(),
                name: "Fournisseur SEPA".into(),
                kind: "supplier".into(),
                siret: None,
                email: None,
                address: None,
                routing_id: None,
                iban: Some("FR7630006000011234567890189".into()),
                bic: Some("AGRIFRPP".into()),
            },
        )
        .unwrap();

        let draft = ledger::create_draft(
            &conn,
            &CreateEntryInput {
                journal_code: "ACH".into(),
                entry_date: "2026-04-01".into(),
                piece_ref: "ACH-SEPA-1".into(),
                label: "Achat fournisseur SEPA".into(),
                lines: vec![
                    EntryLineInput {
                        account_number: "607".into(),
                        label: Some("Marchandises".into()),
                        debit_cents: 5_000,
                        credit_cents: 0,
                        vat_code: None,
                        third_party_id: None,
                        comp_aux_type: None,
                        comp_aux_num: None,
                    },
                    EntryLineInput {
                        account_number: "401".into(),
                        label: Some("Fournisseur".into()),
                        debit_cents: 0,
                        credit_cents: 5_000,
                        vat_code: None,
                        third_party_id: Some(supplier.id),
                        comp_aux_type: Some("F".into()),
                        comp_aux_num: Some(supplier.code.clone()),
                    },
                ],
            },
        )
        .unwrap();
        ledger::post_entry(&conn, draft.id).unwrap();

        let hints = list_sepa_payables_hint(&conn).unwrap();
        let hit = hints
            .iter()
            .find(|h| h.get("thirdPartyId") == Some(&json!(supplier.id)))
            .expect("supplier payable hint");
        assert_eq!(
            hit.get("creditorIban").and_then(|v| v.as_str()),
            Some("FR7630006000011234567890189")
        );
        assert_eq!(
            hit.get("creditorBic").and_then(|v| v.as_str()),
            Some("AGRIFRPP")
        );
        assert_eq!(hit.get("payableCents").and_then(|v| v.as_i64()), Some(5_000));
        let hint = hit.get("hint").and_then(|v| v.as_str()).unwrap_or("");
        assert!(hint.contains("HITL") || hint.contains("jamais auto"), "{hint}");
    }

    #[test]
    fn ofx_closing_balance_ecart_vs_512_no_auto() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("e4-bal.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = billing::list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo draft invoice");
        let issued = billing::issue_invoice(&conn, draft.id).unwrap();
        ledger::post_entry(&conn, issued.entry_id.unwrap()).unwrap();
        let remaining = issued.ttc_cents;

        // Placeholder closing — will set relative to ledger after match.
        let ofx = format!(
            r#"OFXHEADER:100
<OFX>
<BANKTRANLIST>
<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260415120000
<TRNAMT>{euros:.2}
<FITID>M0
<NAME>{name}
</STMTTRN>
</BANKTRANLIST>
<LEDGERBAL>
<BALAMT>0.00
<DTASOF>20260430120000
</LEDGERBAL>
</OFX>"#,
            euros = remaining as f64 / 100.0,
            name = issued.third_party_name,
        );
        let parsed = bank_statement_parse::parse_bank_statement_text(
            &ofx,
            Path::new("releve-bal.ofx"),
        )
        .unwrap();
        let mut ext = json!({
            "docType": "bank_statement",
            "vatMode": "sans",
            "journalCode": "BQ",
            "bankStatementFormat": "ofx",
            "counterpartAccount": "512",
        });
        bank_statement_parse::enrich_extraction_with_movements(&mut ext, &parsed);
        let import_path = dir.path().join("releve-bal.ofx");
        fs::write(&import_path, &ofx).unwrap();
        conn.execute(
            "INSERT INTO document_import(
                doc_type, source_file_name, stored_path, mime_type,
                extraction_method, extraction_json, confidence, status,
                entry_id, created_at, confirmed_at, source_fingerprint, source_origin_path
             ) VALUES ('bank_statement', 'releve-bal.ofx', ?1, 'application/x-ofx',
                       'manual', ?2, 0.95, 'pending_review', NULL, ?3, NULL, NULL, NULL)",
            params![
                import_path.display().to_string(),
                ext.to_string(),
                now_iso()
            ],
        )
        .unwrap();
        let import_id = conn.last_insert_rowid();

        let match_result =
            apply_bank_match(&conn, import_id, issued.id, Some(0)).unwrap();
        assert!(!match_result.import_still_pending);

        let (d, c) = account_512_totals(&conn).unwrap();
        let ledger_cents = d - c;
        let statement_cents = ledger_cents + 1_234;
        // Force closing balance = ledger + 12,34 € (écart volontaire).
        let doc = documents::get_document_import(&conn, import_id).unwrap();
        let mut extraction = doc.extraction.clone();
        if let Some(obj) = extraction.as_object_mut() {
            obj.insert("bankClosingBalanceCents".into(), json!(statement_cents));
            obj.insert("bankClosingBalanceDate".into(), json!("2026-04-30"));
        }
        conn.execute(
            "UPDATE document_import SET extraction_json = ?1 WHERE id = ?2",
            params![extraction.to_string(), import_id],
        )
        .unwrap();

        let ecarts = list_bank_balance_ecarts(&conn).unwrap();
        let hit = ecarts
            .iter()
            .find(|e| e.document_import_id == import_id)
            .expect("expected closing-balance écart");
        assert_eq!(hit.ecart_cents, 1_234);
        assert_eq!(hit.bank_account, "512");
        assert_eq!(hit.statement_balance_date.as_deref(), Some("2026-04-30"));

        let snap = bank_reconciliation_snapshot(&conn).unwrap();
        assert!(snap.open_balance_ecarts >= 1);
        assert_eq!(snap.primary_balance_ecart_cents, Some(hit.ecart_cents));
        assert_eq!(
            snap.primary_statement_balance_cents,
            Some(statement_cents)
        );
    }
}
