//! Phase C — Dossiers période déclaratifs (CA3, social/DSN, clôture/greffe, e-facture).
//!
//! Artefacts locaux générés à J−N : checklist, résumé, pièces manquantes,
//! baseline pour diffs « depuis la dernière déclaration ».
//! Jamais d’envoi ni de post ledger ici — préparation HITL uniquement.

use super::{closing, einvoice, hr, statements, tax, DbResult};
use crate::models::*;
use chrono::Datelike;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

/// Fenêtre J−N alignée sur la sévérité « soon » de l’agenda (21 j).
pub const CA3_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour la DSN mensuelle (~5 du mois).
pub const SOCIAL_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour clôture / AG / dépôt greffe.
pub const CLOSING_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour la phase e-facture (réception indicative).
pub const EINVOICE_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour acomptes IS (15/03·06·09·12).
pub const IS_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour liasse / solde IS (indicatif 15/05 N+1).
pub const LIASSE_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour CFE (15/12 indicatif).
pub const CFE_LEAD_DAYS: i64 = 21;
/// Même fenêtre pour CVAE (acomptes / solde indicatifs).
pub const CVAE_LEAD_DAYS: i64 = 21;

/// Seuil PME simplifié (42 500 €) — barème indicative, pas un moteur fiscal.
pub const IS_REDUCED_RATE_THRESHOLD_CENTS: i64 = 4_250_000;

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

pub fn migrate_declarations(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS declaration_dossier (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL,
            period_key TEXT NOT NULL,
            period_from TEXT NOT NULL,
            period_to TEXT NOT NULL,
            due_date TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'open'
                CHECK (status IN ('open','prepared','dismissed')),
            checklist_json TEXT NOT NULL DEFAULT '[]',
            summary_json TEXT NOT NULL DEFAULT '{}',
            missing_json TEXT NOT NULL DEFAULT '[]',
            diff_json TEXT,
            baseline_json TEXT,
            prepared_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(kind, period_key)
        );

        CREATE INDEX IF NOT EXISTS idx_declaration_dossier_kind
            ON declaration_dossier(kind, due_date);
        "#,
    )?;
    Ok(())
}

