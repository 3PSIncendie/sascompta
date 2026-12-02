//! Phase F — délégation L4 opt-in + auto CA3 borné (F2).
//!
//! L4 n’existe pas sans connecteur réel (`partner_outbox`) + journal d’audit.
//! Pas d’autonomie marketing : le niveau global reste L0–L2.
//! F2 : si délégation armée, renouvelle CA3 préparés via outbox + journal
//! `l4_delegated_submit` (jamais paiement / SEPA / local_stub).

use super::{declarations, einvoice, tva_edi, DbResult};
use crate::models::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use tva_edi::TvaEdiSubmitKind;

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

pub fn migrate_l4(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS l4_delegation (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            channel TEXT NOT NULL CHECK (channel IN ('pdp','tva','dsn')),
            kind TEXT NOT NULL,
            period_type TEXT NOT NULL CHECK (period_type IN ('monthly','quarterly')),
            enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
            opted_in_at TEXT,
            opt_in_hitl INTEGER NOT NULL DEFAULT 0 CHECK (opt_in_hitl IN (0, 1)),
            requires_connector_mode TEXT NOT NULL DEFAULT 'partner_outbox',
            last_validated_journal_id INTEGER,
            max_net_cents INTEGER,
            max_delta_cents INTEGER,
            block_new_tiers INTEGER NOT NULL DEFAULT 0 CHECK (block_new_tiers IN (0, 1)),
            notes TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(channel, kind, period_type)
        );
        CREATE INDEX IF NOT EXISTS idx_l4_delegation_enabled
            ON l4_delegation(enabled, channel, kind);
        "#,
    )?;
    ensure_l4_policy_columns(conn)?;
    Ok(())
}

fn table_columns(conn: &Connection, table: &str) -> DbResult<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(cols)
}