fn parse_ymd(ymd: &str) -> Option<(i32, u32, u32)> {
    let parts: Vec<_> = ymd.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn days_between(a: &str, b: &str) -> Option<i64> {
    let (ay, am, ad) = parse_ymd(a)?;
    let (by, bm, bd) = parse_ymd(b)?;
    let a = chrono::NaiveDate::from_ymd_opt(ay, am, ad)?;
    let b = chrono::NaiveDate::from_ymd_opt(by, bm, bd)?;
    Some((b - a).num_days())
}

fn last_day_of_month(year: i32, month: u32) -> u32 {
    chrono::NaiveDate::from_ymd_opt(year, month, 1)
        .and_then(|_d| {
            if month == 12 {
                chrono::NaiveDate::from_ymd_opt(year + 1, 1, 1)
            } else {
                chrono::NaiveDate::from_ymd_opt(year, month + 1, 1)
            }
            .map(|n| (n - chrono::Duration::days(1)).day())
        })
        .unwrap_or(28)
}

/// Période CA3 couverte par une échéance (mois / trimestre civil précédent).
pub fn ca3_period_for_due(due_date: &str, vat_regime: &str) -> DbResult<Ca3Period> {
    let (y, m, _d) = parse_ymd(due_date)
        .ok_or_else(|| format!("Date d’échéance CA3 invalide : {due_date}"))?;
    let regime = vat_regime.to_lowercase();
    if regime.contains("trimest") {
        // Échéance ~19 du mois suivant la fin de trimestre → trimestre civil précédent.
        let (qy, q_start_m, q_num) = if (1..=3).contains(&m) {
            (y - 1, 10u32, 4u32) // due jan–mar → Q4 N−1
        } else if (4..=6).contains(&m) {
            (y, 1, 1)
        } else if (7..=9).contains(&m) {
            (y, 4, 2)
        } else {
            (y, 7, 3)
        };
        let q_end_m = q_start_m + 2;
        let period_key = format!("{qy}-Q{q_num}");
        let period_from = format!("{qy:04}-{q_start_m:02}-01");
        let last = last_day_of_month(qy, q_end_m);
        let period_to = format!("{qy:04}-{q_end_m:02}-{last:02}");
        Ok(Ca3Period {
            period_key,
            period_from,
            period_to,
            due_date: due_date.to_string(),
        })
    } else {
        // Mensuel : échéance 19 du mois M → période = mois civil M−1.
        let (py, pm) = if m == 1 {
            (y - 1, 12u32)
        } else {
            (y, m - 1)
        };
        let last = last_day_of_month(py, pm);
        Ok(Ca3Period {
            period_key: format!("{py:04}-{pm:02}"),
            period_from: format!("{py:04}-{pm:02}-01"),
            period_to: format!("{py:04}-{pm:02}-{last:02}"),
            due_date: due_date.to_string(),
        })
    }
}

fn map_dossier(r: &rusqlite::Row<'_>) -> rusqlite::Result<DeclarationDossier> {
    let checklist_raw: String = r.get(7)?;
    let summary_raw: String = r.get(8)?;
    let missing_raw: String = r.get(9)?;
    let diff_raw: Option<String> = r.get(10)?;
    let baseline_raw: Option<String> = r.get(11)?;
    Ok(DeclarationDossier {
        id: r.get(0)?,
        kind: r.get(1)?,
        period_key: r.get(2)?,
        period_from: r.get(3)?,
        period_to: r.get(4)?,
        due_date: r.get(5)?,
        status: r.get(6)?,
        checklist: serde_json::from_str(&checklist_raw).unwrap_or_default(),
        summary: serde_json::from_str(&summary_raw).unwrap_or(json!({})),
        missing: serde_json::from_str(&missing_raw).unwrap_or_default(),
        diff: diff_raw.and_then(|s| serde_json::from_str(&s).ok()),
        baseline: baseline_raw.and_then(|s| serde_json::from_str(&s).ok()),
        prepared_at: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

const DOSSIER_COLS: &str = "id, kind, period_key, period_from, period_to, due_date, status,
    checklist_json, summary_json, missing_json, diff_json, baseline_json,
    prepared_at, created_at, updated_at";

pub fn get_dossier(conn: &Connection, id: i64) -> DbResult<DeclarationDossier> {
    conn.query_row(
        &format!("SELECT {DOSSIER_COLS} FROM declaration_dossier WHERE id = ?1"),
        params![id],
        map_dossier,
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => {
            format!("Dossier déclaration #{id} introuvable").into()
        }
        other => other.into(),
    })
}

pub fn get_dossier_by_key(
    conn: &Connection,
    kind: &str,
    period_key: &str,
) -> DbResult<Option<DeclarationDossier>> {
    conn.query_row(
        &format!(
            "SELECT {DOSSIER_COLS} FROM declaration_dossier
             WHERE kind = ?1 AND period_key = ?2"
        ),
        params![kind, period_key],
        map_dossier,
    )
    .optional()
    .map_err(Into::into)
}

pub fn list_dossiers(
    conn: &Connection,
    kind: Option<&str>,
) -> DbResult<Vec<DeclarationDossier>> {
    let mut out = Vec::new();
    if let Some(k) = kind {
        let mut stmt = conn.prepare(&format!(
            "SELECT {DOSSIER_COLS} FROM declaration_dossier
             WHERE kind = ?1 ORDER BY due_date ASC, id ASC"
        ))?;
        let rows = stmt.query_map(params![k], map_dossier)?;
        for row in rows {
            out.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(&format!(
            "SELECT {DOSSIER_COLS} FROM declaration_dossier
             ORDER BY due_date ASC, id ASC"
        ))?;
        let rows = stmt.query_map([], map_dossier)?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

fn previous_prepared_baseline(
    conn: &Connection,
    kind: &str,
    period_key: &str,
) -> DbResult<Option<Value>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT baseline_json FROM declaration_dossier
             WHERE kind = ?1 AND status = 'prepared' AND period_key < ?2
               AND baseline_json IS NOT NULL
             ORDER BY period_key DESC LIMIT 1",
            params![kind, period_key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

fn build_ca3_snapshot(
    conn: &Connection,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let org = super::load_organization(conn)?;
    let report = tax::vat_report(conn, &period.period_from, &period.period_to)?;

    let posted: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry
         WHERE status = 'posted'
           AND entry_date >= ?1 AND entry_date <= ?2",
        params![period.period_from, period.period_to],
        |r| r.get(0),
    )?;
    let drafts: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry
         WHERE status = 'draft'
           AND entry_date >= ?1 AND entry_date <= ?2",
        params![period.period_from, period.period_to],
        |r| r.get(0),
    )?;
    let pending_imports: i64 = conn.query_row(
        "SELECT COUNT(*) FROM document_import
         WHERE status = 'pending_review'",
        [],
        |r| r.get(0),
    )?;

    let siret_ok = org
        .siret
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_vat_lines = !report.lines.is_empty();
    let has_posted = posted > 0;
    let no_drafts = drafts == 0;
    let imports_clear = pending_imports == 0;

    let checklist = vec![
        ChecklistItem {
            code: "SIRET".into(),
            label: "SIRET renseigné (Ma SAS)".into(),
            ok: siret_ok,
            detail: Some(if siret_ok {
                org.siret.clone().unwrap_or_default()
            } else {
                "Manquant".into()
            }),
        },
        ChecklistItem {
            code: "POSTED".into(),
            label: "Écritures validées sur la période".into(),
            ok: has_posted,
            detail: Some(format!("{posted} écriture(s)")),
        },
        ChecklistItem {
            code: "DRAFTS".into(),
            label: "Aucun brouillon restant sur la période".into(),
            ok: no_drafts,
            detail: Some(format!("{drafts} brouillon(s)")),
        },
        ChecklistItem {
            code: "VAT".into(),
            label: "Lignes TVA présentes (brouillon CA3)".into(),
            ok: has_vat_lines,
            detail: Some(format!("{} ligne(s)", report.lines.len())),
        },
        ChecklistItem {
            code: "IMPORTS".into(),
            label: "File Import sans pièce en revue".into(),
            ok: imports_clear,
            detail: Some(format!("{pending_imports} en revue")),
        },
    ];

    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "SIRET" => Some("ma-sas".into()),
                    "POSTED" | "DRAFTS" => Some("ecritures".into()),
                    "IMPORTS" => Some("import-docs".into()),
                    "VAT" => Some("tva".into()),
                    _ => Some("tva".into()),
                },
            });
        }
    }

    let summary = json!({
        "collectedCents": report.collected_cents,
        "deductibleCents": report.deductible_cents,
        "netCents": report.net_cents,
        "lineCount": report.lines.len(),
        "postedCount": posted,
        "draftCount": drafts,
        "pendingImportCount": pending_imports,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "lines": report.lines.iter().map(|l| json!({
            "code": l.code,
            "direction": l.direction,
            "baseCents": l.base_cents,
            "vatCents": l.vat_cents,
        })).collect::<Vec<_>>(),
    });

    let prev = previous_prepared_baseline(conn, "ca3", &period.period_key)?;
    let diff = prev.map(|baseline| {
        let prev_net = baseline
            .get("netCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_collected = baseline
            .get("collectedCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_deductible = baseline
            .get("deductibleCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "deltaNetCents": report.net_cents - prev_net,
            "deltaCollectedCents": report.collected_cents - prev_collected,
            "deltaDeductibleCents": report.deductible_cents - prev_deductible,
            "previousNetCents": prev_net,
            "currentNetCents": report.net_cents,
        })
    });

    Ok((checklist, summary, missing, diff))
}

fn upsert_dossier_row(
    conn: &Connection,
    kind: &str,
    period: &Ca3Period,
    checklist: &[ChecklistItem],
    summary: &Value,
    missing: &[MissingPiece],
    diff: &Option<Value>,
    keep_status: bool,
) -> DbResult<DeclarationDossier> {
    let now = now_iso();
    let checklist_json = serde_json::to_string(checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());

    let existing = get_dossier_by_key(conn, kind, &period.period_key)?;
    if let Some(ex) = existing {
        let status = if keep_status {
            ex.status.clone()
        } else if ex.status == "prepared" {
            ex.status.clone()
        } else {
            "open".into()
        };
        conn.execute(
            "UPDATE declaration_dossier SET
                period_from = ?1, period_to = ?2, due_date = ?3,
                status = ?4, checklist_json = ?5, summary_json = ?6,
                missing_json = ?7, diff_json = ?8, updated_at = ?9
             WHERE id = ?10",
            params![
                period.period_from,
                period.period_to,
                period.due_date,
                status,
                checklist_json,
                summary_json,
                missing_json,
                diff_json,
                now,
                ex.id,
            ],
        )?;
        return get_dossier(conn, ex.id);
    }

    conn.execute(
        "INSERT INTO declaration_dossier(
            kind, period_key, period_from, period_to, due_date, status,
            checklist_json, summary_json, missing_json, diff_json,
            baseline_json, prepared_at, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6, ?7, ?8, ?9, NULL, NULL, ?10, ?10)",
        params![
            kind,
            period.period_key,
            period.period_from,
            period.period_to,
            period.due_date,
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    get_dossier(conn, id)
}

fn upsert_ca3_row(
    conn: &Connection,
    period: &Ca3Period,
    checklist: &[ChecklistItem],
    summary: &Value,
    missing: &[MissingPiece],
    diff: &Option<Value>,
    keep_status: bool,
) -> DbResult<DeclarationDossier> {
    upsert_dossier_row(conn, "ca3", period, checklist, summary, missing, diff, keep_status)
}

/// Crée / rafraîchit le dossier CA3 pour l’échéance courante si on est à ≤ J−N
/// (ou en retard). Idempotent.
pub fn ensure_ca3_dossiers(conn: &Connection, today: &str) -> DbResult<Vec<DeclarationDossier>> {
    let org = super::load_organization(conn)?;
    let regime = org.vat_regime.to_lowercase();
    if regime.contains("franchise") {
        return Ok(vec![]);
    }

    let due = if regime.contains("trimest") {
        next_quarterly_vat_due(today)
    } else {
        next_monthly_vat_due(today)
    };
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    // Générer dès J−N et garder si overdue (delta < 0).
    if delta > CA3_LEAD_DAYS {
        return Ok(vec![]);
    }

    let period = ca3_period_for_due(&due, &org.vat_regime)?;
    let (checklist, summary, missing, diff) = build_ca3_snapshot(conn, &period)?;
    let dossier = upsert_ca3_row(conn, &period, &checklist, &summary, &missing, &diff, true)?;
    Ok(vec![dossier])
}

/// Rafraîchit le snapshot et marque le dossier **préparé** (baseline pour diffs futurs).
/// Aucun envoi / post — HITL reste sur l’utilisateur pour la déclaration réelle.
pub fn prepare_ca3_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let org = super::load_organization(conn)?;
    let existing = get_dossier_by_key(conn, "ca3", period_key)?
        .ok_or_else(|| format!("Dossier CA3 {period_key} introuvable — assurez d’abord l’échéance"))?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_ca3_snapshot(conn, &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
        obj.insert("vatRegime".into(), json!(org.vat_regime));
    }
    let now = now_iso();
    let checklist_json = serde_json::to_string(&checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(&missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());
    let baseline_json = summary_json.clone();

    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            checklist_json = ?1,
            summary_json = ?2,
            missing_json = ?3,
            diff_json = ?4,
            baseline_json = ?5,
            prepared_at = ?6,
            updated_at = ?6
         WHERE id = ?7",
        params![
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            baseline_json,
            now,
            existing.id,
        ],
    )?;
    get_dossier(conn, existing.id)
}

/// Prépare (ou crée puis prépare) le dossier CA3 lié à une échéance agenda.
pub fn prepare_ca3_for_due_date(conn: &Connection, due_date: &str) -> DbResult<DeclarationDossier> {
    let org = super::load_organization(conn)?;
    let period = ca3_period_for_due(due_date, &org.vat_regime)?;
    let (checklist, summary, missing, diff) = build_ca3_snapshot(conn, &period)?;
    upsert_ca3_row(conn, &period, &checklist, &summary, &missing, &diff, true)?;
    prepare_ca3_dossier(conn, &period.period_key)
}

pub fn refresh_ca3_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "ca3", period_key)?
        .ok_or_else(|| format!("Dossier CA3 {period_key} introuvable"))?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_ca3_snapshot(conn, &period)?;
    upsert_ca3_row(conn, &period, &checklist, &summary, &missing, &diff, true)
}

/// Période sociale / DSN : échéance ~5 du mois M → bulletins du mois civil M−1.
pub fn social_period_for_due(due_date: &str) -> DbResult<Ca3Period> {
    let (y, m, _d) = parse_ymd(due_date)
        .ok_or_else(|| format!("Date d’échéance DSN invalide : {due_date}"))?;
    let (py, pm) = if m == 1 {
        (y - 1, 12u32)
    } else {
        (y, m - 1)
    };
    let last = last_day_of_month(py, pm);
    Ok(Ca3Period {
        period_key: format!("{py:04}-{pm:02}"),
        period_from: format!("{py:04}-{pm:02}-01"),
        period_to: format!("{py:04}-{pm:02}-{last:02}"),
        due_date: due_date.to_string(),
    })
}

fn build_social_snapshot(
    conn: &Connection,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let org = super::load_organization(conn)?;
    let period_ym = &period.period_key;
    let employees = hr::list_employees(conn)?;
    let active_emps: Vec<_> = employees.iter().filter(|e| e.active).collect();
    let slips = hr::list_payslips(conn, Some(period_ym))?;
    let rates = hr::list_social_rates(conn)?;

    let siret_ok = org
        .siret
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_employees = !active_emps.is_empty();
    let has_slips = !slips.is_empty();
    let validated = slips.iter().filter(|p| p.status == "validated").count();
    let all_validated = has_slips && validated == slips.len();
    let with_od = slips.iter().filter(|p| p.entry_id.is_some()).count();
    let all_od = has_slips && with_od == slips.len();
    let has_rates = !rates.is_empty();

    let gross: i64 = slips.iter().map(|p| p.gross_cents).sum();
    let emp_charges: i64 = slips.iter().map(|p| p.employee_charges_cents).sum();
    let er_charges: i64 = slips.iter().map(|p| p.employer_charges_cents).sum();
    let net: i64 = slips.iter().map(|p| p.net_cents).sum();

    let checklist = vec![
        ChecklistItem {
            code: "SIRET".into(),
            label: "SIRET renseigné (Ma SAS)".into(),
            ok: siret_ok,
            detail: Some(if siret_ok {
                org.siret.clone().unwrap_or_default()
            } else {
                "Manquant".into()
            }),
        },
        ChecklistItem {
            code: "EMPLOYEES".into(),
            label: "Salariés actifs".into(),
            ok: has_employees,
            detail: Some(format!("{} actif(s)", active_emps.len())),
        },
        ChecklistItem {
            code: "RATES".into(),
            label: "Barème cotisations présent".into(),
            ok: has_rates,
            detail: Some(format!("{} barème(s)", rates.len())),
        },
        ChecklistItem {
            code: "SLIPS".into(),
            label: format!("Bulletins pour {period_ym}"),
            ok: has_slips,
            detail: Some(format!("{} bulletin(s)", slips.len())),
        },
        ChecklistItem {
            code: "VALIDATED".into(),
            label: "Tous les bulletins validés".into(),
            ok: all_validated,
            detail: Some(format!("{validated}/{} validé(s)", slips.len())),
        },
        ChecklistItem {
            code: "OD".into(),
            label: "OD paie liées (brouillon ou posté)".into(),
            ok: all_od,
            detail: Some(format!("{with_od}/{} avec OD", slips.len())),
        },
        ChecklistItem {
            code: "DSN_READY".into(),
            label: "Prêt pour export DSN enrichi assisté (M10)".into(),
            ok: has_slips && all_validated && siret_ok,
            detail: Some(
                "Paquet JSON/CSV aligné concepts DSN — dépôt net-entreprises = HITL connecteur / M11"
                    .into(),
            ),
        },
    ];

    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "SIRET" => Some("ma-sas".into()),
                    "EMPLOYEES" => Some("salaries".into()),
                    "RATES" | "SLIPS" | "VALIDATED" | "OD" | "DSN_READY" => Some("paie".into()),
                    _ => Some("paie".into()),
                },
            });
        }
    }

    let summary = json!({
        "periodYm": period_ym,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "employeeCount": active_emps.len(),
        "payslipCount": slips.len(),
        "validatedCount": validated,
        "odCount": with_od,
        "grossCents": gross,
        "employeeChargesCents": emp_charges,
        "employerChargesCents": er_charges,
        "netCents": net,
    });

    let prev = previous_prepared_baseline(conn, "social", &period.period_key)?;
    let diff = prev.map(|baseline| {
        let prev_er = baseline
            .get("employerChargesCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_gross = baseline
            .get("grossCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_net = baseline
            .get("netCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "deltaEmployerChargesCents": er_charges - prev_er,
            "deltaGrossCents": gross - prev_gross,
            "deltaNetCents": net - prev_net,
            "previousEmployerChargesCents": prev_er,
            "currentEmployerChargesCents": er_charges,
        })
    });

    Ok((checklist, summary, missing, diff))
}

pub fn ensure_social_dossiers(
    conn: &Connection,
    today: &str,
) -> DbResult<Vec<DeclarationDossier>> {
    let due = next_monthly_dsn_due(today);
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    if delta > SOCIAL_LEAD_DAYS {
        return Ok(vec![]);
    }
    let period = social_period_for_due(&due)?;
    let (checklist, summary, missing, diff) = build_social_snapshot(conn, &period)?;
    let dossier = upsert_dossier_row(
        conn, "social", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_social_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "social", period_key)?.ok_or_else(|| {
        format!("Dossier social {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_social_snapshot(conn, &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
    }
    let now = now_iso();
    let checklist_json = serde_json::to_string(&checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(&missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());
    let baseline_json = summary_json.clone();

    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            checklist_json = ?1,
            summary_json = ?2,
            missing_json = ?3,
            diff_json = ?4,
            baseline_json = ?5,
            prepared_at = ?6,
            updated_at = ?6
         WHERE id = ?7",
        params![
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            baseline_json,
            now,
            existing.id,
        ],
    )?;
    get_dossier(conn, existing.id)
}

pub fn prepare_social_for_due_date(
    conn: &Connection,
    due_date: &str,
) -> DbResult<DeclarationDossier> {
    let period = social_period_for_due(due_date)?;
    let (checklist, summary, missing, diff) = build_social_snapshot(conn, &period)?;
    upsert_dossier_row(
        conn, "social", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    prepare_social_dossier(conn, &period.period_key)
}

pub fn refresh_social_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "social", period_key)?
        .ok_or_else(|| format!("Dossier social {period_key} introuvable"))?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_social_snapshot(conn, &period)?;
    upsert_dossier_row(
        conn, "social", &period, &checklist, &summary, &missing, &diff, true,
    )
}

fn next_monthly_dsn_due(today: &str) -> String {
    let (y, m, d) = parse_ymd(today).unwrap_or((2026, 1, 1));
    if d <= 5 {
        format!("{y:04}-{m:02}-05")
    } else if m == 12 {
        format!("{:04}-01-05", y + 1)
    } else {
        format!("{y:04}-{:02}-05", m + 1)
    }
}

fn load_latest_fy(conn: &Connection) -> DbResult<FiscalYear> {
    conn.query_row(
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
    )
    .map_err(Into::into)
}

fn add_months_ymd(ymd: &str, months: i32) -> Option<String> {
    let (y, m, d) = parse_ymd(ymd)?;
    let total = y * 12 + (m as i32 - 1) + months;
    let ny = total.div_euclid(12);
    let nm = (total.rem_euclid(12) + 1) as u32;
    let last = last_day_of_month(ny, nm);
    let day = d.min(last);
    Some(format!("{ny:04}-{nm:02}-{day:02}"))
}

/// Période clôture / greffe = exercice fiscal (clé = label).
pub fn closing_period_for_fy(fy: &FiscalYear, due_date: &str) -> Ca3Period {
    Ca3Period {
        period_key: fy.label.clone(),
        period_from: fy.start_date.clone(),
        period_to: fy.end_date.clone(),
        due_date: due_date.to_string(),
    }
}

/// Retrouve l’exercice lié à une échéance clôture / AG / dépôt.
pub fn closing_period_for_due(
    conn: &Connection,
    due_date: &str,
) -> DbResult<Ca3Period> {
    let fy = load_latest_fy(conn)?;
    let cloture = fy.end_date.clone();
    let ag = add_months_ymd(&fy.end_date, 6).unwrap_or_else(|| cloture.clone());
    let depot = add_months_ymd(&fy.end_date, 7).unwrap_or_else(|| cloture.clone());
    let due = if due_date == cloture || due_date == ag || due_date == depot {
        due_date.to_string()
    } else {
        // Fallback : échéance la plus proche parmi les trois.
        nearest_closing_due(
            &chrono::Utc::now().format("%Y-%m-%d").to_string(),
            &cloture,
            &ag,
            &depot,
        )
    };
    Ok(closing_period_for_fy(&fy, &due))
}

fn nearest_closing_due(today: &str, cloture: &str, ag: &str, depot: &str) -> String {
    let mut candidates = vec![cloture.to_string(), ag.to_string(), depot.to_string()];
    candidates.sort();
    // Préférer la première non encore largement passée ; sinon la plus récente overdue.
    for c in &candidates {
        if days_between(today, c).unwrap_or(0) >= -CLOSING_LEAD_DAYS {
            return c.clone();
        }
    }
    candidates.last().cloned().unwrap_or_else(|| cloture.to_string())
}

fn any_closing_in_lead(today: &str, cloture: &str, ag: &str, depot: &str) -> bool {
    [cloture, ag, depot].iter().any(|d| {
        let delta = days_between(today, d).unwrap_or(i64::MAX);
        delta <= CLOSING_LEAD_DAYS
    })
}

fn build_closing_snapshot(
    conn: &Connection,
    fy: &FiscalYear,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let org = super::load_organization(conn)?;
    let cl = closing::closing_checklist(conn)?;
    let pack = closing::build_publication_pack(conn, fy)?;
    let last = closing::last_closing_event(conn)?;

    let siret_ok = org
        .siret
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let checklist_ok = cl.all_ok;
    let pack_balanced = pack.balance_ecart_cents == 0
        && pack.total_actif_cents == pack.total_passif_cents;
    let fy_open = fy.status == "open";
    let pack_exported = last
        .as_ref()
        .and_then(|e| e.pack_path.as_ref())
        .map(|p| !p.is_empty())
        .unwrap_or(false);

    let mut checklist = vec![
        ChecklistItem {
            code: "SIRET".into(),
            label: "SIRET renseigné (Ma SAS)".into(),
            ok: siret_ok,
            detail: Some(if siret_ok {
                org.siret.clone().unwrap_or_default()
            } else {
                "Manquant".into()
            }),
        },
    ];
    for item in &cl.items {
        checklist.push(item.clone());
    }
    checklist.push(ChecklistItem {
        code: "PACK_META".into(),
        label: "Pack greffe calculable (bilan / CR / FEC brouillon)".into(),
        ok: pack_balanced,
        detail: Some(format!(
            "écart balance {} · résultat {}",
            pack.balance_ecart_cents, pack.resultat_cents
        )),
    });
    checklist.push(ChecklistItem {
        code: "PACK_EXPORT".into(),
        label: "Pack ZIP déjà exporté (optionnel, HITL)".into(),
        ok: pack_exported || !fy_open,
        detail: Some(if pack_exported {
            last.as_ref()
                .and_then(|e| e.pack_path.clone())
                .unwrap_or_else(|| "exporté".into())
        } else {
            "Pas encore exporté — bouton Pack ZIP dans Clôture".into()
        }),
    });
    checklist.push(ChecklistItem {
        code: "GREFFE_HITL".into(),
        label: "Dépôt greffe = validation humaine".into(),
        ok: true,
        detail: Some("SasCompta prépare le pack — aucun dépôt automatique".into()),
    });

    // PACK_EXPORT is informational when still open: don't block "ready" harshly —
    // keep it in missing only if we want nudge. Treat as soft: include in missing.
    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok && item.code != "GREFFE_HITL" {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "SIRET" => Some("ma-sas".into()),
                    "PACK_EXPORT" => Some("cloture".into()),
                    _ => Some("cloture".into()),
                },
            });
        }
    }

    let summary = json!({
        "periodKey": period.period_key,
        "fiscalYearLabel": fy.label,
        "fiscalYearStatus": fy.status,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "resultatCents": cl.resultat_cents,
        "checklistAllOk": checklist_ok,
        "packBalanceEcartCents": pack.balance_ecart_cents,
        "packResultatCents": pack.resultat_cents,
        "packExported": pack_exported,
        "dueDate": period.due_date,
    });

    let prev = previous_prepared_baseline(conn, "closing", &period.period_key)?;
    let diff = prev.map(|baseline| {
        let prev_res = baseline
            .get("resultatCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "deltaResultatCents": cl.resultat_cents - prev_res,
            "previousResultatCents": prev_res,
            "currentResultatCents": cl.resultat_cents,
        })
    });

    Ok((checklist, summary, missing, diff))
}