/// Soft ALTER — schema reste v33 (workspaces F1/F2).
fn ensure_l4_policy_columns(conn: &Connection) -> DbResult<()> {
    let cols = table_columns(conn, "l4_delegation")?;
    if !cols.iter().any(|c| c == "max_delta_cents") {
        conn.execute(
            "ALTER TABLE l4_delegation ADD COLUMN max_delta_cents INTEGER",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "block_new_tiers") {
        conn.execute(
            "ALTER TABLE l4_delegation ADD COLUMN block_new_tiers INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

fn period_type_from_regime(vat_regime: &str) -> &'static str {
    if vat_regime.to_lowercase().contains("trimest") {
        "quarterly"
    } else {
        "monthly"
    }
}

fn period_type_from_key(period_key: &str) -> Option<&'static str> {
    let k = period_key.trim();
    if k.contains("-Q") || k.contains("-q") {
        Some("quarterly")
    } else if k.len() >= 7 && k.as_bytes().get(4) == Some(&b'-') {
        // YYYY-MM
        Some("monthly")
    } else {
        None
    }
}

fn parse_detail(raw: &Option<String>) -> Value {
    raw.as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null)
}

fn journal_is_validating_ack(entry: &OrganismSendJournalEntry, period_type: &str) -> bool {
    if entry.channel != "tva" {
        return false;
    }
    if entry.action != "partner_ack" || entry.status != "accepted" || !entry.hitl_confirmed {
        return false;
    }
    let detail = parse_detail(&entry.detail_json);
    let mode = detail
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if mode != "partner_outbox" {
        return false;
    }
    let pk = detail
        .get("periodKey")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    match period_type_from_key(pk) {
        Some(pt) => pt == period_type,
        None => false,
    }
}

fn row_to_delegation(r: &rusqlite::Row<'_>) -> rusqlite::Result<L4Delegation> {
    Ok(L4Delegation {
        id: r.get(0)?,
        channel: r.get(1)?,
        kind: r.get(2)?,
        period_type: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        opted_in_at: r.get(5)?,
        opt_in_hitl: r.get::<_, i64>(6)? != 0,
        requires_connector_mode: r.get(7)?,
        last_validated_journal_id: r.get(8)?,
        max_net_cents: r.get(9)?,
        max_delta_cents: r.get(10)?,
        block_new_tiers: r.get::<_, i64>(11).unwrap_or(0) != 0,
        notes: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

const L4_SELECT: &str = "SELECT id, channel, kind, period_type, enabled, opted_in_at, opt_in_hitl,
    requires_connector_mode, last_validated_journal_id, max_net_cents, max_delta_cents,
    block_new_tiers, notes, created_at, updated_at
    FROM l4_delegation";

pub fn list_l4_delegations(conn: &Connection) -> DbResult<Vec<L4Delegation>> {
    migrate_l4(conn)?;
    let mut stmt = conn.prepare(&format!("{L4_SELECT} ORDER BY channel, kind, period_type"))?;
    let rows = stmt.query_map([], row_to_delegation)?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

fn find_delegation(
    conn: &Connection,
    channel: &str,
    kind: &str,
    period_type: &str,
) -> DbResult<Option<L4Delegation>> {
    conn.query_row(
        &format!(
            "{L4_SELECT} WHERE channel = ?1 AND kind = ?2 AND period_type = ?3"
        ),
        params![channel, kind, period_type],
        row_to_delegation,
    )
    .optional()
    .map_err(Into::into)
}

/// Éligibilité lecture seule pour TVA / CA3 (F1).
pub fn l4_delegation_status(
    conn: &Connection,
    channel: &str,
    kind: &str,
) -> DbResult<L4DelegationStatus> {
    migrate_l4(conn)?;
    let channel = channel.trim();
    let kind = kind.trim();
    if channel != "tva" || kind != "ca3" {
        return Ok(L4DelegationStatus {
            channel: channel.into(),
            kind: kind.into(),
            period_type: "monthly".into(),
            eligible: false,
            enabled: false,
            blocking_reasons: vec![
                "F1 : seule la délégation tva/ca3 est supportée pour l’instant".into(),
            ],
            connector_mode: None,
            validating_journal_id: None,
            delegation: None,
            auto_send_armed: false,
            notes: "Phase F1 — gate only, aucun envoi automatique.".into(),
        });
    }

    let org = super::load_organization(conn)?;
    let period_type = period_type_from_regime(&org.vat_regime).to_string();
    let profile = tva_edi::get_tva_edi_profile(conn)?;
    let mode = profile.connector_mode.clone();
    let mut reasons: Vec<String> = Vec::new();

    if mode != "partner_outbox" {
        reasons.push(format!(
            "Connecteur TVA en mode « {mode} » — passez en partner_outbox (Ma SAS)"
        ));
    }
    let outbox_ok = profile
        .outbox_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some();
    if mode == "partner_outbox" && !outbox_ok {
        reasons.push("Dossier outbox TVA manquant (Ma SAS → TVA EDI)".into());
    }
    if profile
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none()
    {
        reasons.push("Fournisseur / partenaire TVA non renseigné".into());
    }

    let journal = einvoice::list_organism_send_journal(conn, Some("tva"))?;
    let validating = journal
        .iter()
        .find(|e| journal_is_validating_ack(e, &period_type));
    let validating_id = validating.map(|e| e.id);
    if validating.is_none() {
        reasons.push(format!(
            "Aucun partner_ack accepté (HITL) en partner_outbox pour une CA3 {period_type}"
        ));
    }

    let delegation = find_delegation(conn, channel, kind, &period_type)?;
    let enabled = delegation.as_ref().map(|d| d.enabled).unwrap_or(false);
    // Regime drift : row period_type must match current org regime
    let regime_ok = delegation
        .as_ref()
        .map(|d| d.period_type == period_type)
        .unwrap_or(true);
    if enabled && !regime_ok {
        reasons.push(
            "Régime TVA / period_type a changé — réactivez la délégation L4".into(),
        );
    }
    let eligible = reasons.is_empty();
    let auto_send_armed = enabled && eligible;
    let block_tiers = delegation
        .as_ref()
        .map(|d| d.block_new_tiers)
        .unwrap_or(false);
    let notes = if auto_send_armed {
        let tiers = if block_tiers {
            " · flag block_new_tiers stocké (pas d’actuator L4 tiers encore)"
        } else {
            ""
        };
        format!(
            "Phase F3 — délégation armée : CA3 préparés via partner_outbox + plafonds ; revue mensuelle Accueil.{tiers}"
        )
    } else {
        "Phase F — configurez partner_outbox + partner_ack puis opt-in pour armer le renouvellement CA3."
            .into()
    };

    Ok(L4DelegationStatus {
        channel: channel.into(),
        kind: kind.into(),
        period_type,
        eligible,
        enabled,
        blocking_reasons: reasons,
        connector_mode: Some(mode),
        validating_journal_id: validating_id,
        delegation,
        auto_send_armed,
        notes,
    })
}

/// Active une délégation L4 — exige HITL + éligibilité. **N’envoie rien.**
pub fn enable_l4_delegation(
    conn: &Connection,
    input: &L4DelegationOptInInput,
) -> DbResult<L4Delegation> {
    migrate_l4(conn)?;
    if !input.hitl_confirmed {
        return Err(
            "Délégation L4 : confirmation HITL obligatoire (cochez hitlConfirmed)".into(),
        );
    }
    let channel = input.channel.trim();
    let kind = input.kind.trim();
    if channel != "tva" || kind != "ca3" {
        return Err("F1 : seule tva/ca3 est activable".into());
    }

    let status = l4_delegation_status(conn, channel, kind)?;
    if !status.eligible {
        let why = status.blocking_reasons.join(" · ");
        return Err(format!("Délégation L4 non éligible : {why}").into());
    }
    let period_type = status.period_type.clone();
    let journal_id = status.validating_journal_id;
    let now = now_iso();
    let notes = input
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let block_tiers = input.block_new_tiers.unwrap_or(false);
    conn.execute(
        "INSERT INTO l4_delegation(
            channel, kind, period_type, enabled, opted_in_at, opt_in_hitl,
            requires_connector_mode, last_validated_journal_id, max_net_cents,
            max_delta_cents, block_new_tiers, notes, created_at, updated_at
         ) VALUES (?1, ?2, ?3, 1, ?4, 1, 'partner_outbox', ?5, ?6, ?7, ?8, ?9, ?4, ?4)
         ON CONFLICT(channel, kind, period_type) DO UPDATE SET
            enabled = 1,
            opted_in_at = excluded.opted_in_at,
            opt_in_hitl = 1,
            last_validated_journal_id = excluded.last_validated_journal_id,
            max_net_cents = excluded.max_net_cents,
            max_delta_cents = excluded.max_delta_cents,
            block_new_tiers = excluded.block_new_tiers,
            notes = excluded.notes,
            updated_at = excluded.updated_at",
        params![
            channel,
            kind,
            period_type,
            now,
            journal_id,
            input.max_net_cents,
            input.max_delta_cents,
            if block_tiers { 1 } else { 0 },
            notes,
        ],
    )?;

    find_delegation(conn, channel, kind, &period_type)?
        .ok_or_else(|| "Délégation L4 introuvable après activation".into())
}

/// Met à jour les plafonds L4 sans re-opt-in (HITL requis).
pub fn update_l4_policies(
    conn: &Connection,
    input: &L4PolicyUpdateInput,
) -> DbResult<L4Delegation> {
    migrate_l4(conn)?;
    if !input.hitl_confirmed {
        return Err("Politiques L4 : confirmation HITL obligatoire".into());
    }
    let channel = input.channel.trim();
    let kind = input.kind.trim();
    let status = l4_delegation_status(conn, channel, kind)?;
    let Some(existing) = status.delegation else {
        return Err("Aucune délégation L4 — activez d’abord l’opt-in".into());
    };
    if !existing.enabled {
        return Err("Délégation L4 désactivée — réactivez avant de changer les politiques".into());
    }
    let max_net = input.max_net_cents.or(existing.max_net_cents);
    let max_delta = input.max_delta_cents.or(existing.max_delta_cents);
    let block_tiers = input
        .block_new_tiers
        .unwrap_or(existing.block_new_tiers);
    conn.execute(
        "UPDATE l4_delegation SET
            max_net_cents = ?1,
            max_delta_cents = ?2,
            block_new_tiers = ?3,
            updated_at = ?4
         WHERE id = ?5",
        params![
            max_net,
            max_delta,
            if block_tiers { 1 } else { 0 },
            now_iso(),
            existing.id
        ],
    )?;
    find_delegation(conn, channel, kind, &existing.period_type)?
        .ok_or_else(|| "Délégation L4 introuvable après update politiques".into())
}

pub fn disable_l4_delegation(
    conn: &Connection,
    channel: &str,
    kind: &str,
) -> DbResult<L4DelegationStatus> {
    migrate_l4(conn)?;
    let status = l4_delegation_status(conn, channel, kind)?;
    conn.execute(
        "UPDATE l4_delegation SET enabled = 0, updated_at = ?1
         WHERE channel = ?2 AND kind = ?3 AND period_type = ?4",
        params![now_iso(), channel.trim(), kind.trim(), status.period_type],
    )?;
    l4_delegation_status(conn, channel, kind)
}

/// Entrées journal qui valident / illustrent la délégation L4 (lisibilité ~2 min).
pub fn list_l4_validating_journal(
    conn: &Connection,
    channel: Option<&str>,
) -> DbResult<Vec<OrganismSendJournalEntry>> {
    migrate_l4(conn)?;
    let org = super::load_organization(conn)?;
    let period_type = period_type_from_regime(&org.vat_regime);
    let ch = channel.unwrap_or("tva");
    let journal = einvoice::list_organism_send_journal(conn, Some(ch))?;
    Ok(journal
        .into_iter()
        .filter(|e| {
            journal_is_validating_ack(e, period_type) || e.action == "l4_delegated_submit"
        })
        .take(40)
        .collect())
}

fn latest_terminal_outcome_is_refuse(conn: &Connection, period_type: &str) -> DbResult<bool> {
    let journal = einvoice::list_organism_send_journal(conn, Some("tva"))?;
    for e in journal {
        let detail = parse_detail(&e.detail_json);
        let pk = detail
            .get("periodKey")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let pt = match period_type_from_key(pk) {
            Some(pt) => pt,
            None => continue,
        };
        if pt != period_type {
            continue;
        }
        if e.action == "partner_refuse" || e.status == "refused" {
            return Ok(true);
        }
        if e.action == "partner_ack" && e.status == "accepted" {
            return Ok(false);
        }
        if e.action == "l4_delegated_submit" || e.action == "submit" {
            // envoi en cours — pas un refuse
            return Ok(false);
        }
    }
    Ok(false)
}

/// Renouvelle les CA3 préparés si délégation L4 armée (F2).
/// N’écrit jamais de paiement / SEPA ; ack partenaire reste HITL.
pub fn apply_l4_autopilot(conn: &Connection) -> DbResult<L4AutopilotReport> {
    migrate_l4(conn)?;
    let mut report = L4AutopilotReport::default();
    let status = l4_delegation_status(conn, "tva", "ca3")?;
    if !status.auto_send_armed {
        return Ok(report);
    }
    let Some(delegation) = status.delegation.clone() else {
        return Ok(report);
    };
    if latest_terminal_outcome_is_refuse(conn, &status.period_type)? {
        report.skipped.push(L4AutopilotSkip {
            dossier_id: 0,
            period_key: String::new(),
            reason: "Dernier résultat partenaire = refus — reprise HITL requise".into(),
        });
        return Ok(report);
    }

    let dossiers = declarations::list_dossiers(conn, Some("ca3"))?;
    for d in dossiers {
        if d.status != "prepared" {
            continue;
        }
        let Some(pt) = period_type_from_key(&d.period_key) else {
            report.skipped.push(L4AutopilotSkip {
                dossier_id: d.id,
                period_key: d.period_key.clone(),
                reason: "period_key non reconnue".into(),
            });
            continue;
        };
        if pt != status.period_type.as_str() {
            report.skipped.push(L4AutopilotSkip {
                dossier_id: d.id,
                period_key: d.period_key.clone(),
                reason: format!("period_type {pt} ≠ délégation {}", status.period_type),
            });
            continue;
        }
        if !d.missing.is_empty() {
            report.skipped.push(L4AutopilotSkip {
                dossier_id: d.id,
                period_key: d.period_key.clone(),
                reason: format!("{} pièce(s) manquante(s)", d.missing.len()),
            });
            continue;
        }
        if let Some(max) = delegation.max_net_cents {
            if let Some(net) = d.summary.get("netCents").and_then(|v| v.as_i64()) {
                if net > max {
                    report.skipped.push(L4AutopilotSkip {
                        dossier_id: d.id,
                        period_key: d.period_key.clone(),
                        reason: format!("net {net} > plafond L4 {max}"),
                    });
                    continue;
                }
            }
        }
        if let Some(max_delta) = delegation.max_delta_cents {
            match d
                .diff
                .as_ref()
                .and_then(|v| v.get("deltaNetCents"))
                .and_then(|v| v.as_i64())
            {
                Some(delta) if delta.abs() > max_delta => {
                    report.skipped.push(L4AutopilotSkip {
                        dossier_id: d.id,
                        period_key: d.period_key.clone(),
                        reason: format!("|Δnet| {delta} > plafond écart L4 {max_delta}"),
                    });
                    continue;
                }
                None => {
                    report.skipped.push(L4AutopilotSkip {
                        dossier_id: d.id,
                        period_key: d.period_key.clone(),
                        reason: "écart net indisponible — plafond max_delta actif".into(),
                    });
                    continue;
                }
                _ => {}
            }
        }

        report.attempted += 1;
        match tva_edi::tva_edi_submit_core(
            conn,
            d.id,
            TvaEdiSubmitKind::L4Delegated {
                delegation_id: delegation.id,
                validating_journal_id: status.validating_journal_id,
            },
        ) {
            Ok(run) => report.submitted_run_ids.push(run.id),
            Err(e) => report.skipped.push(L4AutopilotSkip {
                dossier_id: d.id,
                period_key: d.period_key.clone(),
                reason: e.to_string(),
            }),
        }
    }
    Ok(report)
}

const L4_REVIEW_ACK_META: &str = "l4_review_acked_ym";

fn current_year_month_utc() -> String {
    chrono::Utc::now().format("%Y-%m").to_string()
}

fn prev_year_month(ym: &str) -> Option<String> {
    let parts: Vec<_> = ym.split('-').collect();
    if parts.len() != 2 {
        return None;
    }
    let y: i32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    if !(1..=12).contains(&m) {
        return None;
    }
    if m == 1 {
        Some(format!("{:04}-12", y - 1))
    } else {
        Some(format!("{y:04}-{:02}", m - 1))
    }
}

fn journal_in_month(created_at: &str, ym: &str) -> bool {
    created_at.starts_with(ym)
}

fn journal_to_review_item(e: &OrganismSendJournalEntry) -> L4MonthlyReviewItem {
    let detail = parse_detail(&e.detail_json);
    L4MonthlyReviewItem {
        journal_id: e.id,
        action: e.action.clone(),
        status: e.status.clone(),
        created_at: e.created_at.clone(),
        period_key: detail
            .get("periodKey")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        net_cents: detail.get("netCents").and_then(|v| v.as_i64()),
        provider: e.provider.clone(),
        dossier_id: detail.get("dossierId").and_then(|v| v.as_i64()),
        run_id: e.ref_id,
    }
}

fn meta_get(conn: &Connection, key: &str) -> DbResult<Option<String>> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

fn meta_set(conn: &Connection, key: &str, value: &str) -> DbResult<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn count_l4_submits_in_month(conn: &Connection, ym: &str) -> DbResult<usize> {
    let journal = einvoice::list_organism_send_journal(conn, Some("tva"))?;
    Ok(journal
        .iter()
        .filter(|e| e.action == "l4_delegated_submit" && journal_in_month(&e.created_at, ym))
        .count())
}

/// Revue mensuelle « ce que j’ai fait en ton nom » (F3).
pub fn list_l4_monthly_review(
    conn: &Connection,
    year_month: Option<&str>,
) -> DbResult<L4MonthlyReview> {
    migrate_l4(conn)?;
    let ym = year_month
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(current_year_month_utc);
    if ym.len() != 7 || ym.as_bytes().get(4) != Some(&b'-') {
        return Err("year_month invalide — format YYYY-MM".into());
    }

    let journal = einvoice::list_organism_send_journal(conn, Some("tva"))?;
    let mut actions: Vec<L4MonthlyReviewItem> = journal
        .iter()
        .filter(|e| e.action == "l4_delegated_submit" && journal_in_month(&e.created_at, &ym))
        .map(journal_to_review_item)
        .collect();

    // Annexer ack/refuse du même periodKey (suite lisible)
    let period_keys: std::collections::HashSet<String> = actions
        .iter()
        .filter_map(|a| a.period_key.clone())
        .collect();
    for e in &journal {
        if !journal_in_month(&e.created_at, &ym) {
            continue;
        }
        if e.action != "partner_ack" && e.action != "partner_refuse" {
            continue;
        }
        let item = journal_to_review_item(e);
        if item
            .period_key
            .as_ref()
            .map(|pk| period_keys.contains(pk))
            .unwrap_or(false)
        {
            actions.push(item);
        }
    }
    actions.sort_by(|a, b| b.journal_id.cmp(&a.journal_id));

    let total_net_cents = actions
        .iter()
        .filter(|a| a.action == "l4_delegated_submit")
        .filter_map(|a| a.net_cents)
        .sum();

    let acked = meta_get(conn, L4_REVIEW_ACK_META)?;
    let review_acked = acked.as_deref() == Some(ym.as_str());

    let previous_month_pending = if let Some(prev) = prev_year_month(&ym) {
        let n = count_l4_submits_in_month(conn, &prev)?;
        n > 0 && acked.as_deref() != Some(prev.as_str())
    } else {
        false
    };

    Ok(L4MonthlyReview {
        year_month: ym,
        actions,
        total_net_cents,
        review_acked,
        previous_month_pending,
        notes: "Phase F3 — revue L4 scannable ; ack HITL optionnel (ne bloque pas l’auto)."
            .into(),
    })
}

pub fn ack_l4_monthly_review(
    conn: &Connection,
    year_month: &str,
    hitl_confirmed: bool,
) -> DbResult<L4MonthlyReview> {
    migrate_l4(conn)?;
    if !hitl_confirmed {
        return Err("Revue L4 : confirmation HITL obligatoire".into());
    }
    let ym = year_month.trim();
    if ym.len() != 7 {
        return Err("year_month invalide — format YYYY-MM".into());
    }
    meta_set(conn, L4_REVIEW_ACK_META, ym)?;
    list_l4_monthly_review(conn, Some(ym))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_demo_workspace, open_connection, SCHEMA_VERSION};
    use tempfile::tempdir;

    fn insert_ack(conn: &Connection, mode: &str, period_key: &str) -> i64 {
        einvoice::insert_organism_journal(
            conn,
            "tva",
            "partner_ack",
            "tva_edi_run",
            1,
            "accepted",
            true,
            Some("StubPartner"),
            &serde_json::json!({
                "mode": mode,
                "periodKey": period_key,
                "outcome": "accepted",
            }),
        )
        .unwrap()
    }

    #[test]
    fn schema_v33_and_l4_gate_requires_partner_ack() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4.sascompta");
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

        let st = l4_delegation_status(&conn, "tva", "ca3").unwrap();
        assert!(!st.eligible);
        assert!(st.blocking_reasons.iter().any(|r| r.contains("partner_outbox")));

        let denied = enable_l4_delegation(
            &conn,
            &L4DelegationOptInInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: true,
                max_net_cents: None,
                max_delta_cents: None,
                block_new_tiers: None,
                notes: None,
            },
        );
        assert!(denied.is_err());

        // Stub ack must NOT unlock
        insert_ack(&conn, "local_stub", "2026-10");
        tva_edi::upsert_tva_edi_profile(
            &conn,
            &UpdateTvaEdiProfileInput {
                provider: Some("PartnerX".into()),
                connector_mode: Some("partner_outbox".into()),
                outbox_dir: Some(dir.path().join("tva-out").display().to_string()),
                tech_id: Some("TECH".into()),
                partner_ref: None,
            },
        )
        .unwrap();
        let st2 = l4_delegation_status(&conn, "tva", "ca3").unwrap();
        assert!(
            !st2.eligible,
            "local_stub ack must not unlock: {:?}",
            st2.blocking_reasons
        );

        insert_ack(&conn, "partner_outbox", "2026-10");
        let st3 = l4_delegation_status(&conn, "tva", "ca3").unwrap();
        assert!(st3.eligible, "expected eligible: {:?}", st3.blocking_reasons);
        assert!(!st3.auto_send_armed);

        let no_hitl = enable_l4_delegation(
            &conn,
            &L4DelegationOptInInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: false,
                max_net_cents: Some(50_000),
                max_delta_cents: None,
                block_new_tiers: None,
                notes: Some("test".into()),
            },
        );
        assert!(no_hitl.is_err());

        let d = enable_l4_delegation(
            &conn,
            &L4DelegationOptInInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: true,
                max_net_cents: Some(50_000),
                max_delta_cents: Some(10_000),
                block_new_tiers: Some(true),
                notes: Some("ok".into()),
            },
        )
        .unwrap();
        assert!(d.enabled);
        assert!(d.opt_in_hitl);
        assert_eq!(d.period_type, "monthly");
        assert_eq!(d.max_delta_cents, Some(10_000));
        assert!(d.block_new_tiers);

        let listed = list_l4_validating_journal(&conn, Some("tva")).unwrap();
        assert!(!listed.is_empty());

        let after = disable_l4_delegation(&conn, "tva", "ca3").unwrap();
        assert!(!after.enabled);
        assert!(after.eligible);
    }

    #[test]
    fn quarterly_ack_does_not_unlock_monthly() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4q.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        tva_edi::upsert_tva_edi_profile(
            &conn,
            &UpdateTvaEdiProfileInput {
                provider: Some("PartnerX".into()),
                connector_mode: Some("partner_outbox".into()),
                outbox_dir: Some(dir.path().join("out").display().to_string()),
                tech_id: None,
                partner_ref: None,
            },
        )
        .unwrap();
        insert_ack(&conn, "partner_outbox", "2026-Q3");
        let st = l4_delegation_status(&conn, "tva", "ca3").unwrap();
        assert_eq!(st.period_type, "monthly");
        assert!(!st.eligible);
        assert!(st
            .blocking_reasons
            .iter()
            .any(|r| r.contains("partner_ack")));
    }

    #[test]
    fn f2_autopilot_submits_prepared_ca3_via_l4_delegated_submit() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4f2.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let outbox = dir.path().join("tva-out");
        tva_edi::upsert_tva_edi_profile(
            &conn,
            &UpdateTvaEdiProfileInput {
                provider: Some("PartnerX".into()),
                connector_mode: Some("partner_outbox".into()),
                outbox_dir: Some(outbox.display().to_string()),
                tech_id: Some("TECH".into()),
                partner_ref: None,
            },
        )
        .unwrap();
        insert_ack(&conn, "partner_outbox", "2026-04");
        enable_l4_delegation(
            &conn,
            &L4DelegationOptInInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: true,
                max_net_cents: None,
                max_delta_cents: None,
                block_new_tiers: None,
                notes: Some("f2".into()),
            },
        )
        .unwrap();
        let armed = l4_delegation_status(&conn, "tva", "ca3").unwrap();
        assert!(armed.auto_send_armed);

        let ensured =
            declarations::ensure_ca3_dossiers(&conn, "2026-06-01").unwrap();
        assert!(!ensured.is_empty());
        let prepared =
            declarations::prepare_ca3_dossier(&conn, &ensured[0].period_key).unwrap();
        assert_eq!(prepared.status, "prepared");
        // Dossier « prêt » : pièces manquantes levées (sinon L4 skippe volontairement)
        conn.execute(
            "UPDATE declaration_dossier SET missing_json = '[]' WHERE id = ?1",
            params![prepared.id],
        )
        .unwrap();

        // Public path still requires HITL
        let denied = tva_edi::tva_edi_submit(
            &conn,
            &TvaEdiSubmitInput {
                dossier_id: prepared.id,
                hitl_confirmed: false,
            },
        );
        assert!(denied.is_err());

        let report = apply_l4_autopilot(&conn).unwrap();
        assert!(
            !report.submitted_run_ids.is_empty(),
            "expected submit: {:?}",
            report.skipped
        );
        let journal = einvoice::list_organism_send_journal(&conn, Some("tva")).unwrap();
        assert!(journal.iter().any(|j| j.action == "l4_delegated_submit"));
        assert!(outbox.exists());

        // Second pass: already sent → skip / no duplicate
        let again = apply_l4_autopilot(&conn).unwrap();
        assert!(again.submitted_run_ids.is_empty());

        // Refuse blocks further auto
        let run_id = report.submitted_run_ids[0];
        tva_edi::tva_edi_record_result(
            &conn,
            &TvaEdiRecordResultInput {
                run_id,
                outcome: "refused".into(),
                hitl_confirmed: true,
                note: Some("test refuse".into()),
            },
        )
        .unwrap();
        // prepare another period and ensure refuse blocks
        let ensured2 =
            declarations::ensure_ca3_dossiers(&conn, "2026-07-01").unwrap();
        let next = ensured2
            .iter()
            .find(|d| d.period_key != prepared.period_key)
            .cloned()
            .or_else(|| ensured2.first().cloned());
        if let Some(d) = next {
            if d.period_key != prepared.period_key {
                let p2 = declarations::prepare_ca3_dossier(&conn, &d.period_key).unwrap();
                conn.execute(
                    "UPDATE declaration_dossier SET missing_json = '[]' WHERE id = ?1",
                    params![p2.id],
                )
                .unwrap();
                let blocked = apply_l4_autopilot(&conn).unwrap();
                assert!(
                    blocked.submitted_run_ids.is_empty(),
                    "refuse must block L4 auto for {:?}",
                    p2.period_key
                );
                assert!(blocked.skipped.iter().any(|s| s.reason.contains("refus")));
            }
        }
    }

    fn arm_l4(conn: &Connection, outbox: &std::path::Path, max_net: Option<i64>, max_delta: Option<i64>) {
        tva_edi::upsert_tva_edi_profile(
            conn,
            &UpdateTvaEdiProfileInput {
                provider: Some("PartnerX".into()),
                connector_mode: Some("partner_outbox".into()),
                outbox_dir: Some(outbox.display().to_string()),
                tech_id: Some("TECH".into()),
                partner_ref: None,
            },
        )
        .unwrap();
        insert_ack(conn, "partner_outbox", "2026-04");
        enable_l4_delegation(
            conn,
            &L4DelegationOptInInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: true,
                max_net_cents: max_net,
                max_delta_cents: max_delta,
                block_new_tiers: Some(false),
                notes: Some("f3".into()),
            },
        )
        .unwrap();
    }

    #[test]
    fn f3_max_net_blocks_autopilot() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4f3net.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        arm_l4(&conn, &dir.path().join("out"), Some(1), None); // 1 cent ceiling
        let ensured = declarations::ensure_ca3_dossiers(&conn, "2026-06-01").unwrap();
        let prepared =
            declarations::prepare_ca3_dossier(&conn, &ensured[0].period_key).unwrap();
        conn.execute(
            "UPDATE declaration_dossier SET missing_json = '[]',
             summary_json = json_set(COALESCE(summary_json,'{}'), '$.netCents', 50000)
             WHERE id = ?1",
            params![prepared.id],
        )
        .unwrap_or_else(|_| {
            conn.execute(
                "UPDATE declaration_dossier SET missing_json = '[]',
                 summary_json = '{\"netCents\":50000}' WHERE id = ?1",
                params![prepared.id],
            )
            .unwrap();
            0
        });
        let report = apply_l4_autopilot(&conn).unwrap();
        assert!(report.submitted_run_ids.is_empty());
        assert!(report.skipped.iter().any(|s| s.reason.contains("plafond L4")));
    }

    #[test]
    fn f3_max_delta_blocks_autopilot() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4f3delta.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        arm_l4(&conn, &dir.path().join("out"), None, Some(100));
        let ensured = declarations::ensure_ca3_dossiers(&conn, "2026-06-01").unwrap();
        let prepared =
            declarations::prepare_ca3_dossier(&conn, &ensured[0].period_key).unwrap();
        conn.execute(
            "UPDATE declaration_dossier SET missing_json = '[]',
             diff_json = '{\"deltaNetCents\":99999}' WHERE id = ?1",
            params![prepared.id],
        )
        .unwrap();
        let report = apply_l4_autopilot(&conn).unwrap();
        assert!(report.submitted_run_ids.is_empty());
        assert!(report
            .skipped
            .iter()
            .any(|s| s.reason.contains("plafond écart") || s.reason.contains("écart")));
    }

    #[test]
    fn f3_update_policies_without_reenable() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4f3pol.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        arm_l4(&conn, &dir.path().join("out"), Some(10_000), None);
        let updated = update_l4_policies(
            &conn,
            &L4PolicyUpdateInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: true,
                max_net_cents: Some(25_000),
                max_delta_cents: Some(5_000),
                block_new_tiers: Some(true),
            },
        )
        .unwrap();
        assert!(updated.enabled);
        assert_eq!(updated.max_net_cents, Some(25_000));
        assert_eq!(updated.max_delta_cents, Some(5_000));
        assert!(updated.block_new_tiers);
        let denied = update_l4_policies(
            &conn,
            &L4PolicyUpdateInput {
                channel: "tva".into(),
                kind: "ca3".into(),
                hitl_confirmed: false,
                max_net_cents: Some(1),
                max_delta_cents: None,
                block_new_tiers: None,
            },
        );
        assert!(denied.is_err());
    }

    #[test]
    fn f3_monthly_review_filters_and_ack() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("l4f3rev.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let id_a = einvoice::insert_organism_journal(
            &conn,
            "tva",
            "l4_delegated_submit",
            "tva_edi_run",
            10,
            "sent",
            true,
            Some("P"),
            &serde_json::json!({"periodKey":"2026-04","netCents":1000,"dossierId":1}),
        )
        .unwrap();
        let id_b = einvoice::insert_organism_journal(
            &conn,
            "tva",
            "l4_delegated_submit",
            "tva_edi_run",
            11,
            "sent",
            true,
            Some("P"),
            &serde_json::json!({"periodKey":"2026-05","netCents":2000,"dossierId":2}),
        )
        .unwrap();
        conn.execute(
            "UPDATE organism_send_journal SET created_at = '2026-04-15T10:00:00Z' WHERE id = ?1",
            params![id_a],
        )
        .unwrap();
        conn.execute(
            "UPDATE organism_send_journal SET created_at = '2026-05-10T10:00:00Z' WHERE id = ?1",
            params![id_b],
        )
        .unwrap();

        let apr = list_l4_monthly_review(&conn, Some("2026-04")).unwrap();
        assert_eq!(apr.year_month, "2026-04");
        assert_eq!(
            apr.actions
                .iter()
                .filter(|a| a.action == "l4_delegated_submit")
                .count(),
            1
        );
        assert_eq!(apr.total_net_cents, 1000);
        assert!(!apr.review_acked);

        let no_hitl = ack_l4_monthly_review(&conn, "2026-04", false);
        assert!(no_hitl.is_err());
        let acked = ack_l4_monthly_review(&conn, "2026-04", true).unwrap();
        assert!(acked.review_acked);

        let may = list_l4_monthly_review(&conn, Some("2026-05")).unwrap();
        assert!(may.previous_month_pending == false || may.previous_month_pending);
        // April was acked → when viewing May, previous (April) should not be pending
        assert!(!may.previous_month_pending);
    }
}