pub fn ensure_closing_dossiers(
    conn: &Connection,
    today: &str,
) -> DbResult<Vec<DeclarationDossier>> {
    let fy = load_latest_fy(conn)?;
    let cloture = fy.end_date.clone();
    let ag = add_months_ymd(&fy.end_date, 6).unwrap_or_else(|| cloture.clone());
    let depot = add_months_ymd(&fy.end_date, 7).unwrap_or_else(|| cloture.clone());
    if !any_closing_in_lead(today, &cloture, &ag, &depot) {
        return Ok(vec![]);
    }
    let due = nearest_closing_due(today, &cloture, &ag, &depot);
    let period = closing_period_for_fy(&fy, &due);
    let (checklist, summary, missing, diff) = build_closing_snapshot(conn, &fy, &period)?;
    let dossier = upsert_dossier_row(
        conn, "closing", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_closing_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "closing", period_key)?.ok_or_else(|| {
        format!("Dossier clôture {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let fy = load_latest_fy(conn)?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_closing_snapshot(conn, &fy, &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
    }
    let now = now_iso();
    let checklist_json = serde_json::to_string(&checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(&missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());
    let baseline_json = summary_json.clone();

    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            checklist_json = ?1,
            summary_json = ?2,
            missing_json = ?3,
            diff_json = ?4,
            baseline_json = ?5,
            prepared_at = ?6,
            updated_at = ?6
         WHERE id = ?7",
        params![
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            baseline_json,
            now,
            existing.id,
        ],
    )?;
    get_dossier(conn, existing.id)
}

pub fn prepare_closing_for_due_date(
    conn: &Connection,
    due_date: &str,
) -> DbResult<DeclarationDossier> {
    let period = closing_period_for_due(conn, due_date)?;
    let fy = load_latest_fy(conn)?;
    let (checklist, summary, missing, diff) = build_closing_snapshot(conn, &fy, &period)?;
    upsert_dossier_row(
        conn, "closing", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    prepare_closing_dossier(conn, &period.period_key)
}

pub fn refresh_closing_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "closing", period_key)?
        .ok_or_else(|| format!("Dossier clôture {period_key} introuvable"))?;
    let fy = load_latest_fy(conn)?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_closing_snapshot(conn, &fy, &period)?;
    upsert_dossier_row(
        conn, "closing", &period, &checklist, &summary, &missing, &diff, true,
    )
}

/// Période e-facture (année civile de l’échéance réception indicative).
pub fn einvoice_period_for_due(due_date: &str) -> DbResult<Ca3Period> {
    let (y, _m, _d) = parse_ymd(due_date)
        .ok_or_else(|| format!("Date d’échéance e-facture invalide : {due_date}"))?;
    Ok(Ca3Period {
        period_key: format!("einvoice-{y:04}"),
        period_from: format!("{y:04}-01-01"),
        period_to: format!("{y:04}-12-31"),
        due_date: due_date.to_string(),
    })
}

fn einvoice_receive_due(today: &str) -> String {
    let (y, _, _) = parse_ymd(today).unwrap_or((2026, 1, 1));
    format!("{y:04}-09-01")
}

fn build_einvoice_snapshot(
    conn: &Connection,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let _ = einvoice::migrate_einvoice(conn);
    let profile = einvoice::get_party_profile(conn)?;
    let queue = einvoice::list_queue(conn)?;
    let batches = einvoice::list_ereporting_batches(conn)?;

    let siret_ok = profile
        .siret
        .as_deref()
        .map(|s| s.trim().len() >= 9)
        .unwrap_or(false);
    let pdp_ok = profile
        .pdp_provider
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let outbound: Vec<_> = queue
        .iter()
        .filter(|q| q.direction == "outbound")
        .collect();
    let outbound_ready = outbound
        .iter()
        .filter(|q| matches!(q.lifecycle_status.as_str(), "local_ready" | "acked" | "sent"))
        .count() as i64;
    let outbound_queued = outbound
        .iter()
        .filter(|q| q.lifecycle_status == "queued")
        .count() as i64;
    let inbound_count = queue.iter().filter(|q| q.direction == "inbound").count() as i64;

    let draft_batches: Vec<_> = batches
        .iter()
        .filter(|b| {
            b.period_from == period.period_from
                && b.period_to == period.period_to
                && matches!(b.status.as_str(), "draft" | "exported")
        })
        .collect();
    let draft_count = draft_batches.len() as i64;
    let draft_entries: i64 = draft_batches.iter().map(|b| b.entry_count).sum();

    // File « prête » : aucun outbound encore `queued` (local_ready / traité, ou file vide).
    let queue_ready = outbound_queued == 0;

    let checklist = vec![
        ChecklistItem {
            code: "SIRET".into(),
            label: "Profil e-facture (SIRET) renseigné".into(),
            ok: siret_ok,
            detail: Some(
                profile
                    .siret
                    .clone()
                    .unwrap_or_else(|| "manquant".into()),
            ),
        },
        ChecklistItem {
            code: "PDP_STUB".into(),
            label: "Opérateur PDP stub configuré (Ma SAS)".into(),
            ok: pdp_ok,
            detail: Some(
                profile
                    .pdp_provider
                    .clone()
                    .unwrap_or_else(|| "non configuré".into()),
            ),
        },
        ChecklistItem {
            code: "QUEUE_READY".into(),
            label: "File outbound prête (local_ready) — stub HITL".into(),
            ok: queue_ready,
            detail: Some(format!(
                "{outbound_ready} prêt(s) · {outbound_queued} encore queued · {inbound_count} inbound"
            )),
        },
        ChecklistItem {
            code: "EREPORTING".into(),
            label: "Brouillon(s) e-reporting période".into(),
            ok: draft_count > 0,
            detail: Some(format!(
                "{draft_count} lot(s) · {draft_entries} ligne(s) — pas de dépôt"
            )),
        },
        ChecklistItem {
            code: "HITL_SEND".into(),
            label: "Envoi PDP / dépôt = validation humaine".into(),
            ok: true,
            detail: Some("SasCompta ne transmet rien — stub local seulement".into()),
        },
    ];

    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok && item.code != "HITL_SEND" {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "SIRET" | "PDP_STUB" => Some("ma-sas".into()),
                    "QUEUE_READY" | "EREPORTING" => Some("einvoice".into()),
                    _ => Some("einvoice".into()),
                },
            });
        }
    }

    let summary = json!({
        "periodKey": period.period_key,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "dueDate": period.due_date,
        "obligationPhase": profile.obligation_phase,
        "outboundCount": outbound.len() as i64,
        "outboundReadyCount": outbound_ready,
        "outboundQueuedCount": outbound_queued,
        "inboundCount": inbound_count,
        "ereportingDraftCount": draft_count,
        "ereportingEntryCount": draft_entries,
        "pdpConfigured": pdp_ok,
        "queueReady": queue_ready,
    });

    let prev = previous_prepared_baseline(conn, "einvoice", &period.period_key)?;
    let diff = prev.map(|baseline| {
        let prev_ready = baseline
            .get("outboundReadyCount")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_drafts = baseline
            .get("ereportingDraftCount")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_entries = baseline
            .get("ereportingEntryCount")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "deltaOutboundReady": outbound_ready - prev_ready,
            "deltaEreportingDrafts": draft_count - prev_drafts,
            "deltaEreportingEntries": draft_entries - prev_entries,
            "previousOutboundReady": prev_ready,
            "currentOutboundReady": outbound_ready,
        })
    });

    Ok((checklist, summary, missing, diff))
}

/// Applique les effets préparation C5 : file local_ready + brouillons e-reporting.
/// Aucun stub PDP submit / aucun réseau.
fn apply_einvoice_prepare_effects(
    conn: &Connection,
    period: &Ca3Period,
) -> DbResult<()> {
    let _ = einvoice::mark_outbound_queue_local_ready(conn)?;
    for kind in ["payments", "b2c", "international"] {
        let _ = einvoice::ensure_ereporting_draft(
            conn,
            &period.period_from,
            &period.period_to,
            kind,
        )?;
    }
    Ok(())
}

pub fn ensure_einvoice_dossiers(
    conn: &Connection,
    today: &str,
) -> DbResult<Vec<DeclarationDossier>> {
    let due = einvoice_receive_due(today);
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    if delta > EINVOICE_LEAD_DAYS {
        return Ok(vec![]);
    }
    let period = einvoice_period_for_due(&due)?;
    let (checklist, summary, missing, diff) = build_einvoice_snapshot(conn, &period)?;
    let dossier = upsert_dossier_row(
        conn, "einvoice", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_einvoice_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "einvoice", period_key)?.ok_or_else(|| {
        format!("Dossier e-facture {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    apply_einvoice_prepare_effects(conn, &period)?;
    let (checklist, summary, missing, diff) = build_einvoice_snapshot(conn, &period)?;
    upsert_dossier_row(
        conn, "einvoice", &period, &checklist, &summary, &missing, &diff, false,
    )?;
    let now = now_iso();
    let summary_json = summary.to_string();
    let baseline_json = summary_json.clone();
    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            baseline_json = ?1,
            prepared_at = COALESCE(prepared_at, ?2),
            updated_at = ?2
         WHERE kind = 'einvoice' AND period_key = ?3",
        params![baseline_json, now, period_key],
    )?;
    get_dossier_by_key(conn, "einvoice", period_key)?
        .ok_or_else(|| "Dossier e-facture introuvable après préparation".into())
}

pub fn prepare_einvoice_for_due_date(
    conn: &Connection,
    due_date: &str,
) -> DbResult<DeclarationDossier> {
    let period = einvoice_period_for_due(due_date)?;
    let (checklist, summary, missing, diff) = build_einvoice_snapshot(conn, &period)?;
    upsert_dossier_row(
        conn, "einvoice", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    prepare_einvoice_dossier(conn, &period.period_key)
}

pub fn refresh_einvoice_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "einvoice", period_key)?
        .ok_or_else(|| format!("Dossier e-facture {period_key} introuvable"))?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_einvoice_snapshot(conn, &period)?;
    upsert_dossier_row(
        conn, "einvoice", &period, &checklist, &summary, &missing, &diff, true,
    )
}

// ─── Phase E2 — Acomptes IS + liasse (brouillon local) ─────────────────────

/// Estimate IS PME simplifié (centimes). Résultat ≤ 0 → 0.
/// 15 % jusqu’à 42 500 €, 25 % au-delà. Disclaimer : pas un résultat fiscal.
pub fn estimate_is_cents(resultat_cents: i64) -> i64 {
    if resultat_cents <= 0 {
        return 0;
    }
    let thr = IS_REDUCED_RATE_THRESHOLD_CENTS;
    if resultat_cents <= thr {
        resultat_cents * 15 / 100
    } else {
        thr * 15 / 100 + (resultat_cents - thr) * 25 / 100
    }
}

/// Prochaine échéance acompte IS : 15 mars / juin / septembre / décembre.
pub fn next_is_acompte_due(today: &str) -> String {
    let (y, m, d) = parse_ymd(today).unwrap_or((2026, 1, 1));
    let candidates = [
        (y, 3u32),
        (y, 6),
        (y, 9),
        (y, 12),
        (y + 1, 3),
    ];
    for (cy, cm) in candidates {
        if cy > y || (cy == y && (cm > m || (cm == m && d <= 15))) {
            return format!("{cy:04}-{cm:02}-15");
        }
    }
    format!("{:04}-03-15", y + 1)
}

/// Période acompte : due 15/03 → A1, 15/06 → A2, 15/09 → A3, 15/12 → A4.
/// Période calendaire = exercice civil de l’année de l’échéance (indicatif).
pub fn is_acompte_period_for_due(due_date: &str) -> DbResult<Ca3Period> {
    let (y, m, _d) = parse_ymd(due_date)
        .ok_or_else(|| format!("Date d’échéance IS invalide : {due_date}"))?;
    let (anum, q_start_m) = match m {
        1..=3 => (1u32, 1u32),
        4..=6 => (2, 4),
        7..=9 => (3, 7),
        _ => (4, 10),
    };
    let q_end_m = q_start_m + 2;
    let last = last_day_of_month(y, q_end_m);
    Ok(Ca3Period {
        period_key: format!("{y:04}-A{anum}"),
        period_from: format!("{y:04}-{q_start_m:02}-01"),
        period_to: format!("{y:04}-{q_end_m:02}-{last:02}"),
        due_date: due_date.to_string(),
    })
}

/// Liasse / solde : échéance indicative 15 mai de l’année suivant la clôture.
pub fn liasse_due_for_fy_end(fy_end: &str) -> DbResult<String> {
    let (y, _m, _d) = parse_ymd(fy_end)
        .ok_or_else(|| format!("Date de clôture invalide : {fy_end}"))?;
    Ok(format!("{:04}-05-15", y + 1))
}

pub fn liasse_period_for_fy(fy: &FiscalYear, due_date: &str) -> Ca3Period {
    Ca3Period {
        period_key: format!("{}-liasse", fy.label),
        period_from: fy.start_date.clone(),
        period_to: fy.end_date.clone(),
        due_date: due_date.to_string(),
    }
}

fn resultat_for_range(conn: &Connection, from: &str, to: &str) -> DbResult<i64> {
    let filter = statements::year_filter(from, to);
    let cr = statements::build_income_statement(conn, &filter)?;
    Ok(cr.resultat_cents)
}

fn build_is_snapshot(
    conn: &Connection,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let org = super::load_organization(conn)?;
    let fy = load_latest_fy(conn)?;
    // Agrégat : résultat de l’exercice courant (YTD jusqu’à period_to ou fin FY).
    let to = if period.period_to.as_str() < fy.end_date.as_str() {
        period.period_to.clone()
    } else {
        fy.end_date.clone()
    };
    let from = fy.start_date.clone();
    let resultat = resultat_for_range(conn, &from, &to)?;
    let is_est = estimate_is_cents(resultat);
    let acompte = if is_est > 0 { is_est / 4 } else { 0 };

    let siret_ok = org
        .siret
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_result = true; // always computed
    let positive = resultat > 0;

    let checklist = vec![
        ChecklistItem {
            code: "SIRET".into(),
            label: "SIRET renseigné (Ma SAS)".into(),
            ok: siret_ok,
            detail: Some(if siret_ok {
                org.siret.clone().unwrap_or_default()
            } else {
                "Manquant".into()
            }),
        },
        ChecklistItem {
            code: "RESULTAT".into(),
            label: "Résultat comptable calculé (CR simplifié)".into(),
            ok: has_result,
            detail: Some(format!("{resultat} centimes")),
        },
        ChecklistItem {
            code: "IS_ESTIMATE".into(),
            label: "Estimation IS PME simplifiée (15 % / 25 %)".into(),
            ok: true,
            detail: Some(format!(
                "{is_est} centimes · acompte proposé {acompte} (¼) · non fiscal"
            )),
        },
        ChecklistItem {
            code: "HITL_PAY".into(),
            label: "Paiement IS = confirmation humaine (jamais auto)".into(),
            ok: true,
            detail: Some("SasCompta prépare le dossier — aucun prélèvement".into()),
        },
        ChecklistItem {
            code: "PROFIT".into(),
            label: if positive {
                "Résultat positif — acompte potentiel".into()
            } else {
                "Résultat ≤ 0 — acompte proposé à 0".into()
            },
            ok: true,
            detail: Some(if positive {
                "Vérifiez avec un EC si besoin".into()
            } else {
                "Pas d’acompte estimé".into()
            }),
        },
    ];

    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "SIRET" => Some("ma-sas".into()),
                    _ => Some("tva".into()),
                },
            });
        }
    }

    let summary = json!({
        "kind": "is",
        "periodKey": period.period_key,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "fiscalYearLabel": fy.label,
        "resultatCents": resultat,
        "estimatedIsCents": is_est,
        "suggestedAcompteCents": acompte,
        "rateNote": "PME simplifié 15%/25% — pas un résultat fiscal",
        "dueDate": period.due_date,
        "disclaimer": "Brouillon local. Pas de télédéclaration. Paiement = HITL.",
    });

    let prev = previous_prepared_baseline(conn, "is", &period.period_key)?;
    let diff = prev.map(|baseline| {
        let prev_acompte = baseline
            .get("suggestedAcompteCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_is = baseline
            .get("estimatedIsCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "deltaSuggestedAcompteCents": acompte - prev_acompte,
            "previousSuggestedAcompteCents": prev_acompte,
            "currentSuggestedAcompteCents": acompte,
            "deltaEstimatedIsCents": is_est - prev_is,
            "previousEstimatedIsCents": prev_is,
            "currentEstimatedIsCents": is_est,
        })
    });

    Ok((checklist, summary, missing, diff))
}

fn build_liasse_snapshot(
    conn: &Connection,
    fy: &FiscalYear,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let org = super::load_organization(conn)?;
    let resultat = resultat_for_range(conn, &fy.start_date, &fy.end_date)?;
    let is_est = estimate_is_cents(resultat);
    let pack = closing::build_publication_pack(conn, fy)?;
    let cl = closing::closing_checklist(conn)?;

    let siret_ok = org
        .siret
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let pack_balanced = pack.balance_ecart_cents == 0
        && pack.total_actif_cents == pack.total_passif_cents;

    let checklist = vec![
        ChecklistItem {
            code: "SIRET".into(),
            label: "SIRET renseigné (Ma SAS)".into(),
            ok: siret_ok,
            detail: Some(if siret_ok {
                org.siret.clone().unwrap_or_default()
            } else {
                "Manquant".into()
            }),
        },
        ChecklistItem {
            code: "CLOSING_OK".into(),
            label: "Checklist clôture globale".into(),
            ok: cl.all_ok,
            detail: Some(format!("résultat checklist {}", cl.resultat_cents)),
        },
        ChecklistItem {
            code: "PACK".into(),
            label: "Pack greffe / états calculables".into(),
            ok: pack_balanced,
            detail: Some(format!(
                "écart {} · résultat pack {}",
                pack.balance_ecart_cents, pack.resultat_cents
            )),
        },
        ChecklistItem {
            code: "IS_ESTIMATE".into(),
            label: "IS estimé sur résultat comptable (simplifié)".into(),
            ok: true,
            detail: Some(format!("{is_est} centimes — non certifié")),
        },
        ChecklistItem {
            code: "LIASSE_HITL".into(),
            label: "Liasse / dépôt fiscal = validation humaine".into(),
            ok: true,
            detail: Some(
                "Export local orienté liasse — pas de télédéclaration dans SasCompta".into(),
            ),
        },
    ];

    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok && item.code != "LIASSE_HITL" {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "SIRET" => Some("ma-sas".into()),
                    "CLOSING_OK" | "PACK" => Some("cloture".into()),
                    _ => Some("tva".into()),
                },
            });
        }
    }

    let summary = json!({
        "kind": "liasse",
        "periodKey": period.period_key,
        "fiscalYearLabel": fy.label,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "resultatCents": resultat,
        "estimatedIsCents": is_est,
        "packResultatCents": pack.resultat_cents,
        "packBalanceEcartCents": pack.balance_ecart_cents,
        "dueDate": period.due_date,
        "disclaimer": "Brouillon liasse-oriented. Pas une liasse 2065 certifiée. Dépôt = HITL / EC.",
    });

    let prev = previous_prepared_baseline(conn, "liasse", &period.period_key)?;
    let diff = prev.map(|baseline| {
        let prev_res = baseline
            .get("resultatCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let prev_is = baseline
            .get("estimatedIsCents")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "deltaResultatCents": resultat - prev_res,
            "previousResultatCents": prev_res,
            "currentResultatCents": resultat,
            "deltaEstimatedIsCents": is_est - prev_is,
            "previousEstimatedIsCents": prev_is,
            "currentEstimatedIsCents": is_est,
        })
    });

    Ok((checklist, summary, missing, diff))
}

pub fn ensure_is_dossiers(conn: &Connection, today: &str) -> DbResult<Vec<DeclarationDossier>> {
    let due = next_is_acompte_due(today);
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    if delta > IS_LEAD_DAYS {
        return Ok(vec![]);
    }
    let period = is_acompte_period_for_due(&due)?;
    let (checklist, summary, missing, diff) = build_is_snapshot(conn, &period)?;
    let dossier = upsert_dossier_row(
        conn, "is", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_is_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "is", period_key)?.ok_or_else(|| {
        format!("Dossier IS {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_is_snapshot(conn, &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
    }
    let now = now_iso();
    let checklist_json = serde_json::to_string(&checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(&missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());
    let baseline_json = summary_json.clone();

    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            checklist_json = ?1,
            summary_json = ?2,
            missing_json = ?3,
            diff_json = ?4,
            baseline_json = ?5,
            prepared_at = ?6,
            updated_at = ?6
         WHERE id = ?7",
        params![
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            baseline_json,
            now,
            existing.id,
        ],
    )?;
    get_dossier(conn, existing.id)
}

pub fn prepare_is_for_due_date(conn: &Connection, due_date: &str) -> DbResult<DeclarationDossier> {
    let period = is_acompte_period_for_due(due_date)?;
    let (checklist, summary, missing, diff) = build_is_snapshot(conn, &period)?;
    upsert_dossier_row(conn, "is", &period, &checklist, &summary, &missing, &diff, true)?;
    prepare_is_dossier(conn, &period.period_key)
}

pub fn refresh_is_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "is", period_key)?
        .ok_or_else(|| format!("Dossier IS {period_key} introuvable"))?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_is_snapshot(conn, &period)?;
    upsert_dossier_row(conn, "is", &period, &checklist, &summary, &missing, &diff, true)
}

pub fn ensure_liasse_dossiers(
    conn: &Connection,
    today: &str,
) -> DbResult<Vec<DeclarationDossier>> {
    let fy = load_latest_fy(conn)?;
    let due = liasse_due_for_fy_end(&fy.end_date)?;
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    if delta > LIASSE_LEAD_DAYS {
        return Ok(vec![]);
    }
    let period = liasse_period_for_fy(&fy, &due);
    let (checklist, summary, missing, diff) = build_liasse_snapshot(conn, &fy, &period)?;
    let dossier = upsert_dossier_row(
        conn, "liasse", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_liasse_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "liasse", period_key)?.ok_or_else(|| {
        format!("Dossier liasse {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let fy = load_latest_fy(conn)?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_liasse_snapshot(conn, &fy, &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
    }
    let now = now_iso();
    let checklist_json = serde_json::to_string(&checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(&missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());
    let baseline_json = summary_json.clone();

    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            checklist_json = ?1,
            summary_json = ?2,
            missing_json = ?3,
            diff_json = ?4,
            baseline_json = ?5,
            prepared_at = ?6,
            updated_at = ?6
         WHERE id = ?7",
        params![
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            baseline_json,
            now,
            existing.id,
        ],
    )?;
    get_dossier(conn, existing.id)
}

pub fn prepare_liasse_for_due_date(
    conn: &Connection,
    due_date: &str,
) -> DbResult<DeclarationDossier> {
    let fy = load_latest_fy(conn)?;
    let period = liasse_period_for_fy(&fy, due_date);
    let (checklist, summary, missing, diff) = build_liasse_snapshot(conn, &fy, &period)?;
    upsert_dossier_row(
        conn, "liasse", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    prepare_liasse_dossier(conn, &period.period_key)
}

pub fn refresh_liasse_dossier(
    conn: &Connection,
    period_key: &str,
) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "liasse", period_key)?
        .ok_or_else(|| format!("Dossier liasse {period_key} introuvable"))?;
    let fy = load_latest_fy(conn)?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_liasse_snapshot(conn, &fy, &period)?;
    upsert_dossier_row(
        conn, "liasse", &period, &checklist, &summary, &missing, &diff, true,
    )
}

// ─── Phase E3 — CFE / CVAE (si params société) ─────────────────────────────

/// CFE : échéance indicative 15 décembre.
pub fn next_cfe_due(today: &str) -> String {
    let (y, m, d) = parse_ymd(today).unwrap_or((2026, 1, 1));
    if m < 12 || (m == 12 && d <= 15) {
        format!("{y:04}-12-15")
    } else {
        format!("{:04}-12-15", y + 1)
    }
}

pub fn cfe_period_for_due(due_date: &str) -> DbResult<Ca3Period> {
    let (y, _m, _d) = parse_ymd(due_date)
        .ok_or_else(|| format!("Date d’échéance CFE invalide : {due_date}"))?;
    Ok(Ca3Period {
        period_key: format!("cfe-{y:04}"),
        period_from: format!("{y:04}-01-01"),
        period_to: format!("{y:04}-12-31"),
        due_date: due_date.to_string(),
    })
}

/// CVAE : prochaine parmi 15/06, 15/09 (acomptes) et 15/05 N+1 (solde année civile).
pub fn next_cvae_due(today: &str) -> String {
    let (y, m, d) = parse_ymd(today).unwrap_or((2026, 1, 1));
    let candidates = [
        (y, 5u32),  // solde année N−1 (indicatif 15/05)
        (y, 6),
        (y, 9),
        (y + 1, 5),
        (y + 1, 6),
    ];
    for (cy, cm) in candidates {
        if cy > y || (cy == y && (cm > m || (cm == m && d <= 15))) {
            return format!("{cy:04}-{cm:02}-15");
        }
    }
    format!("{:04}-05-15", y + 1)
}

pub fn cvae_period_for_due(due_date: &str) -> DbResult<Ca3Period> {
    let (y, m, _d) = parse_ymd(due_date)
        .ok_or_else(|| format!("Date d’échéance CVAE invalide : {due_date}"))?;
    let (key, from, to) = if m == 5 {
        // Solde année civile N−1
        let py = y - 1;
        (
            format!("cvae-{py:04}-solde"),
            format!("{py:04}-01-01"),
            format!("{py:04}-12-31"),
        )
    } else if m == 6 {
        (
            format!("cvae-{y:04}-A1"),
            format!("{y:04}-01-01"),
            format!("{y:04}-06-30"),
        )
    } else {
        (
            format!("cvae-{y:04}-A2"),
            format!("{y:04}-07-01"),
            format!("{y:04}-12-31"),
        )
    };
    Ok(Ca3Period {
        period_key: key,
        period_from: from,
        period_to: to,
        due_date: due_date.to_string(),
    })
}

fn build_local_tax_snapshot(
    conn: &Connection,
    kind: &str,
    period: &Ca3Period,
) -> DbResult<(Vec<ChecklistItem>, Value, Vec<MissingPiece>, Option<Value>)> {
    let org = super::load_organization(conn)?;
    let enabled = match kind {
        "cfe" => org.cfe_enabled,
        "cvae" => org.cvae_enabled,
        _ => false,
    };
    let label = if kind == "cfe" { "CFE" } else { "CVAE" };
    let siret_ok = org
        .siret
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let checklist = vec![
        ChecklistItem {
            code: "PARAM".into(),
            label: format!("{label} activée dans Ma SAS"),
            ok: enabled,
            detail: Some(if enabled {
                "Paramètre société actif".into()
            } else {
                "Inactive — activez dans Ma SAS pour suivre l’échéance".into()
            }),
        },
        ChecklistItem {
            code: "SIRET".into(),
            label: "SIRET renseigné (Ma SAS)".into(),
            ok: siret_ok,
            detail: Some(if siret_ok {
                org.siret.clone().unwrap_or_default()
            } else {
                "Manquant".into()
            }),
        },
        ChecklistItem {
            code: "HITL_PAY".into(),
            label: format!("Paiement {label} = confirmation humaine (jamais auto)"),
            ok: true,
            detail: Some("Dossier local uniquement — aucun prélèvement SasCompta".into()),
        },
        ChecklistItem {
            code: "AMOUNT".into(),
            label: format!("Montant {label} à saisir / vérifier (avis d’imposition)"),
            ok: false,
            detail: Some(
                "SasCompta ne calcule pas la CFE/CVAE — reportez l’avis DGFiP".into(),
            ),
        },
    ];

    let mut missing = Vec::new();
    for item in &checklist {
        if !item.ok && item.code != "HITL_PAY" {
            missing.push(MissingPiece {
                code: item.code.clone(),
                label: item.label.clone(),
                detail: item.detail.clone(),
                nav_target: match item.code.as_str() {
                    "PARAM" | "SIRET" => Some("ma-sas".into()),
                    _ => Some("tva".into()),
                },
            });
        }
    }

    let summary = json!({
        "kind": kind,
        "periodKey": period.period_key,
        "periodFrom": period.period_from,
        "periodTo": period.period_to,
        "dueDate": period.due_date,
        "enabled": enabled,
        "disclaimer": format!(
            "Brouillon local {label}. Pas de calcul fiscal automatique. Paiement = HITL."
        ),
    });

    let prev = previous_prepared_baseline(conn, kind, &period.period_key)?;
    let diff = prev.map(|baseline| {
        json!({
            "previousPeriodKey": baseline.get("periodKey").cloned().unwrap_or(Value::Null),
            "previousEnabled": baseline.get("enabled").cloned().unwrap_or(Value::Null),
            "currentEnabled": enabled,
        })
    });

    Ok((checklist, summary, missing, diff))
}

fn mark_dossier_prepared(
    conn: &Connection,
    existing: &DeclarationDossier,
    checklist: &[ChecklistItem],
    summary: &Value,
    missing: &[MissingPiece],
    diff: &Option<Value>,
) -> DbResult<DeclarationDossier> {
    let now = now_iso();
    let checklist_json = serde_json::to_string(checklist).unwrap_or_else(|_| "[]".into());
    let summary_json = summary.to_string();
    let missing_json = serde_json::to_string(missing).unwrap_or_else(|_| "[]".into());
    let diff_json = diff.as_ref().map(|d| d.to_string());
    let baseline_json = summary_json.clone();
    conn.execute(
        "UPDATE declaration_dossier SET
            status = 'prepared',
            checklist_json = ?1,
            summary_json = ?2,
            missing_json = ?3,
            diff_json = ?4,
            baseline_json = ?5,
            prepared_at = ?6,
            updated_at = ?6
         WHERE id = ?7",
        params![
            checklist_json,
            summary_json,
            missing_json,
            diff_json,
            baseline_json,
            now,
            existing.id,
        ],
    )?;
    get_dossier(conn, existing.id)
}

pub fn ensure_cfe_dossiers(conn: &Connection, today: &str) -> DbResult<Vec<DeclarationDossier>> {
    let org = super::load_organization(conn)?;
    if !org.cfe_enabled {
        return Ok(vec![]);
    }
    let due = next_cfe_due(today);
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    if delta > CFE_LEAD_DAYS {
        return Ok(vec![]);
    }
    let period = cfe_period_for_due(&due)?;
    let (checklist, summary, missing, diff) = build_local_tax_snapshot(conn, "cfe", &period)?;
    let dossier = upsert_dossier_row(
        conn, "cfe", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_cfe_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "cfe", period_key)?.ok_or_else(|| {
        format!("Dossier CFE {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_local_tax_snapshot(conn, "cfe", &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
    }
    mark_dossier_prepared(conn, &existing, &checklist, &summary, &missing, &diff)
}

pub fn prepare_cfe_for_due_date(conn: &Connection, due_date: &str) -> DbResult<DeclarationDossier> {
    let org = super::load_organization(conn)?;
    if !org.cfe_enabled {
        return Err("CFE inactive dans Ma SAS — activez le paramètre pour préparer un dossier".into());
    }
    let period = cfe_period_for_due(due_date)?;
    let (checklist, summary, missing, diff) = build_local_tax_snapshot(conn, "cfe", &period)?;
    upsert_dossier_row(conn, "cfe", &period, &checklist, &summary, &missing, &diff, true)?;
    prepare_cfe_dossier(conn, &period.period_key)
}

pub fn refresh_cfe_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "cfe", period_key)?
        .ok_or_else(|| format!("Dossier CFE {period_key} introuvable"))?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_local_tax_snapshot(conn, "cfe", &period)?;
    upsert_dossier_row(conn, "cfe", &period, &checklist, &summary, &missing, &diff, true)
}

pub fn ensure_cvae_dossiers(conn: &Connection, today: &str) -> DbResult<Vec<DeclarationDossier>> {
    let org = super::load_organization(conn)?;
    if !org.cvae_enabled {
        return Ok(vec![]);
    }
    let due = next_cvae_due(today);
    let delta = days_between(today, &due).unwrap_or(i64::MAX);
    if delta > CVAE_LEAD_DAYS {
        return Ok(vec![]);
    }
    let period = cvae_period_for_due(&due)?;
    let (checklist, summary, missing, diff) = build_local_tax_snapshot(conn, "cvae", &period)?;
    let dossier = upsert_dossier_row(
        conn, "cvae", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    Ok(vec![dossier])
}

pub fn prepare_cvae_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "cvae", period_key)?.ok_or_else(|| {
        format!("Dossier CVAE {period_key} introuvable — assurez d’abord l’échéance")
    })?;
    let period = Ca3Period {
        period_key: existing.period_key.clone(),
        period_from: existing.period_from.clone(),
        period_to: existing.period_to.clone(),
        due_date: existing.due_date.clone(),
    };
    let (checklist, mut summary, missing, diff) = build_local_tax_snapshot(conn, "cvae", &period)?;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("periodKey".into(), json!(period.period_key));
    }
    mark_dossier_prepared(conn, &existing, &checklist, &summary, &missing, &diff)
}

pub fn prepare_cvae_for_due_date(
    conn: &Connection,
    due_date: &str,
) -> DbResult<DeclarationDossier> {
    let org = super::load_organization(conn)?;
    if !org.cvae_enabled {
        return Err(
            "CVAE inactive dans Ma SAS — activez le paramètre pour préparer un dossier".into(),
        );
    }
    let period = cvae_period_for_due(due_date)?;
    let (checklist, summary, missing, diff) = build_local_tax_snapshot(conn, "cvae", &period)?;
    upsert_dossier_row(
        conn, "cvae", &period, &checklist, &summary, &missing, &diff, true,
    )?;
    prepare_cvae_dossier(conn, &period.period_key)
}

pub fn refresh_cvae_dossier(conn: &Connection, period_key: &str) -> DbResult<DeclarationDossier> {
    let existing = get_dossier_by_key(conn, "cvae", period_key)?
        .ok_or_else(|| format!("Dossier CVAE {period_key} introuvable"))?;
    let period = Ca3Period {
        period_key: existing.period_key,
        period_from: existing.period_from,
        period_to: existing.period_to,
        due_date: existing.due_date,
    };
    let (checklist, summary, missing, diff) = build_local_tax_snapshot(conn, "cvae", &period)?;
    upsert_dossier_row(
        conn, "cvae", &period, &checklist, &summary, &missing, &diff, true,
    )
}

fn next_monthly_vat_due(today: &str) -> String {
    let (y, m, d) = parse_ymd(today).unwrap_or((2026, 1, 1));
    if d <= 19 {
        format!("{y:04}-{m:02}-19")
    } else if m == 12 {
        format!("{:04}-01-19", y + 1)
    } else {
        format!("{y:04}-{:02}-19", m + 1)
    }
}

fn next_quarterly_vat_due(today: &str) -> String {
    let (y, m, d) = parse_ymd(today).unwrap_or((2026, 1, 1));
    // Fins de trimestres : 3,6,9,12 → échéance 19 du mois suivant.
    let candidates = [
        (y, 4u32),
        (y, 7),
        (y, 10),
        (y + 1, 1),
        (y + 1, 4),
    ];
    for (cy, cm) in candidates {
        if cy > y || (cy == y && (cm > m || (cm == m && d <= 19))) {
            return format!("{cy:04}-{cm:02}-19");
        }
    }
    format!("{:04}-04-19", y + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_demo_workspace, open_connection, SCHEMA_VERSION};
    use tempfile::tempdir;

    #[test]
    fn ca3_monthly_period_is_previous_month() {
        let p = ca3_period_for_due("2026-05-19", "reel_mensuel").unwrap();
        assert_eq!(p.period_key, "2026-04");
        assert_eq!(p.period_from, "2026-04-01");
        assert_eq!(p.period_to, "2026-04-30");
    }

    #[test]
    fn ca3_quarterly_period_q1() {
        let p = ca3_period_for_due("2026-04-19", "reel_trimestriel").unwrap();
        assert_eq!(p.period_key, "2026-Q1");
        assert_eq!(p.period_from, "2026-01-01");
        assert_eq!(p.period_to, "2026-03-31");
    }

    #[test]
    fn ensure_and_prepare_ca3_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("ca3.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let v: i32 = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
            .parse()
            .unwrap();
        assert!(v >= SCHEMA_VERSION);

        // 2026-05-01 → due 19/05 → dans J−21
        let ensured = ensure_ca3_dossiers(&conn, "2026-05-01").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "ca3");
        assert_eq!(ensured[0].period_key, "2026-04");
        assert_eq!(ensured[0].status, "open");
        assert!(!ensured[0].checklist.is_empty());

        let prepared = prepare_ca3_dossier(&conn, "2026-04").unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.baseline.is_some());
        assert!(prepared.prepared_at.is_some());

        // Avant J−N : due 19/04 depuis le 25/03 = 25 j > 21
        let early = ensure_ca3_dossiers(&conn, "2026-03-25").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn prepare_for_due_creates_if_needed() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("ca3b.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let d = prepare_ca3_for_due_date(&conn, "2026-06-19").unwrap();
        assert_eq!(d.period_key, "2026-05");
        assert_eq!(d.status, "prepared");
    }

    #[test]
    fn social_period_is_previous_month() {
        let p = social_period_for_due("2026-05-05").unwrap();
        assert_eq!(p.period_key, "2026-04");
        assert_eq!(p.period_from, "2026-04-01");
        assert_eq!(p.period_to, "2026-04-30");
    }

    #[test]
    fn ensure_and_prepare_social_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("social.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // 2026-05-01 → due DSN 05/05 → dans J−21 ; période = avril
        let ensured = ensure_social_dossiers(&conn, "2026-05-01").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "social");
        assert_eq!(ensured[0].period_key, "2026-04");
        assert!(!ensured[0].checklist.is_empty());

        let prepared = prepare_social_dossier(&conn, "2026-04").unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.baseline.is_some());

        // Avant J−N : due 05/05 depuis le 10/04 = 25 j > 21
        let early = ensure_social_dossiers(&conn, "2026-04-10").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn ensure_and_prepare_closing_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("closing.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let fy = load_latest_fy(&conn).unwrap();
        // Demo FY ends 2026-12-31 → within J−21 on 2026-12-15
        let ensured = ensure_closing_dossiers(&conn, "2026-12-15").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "closing");
        assert_eq!(ensured[0].period_key, fy.label);
        assert!(!ensured[0].checklist.is_empty());

        let prepared = prepare_closing_dossier(&conn, &fy.label).unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.baseline.is_some());

        // Loin avant clôture / AG / dépôt
        let early = ensure_closing_dossiers(&conn, "2026-06-01").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn ensure_and_prepare_einvoice_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("einvoice.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // 2026-08-20 → due 01/09 → dans J−21
        let ensured = ensure_einvoice_dossiers(&conn, "2026-08-20").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "einvoice");
        assert_eq!(ensured[0].period_key, "einvoice-2026");
        assert!(!ensured[0].checklist.is_empty());

        let prepared = prepare_einvoice_dossier(&conn, "einvoice-2026").unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.baseline.is_some());
        // Préparation → brouillons e-reporting + file local_ready
        let drafts = einvoice::list_ereporting_batches(&conn).unwrap();
        assert!(drafts.iter().any(|b| b.status == "draft"));
        let queue_ready = prepared
            .checklist
            .iter()
            .find(|c| c.code == "QUEUE_READY")
            .unwrap();
        assert!(queue_ready.ok);

        // Avant J−N : due 01/09 depuis le 01/07 = 62 j > 21
        let early = ensure_einvoice_dossiers(&conn, "2026-07-01").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn estimate_is_pme_bands() {
        assert_eq!(estimate_is_cents(0), 0);
        assert_eq!(estimate_is_cents(-100), 0);
        // 10 000 € → 15 % = 1 500 €
        assert_eq!(estimate_is_cents(1_000_000), 150_000);
        // 50 000 € → 42 500×15% + 7 500×25% = 6 375 + 1 875 = 8 250 €
        assert_eq!(estimate_is_cents(5_000_000), 825_000);
    }

    #[test]
    fn is_acompte_period_march_is_a1() {
        let p = is_acompte_period_for_due("2026-03-15").unwrap();
        assert_eq!(p.period_key, "2026-A1");
        assert_eq!(p.period_from, "2026-01-01");
        assert_eq!(p.period_to, "2026-03-31");
    }

    #[test]
    fn next_is_acompte_rolls_after_15() {
        assert_eq!(next_is_acompte_due("2026-03-10"), "2026-03-15");
        assert_eq!(next_is_acompte_due("2026-03-16"), "2026-06-15");
        assert_eq!(next_is_acompte_due("2026-12-16"), "2027-03-15");
    }

    #[test]
    fn ensure_and_prepare_is_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("is.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // 2026-03-01 → due 15/03 → dans J−21
        let ensured = ensure_is_dossiers(&conn, "2026-03-01").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "is");
        assert_eq!(ensured[0].period_key, "2026-A1");
        assert!(!ensured[0].checklist.is_empty());

        let prepared = prepare_is_dossier(&conn, "2026-A1").unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.baseline.is_some());
        assert!(prepared.summary.get("estimatedIsCents").is_some());
        assert!(prepared.summary.get("suggestedAcompteCents").is_some());

        let early = ensure_is_dossiers(&conn, "2026-02-01").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn ensure_and_prepare_liasse_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("liasse.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let fy = load_latest_fy(&conn).unwrap();
        // FY end 2026-12-31 → liasse due 2027-05-15
        let ensured = ensure_liasse_dossiers(&conn, "2027-05-01").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "liasse");
        assert_eq!(
            ensured[0].period_key,
            format!("{}-liasse", fy.label)
        );

        let prepared = prepare_liasse_dossier(&conn, &ensured[0].period_key).unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.baseline.is_some());

        let early = ensure_liasse_dossiers(&conn, "2026-06-01").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn cfe_cvae_off_by_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cfe-off.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        assert!(ensure_cfe_dossiers(&conn, "2026-12-01").unwrap().is_empty());
        assert!(ensure_cvae_dossiers(&conn, "2026-06-01").unwrap().is_empty());
        assert_eq!(next_cfe_due("2026-11-20"), "2026-12-15");
        assert_eq!(next_cvae_due("2026-05-20"), "2026-06-15");
    }

    #[test]
    fn ensure_and_prepare_cfe_when_enabled() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cfe-on.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        conn.execute("UPDATE organization SET cfe_enabled = 1 WHERE id = 1", [])
            .unwrap();

        let ensured = ensure_cfe_dossiers(&conn, "2026-12-01").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "cfe");
        assert_eq!(ensured[0].period_key, "cfe-2026");

        let prepared = prepare_cfe_dossier(&conn, "cfe-2026").unwrap();
        assert_eq!(prepared.status, "prepared");
        assert!(prepared.missing.iter().any(|m| m.code == "AMOUNT"));

        let early = ensure_cfe_dossiers(&conn, "2026-10-01").unwrap();
        assert!(early.is_empty());
    }

    #[test]
    fn ensure_and_prepare_cvae_when_enabled() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cvae-on.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        conn.execute("UPDATE organization SET cvae_enabled = 1 WHERE id = 1", [])
            .unwrap();

        let ensured = ensure_cvae_dossiers(&conn, "2026-06-01").unwrap();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0].kind, "cvae");
        assert_eq!(ensured[0].period_key, "cvae-2026-A1");

        let prepared = prepare_cvae_for_due_date(&conn, "2026-06-15").unwrap();
        assert_eq!(prepared.status, "prepared");
    }
}
