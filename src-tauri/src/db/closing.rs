//! J7 — Clôture d'exercice, à-nouveaux, pack publication ZIP, FEC brouillon.

use super::assets;
use super::ledger;
use super::reporting::{balance_report, write_text_file};
use super::statements;
use super::DbResult;
use crate::models::*;
use chrono::{Datelike, Local, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

pub fn migrate_closing(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS closing_event (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            fiscal_year_id INTEGER NOT NULL REFERENCES fiscal_year(id),
            closed_at TEXT NOT NULL,
            an_entry_id INTEGER REFERENCES entry(id),
            next_fiscal_year_id INTEGER REFERENCES fiscal_year(id),
            pack_path TEXT,
            notes TEXT
        );
        "#,
    )?;
    Ok(())
}

/// Utilitaire de migration / tests : force tous les exercices en `open`.
pub fn reopen_all_fiscal_years(conn: &Connection) -> DbResult<usize> {
    let n = conn.execute(
        "UPDATE fiscal_year SET status = 'open' WHERE status != 'open'",
        [],
    )?;
    Ok(n)
}

/// Exercice civil calendaire `YYYY-01-01` → `YYYY-12-31` (même année).
fn is_civil_calendar_year(fy: &FiscalYear) -> bool {
    let start = fy.start_date.as_str();
    let end = fy.end_date.as_str();
    start.len() == 10
        && end.len() == 10
        && &start[5..] == "01-01"
        && &end[5..] == "12-31"
        && start.as_bytes()[0..4] == end.as_bytes()[0..4]
}

fn rank_current_fiscal_years(a: &FiscalYear, b: &FiscalYear) -> std::cmp::Ordering {
    // Décalé (non civil) avant civil catch-up — sans toucher aux bornes stockées.
    is_civil_calendar_year(a)
        .cmp(&is_civil_calendar_year(b))
        .then_with(|| b.end_date.cmp(&a.end_date))
        .then_with(|| b.start_date.cmp(&a.start_date))
        .then_with(|| b.id.cmp(&a.id))
}

/// Exercice « courant » pour Ma SAS / Accueil / clôture (pas le rattachement import).
///
/// Le rattrapage peut créer des exercices civils `01/01–31/12` avec un
/// `start_date` plus récent que l’exercice décalé de la société (ex. fin 31/05).
/// `ORDER BY start_date DESC` affichait alors janv.–déc. à tort. On préfère un
/// exercice **ouvert qui couvre aujourd’hui**, et parmi eux un **décalé**.
pub fn current_fiscal_year(conn: &Connection) -> DbResult<FiscalYear> {
    let today = Local::now().date_naive().format("%Y-%m-%d").to_string();
    current_fiscal_year_on(conn, &today)
}

/// Variante testable de [`current_fiscal_year`] (date de référence fixe).
pub fn current_fiscal_year_on(conn: &Connection, on_date: &str) -> DbResult<FiscalYear> {
    let mut stmt = conn.prepare(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year",
    )?;
    let all: Vec<FiscalYear> = stmt
        .query_map([], |r| {
            Ok(FiscalYear {
                id: r.get(0)?,
                label: r.get(1)?,
                start_date: r.get(2)?,
                end_date: r.get(3)?,
                status: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if all.is_empty() {
        return Err("Aucun exercice".into());
    }

    let pick = |cands: &[FiscalYear]| -> Option<FiscalYear> {
        cands.iter().min_by(|a, b| rank_current_fiscal_years(a, b)).cloned()
    };

    let open: Vec<FiscalYear> = all
        .iter()
        .filter(|y| y.status == "open")
        .cloned()
        .collect();
    let covering: Vec<FiscalYear> = open
        .iter()
        .filter(|y| y.start_date.as_str() <= on_date && y.end_date.as_str() >= on_date)
        .cloned()
        .collect();
    if let Some(fy) = pick(&covering) {
        return Ok(fy);
    }
    if let Some(fy) = pick(&open) {
        return Ok(fy);
    }
    pick(&all).ok_or_else(|| "Aucun exercice".into())
}

/// Plancher produit pour l’auto-création d’exercices à l’import (« depuis 2024 »).
pub const IMPORT_FY_FLOOR_YEAR: i32 = 2024;

/// Plage de rattrapage d’imports (exercices civils 2024 → 2027).
pub const CATCHUP_FY_FROM: i32 = IMPORT_FY_FLOOR_YEAR;
pub const CATCHUP_FY_TO: i32 = 2027;

/// Exercice (tout statut) qui couvre intégralement `[start, end]`, s’il existe.
fn fy_fully_covering_range(
    conn: &Connection,
    start: &str,
    end: &str,
) -> DbResult<Option<FiscalYear>> {
    conn.query_row(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year
         WHERE start_date <= ?1 AND end_date >= ?2
         ORDER BY start_date DESC, id DESC LIMIT 1",
        params![start, end],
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
    .optional()
    .map_err(|e| e.into())
}

/// Crée les exercices civils manquants de [`CATCHUP_FY_FROM`]..=[`CATCHUP_FY_TO`]
/// et rouvre ceux qui sont `closed`/`closing`. Idempotent. Sert au rattrapage
/// d’imports de factures (2024-2025 → 2026-2027) sans bump produit.
///
/// Un exercice qui **chevauche seulement** l’année civile (ex. décalé se
/// terminant le 31/03) ne compte pas : on crée quand même l’année civile
/// complète, sinon les pièces après la fin du décalé restent impossibles.
pub fn ensure_catchup_fiscal_years_open(conn: &Connection) -> DbResult<Vec<FiscalYear>> {
    let mut out = Vec::with_capacity((CATCHUP_FY_TO - CATCHUP_FY_FROM + 1) as usize);
    for year in CATCHUP_FY_FROM..=CATCHUP_FY_TO {
        let start = format!("{year}-01-01");
        let end = format!("{year}-12-31");
        let fy = if let Some(existing) = fy_fully_covering_range(conn, &start, &end)? {
            if existing.status == "open" {
                existing
            } else {
                reopen_fiscal_year(conn, existing.id)?
            }
        } else {
            conn.execute(
                "INSERT INTO fiscal_year(label, start_date, end_date, status)
                 VALUES (?1, ?2, ?3, 'open')",
                params![year.to_string(), start, end],
            )?;
            fiscal_year_by_id(conn, conn.last_insert_rowid())?
        };
        out.push(fy);
    }
    Ok(out)
}

fn parse_entry_year(entry_date: &str) -> DbResult<i32> {
    let y = entry_date
        .get(0..4)
        .ok_or("Date d'écriture invalide")?;
    if !y.chars().all(|c| c.is_ascii_digit()) {
        return Err("Date d'écriture invalide".into());
    }
    y.parse::<i32>()
        .map_err(|_| "Année d'écriture invalide".into())
}

/// Exercice ouvert dont la plage couvre `entry_date`, s’il existe.
///
/// Si plusieurs exercices ouverts couvrent la date (ex. décalé + civil), on
/// préfère l’**année civile** de la date d’émission (`YYYY-01-01` → `YYYY-12-31`),
/// jamais un exercice « courant » plus récent qui chevauche seulement.
pub fn open_fy_covering_date(conn: &Connection, entry_date: &str) -> DbResult<Option<FiscalYear>> {
    let year = match parse_entry_year(entry_date) {
        Ok(y) => y,
        Err(_) => {
            return conn
                .query_row(
                    "SELECT id, label, start_date, end_date, status FROM fiscal_year
                     WHERE status = 'open' AND start_date <= ?1 AND end_date >= ?1
                     ORDER BY start_date DESC, id DESC LIMIT 1",
                    params![entry_date],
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
                .optional()
                .map_err(|e| e.into());
        }
    };
    let civil_start = format!("{year}-01-01");
    let civil_end = format!("{year}-12-31");
    conn.query_row(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year
         WHERE status = 'open' AND start_date <= ?1 AND end_date >= ?1
         ORDER BY
           CASE WHEN start_date = ?2 AND end_date = ?3 THEN 0 ELSE 1 END,
           start_date DESC, id DESC
         LIMIT 1",
        params![entry_date, civil_start, civil_end],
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
    .optional()
    .map_err(|e| e.into())
}

fn fy_overlapping_range(
    conn: &Connection,
    start: &str,
    end: &str,
) -> DbResult<Option<FiscalYear>> {
    conn.query_row(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year
         WHERE start_date <= ?2 AND end_date >= ?1
         ORDER BY start_date ASC, id ASC LIMIT 1",
        params![start, end],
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
    .optional()
    .map_err(|e| e.into())
}

/// Rouvre un exercice `closed` / `closing` pour rattrapage d’imports (HITL).
/// Idempotent si déjà `open`. Ne crée pas d’exercice ; les à-nouveaux déjà
/// générés restent en place — à resserrer manuellement après les imports.
pub fn reopen_fiscal_year(conn: &Connection, id: i64) -> DbResult<FiscalYear> {
    let fy = fiscal_year_by_id(conn, id)?;
    if fy.status == "open" {
        return Ok(fy);
    }
    if fy.status != "closed" && fy.status != "closing" {
        return Err(format!("Statut d'exercice inconnu : {}", fy.status).into());
    }
    conn.execute(
        "UPDATE fiscal_year SET status = 'open' WHERE id = ?1 AND status != 'open'",
        params![id],
    )?;
    fiscal_year_by_id(conn, id)
}

/// Crée un exercice civil `YYYY` s’il manque (couverture **intégrale** 01/01→31/12).
/// - Déjà `open` et couverture complète → renvoyé.
/// - Couverture complète `closed`/`closing` → rouvert si `require_open` ; sinon `Ok(None)`.
/// - Simple chevauchement (exercice décalé / partiel) → **ne suffit pas** : on crée
///   l’année civile manquante pour ne pas laisser de trou (ex. pièce au 17/04 alors
///   que le décalé s’arrête au 31/03).
fn ensure_calendar_year_for_import(
    conn: &Connection,
    year: i32,
    require_open: bool,
) -> DbResult<Option<FiscalYear>> {
    let start = format!("{year}-01-01");
    let end = format!("{year}-12-31");
    if let Some(fy) = fy_fully_covering_range(conn, &start, &end)? {
        if fy.status == "open" {
            return Ok(Some(fy));
        }
        if require_open {
            return Ok(Some(reopen_fiscal_year(conn, fy.id)?));
        }
        // Année plancher déjà clôturée : on la laisse, on n’y touche pas.
        return Ok(None);
    }
    conn.execute(
        "INSERT INTO fiscal_year(label, start_date, end_date, status) VALUES (?1, ?2, ?3, 'open')",
        params![year.to_string(), start, end],
    )?;
    Ok(Some(fiscal_year_by_id(conn, conn.last_insert_rowid())?))
}

/// À la confirmation d’import / saisie : garantit un exercice **ouvert** couvrant
/// `entry_date` (= date d’émission / pièce), en créant au besoin les exercices
/// civils manquants depuis [`IMPORT_FY_FLOOR_YEAR`] (2024) jusqu’à l’année de la
/// pièce — **sans** auto-clôture. Un exercice `closed`/`closing` qui couvre la
/// pièce est **rouvert** pour le rattrapage d’imports (refermer ensuite via
/// Clôture). Si la pièce est antérieure à 2024, crée aussi cette année-là.
///
/// Même si un exercice **décalé** ouvert couvre déjà la date, on force la
/// création / ouverture de l’**année civile** de la pièce pour que le
/// rattachement suive la date d’émission (pas l’exercice « courant »).
///
/// Retourne l’id de l’exercice ouvert qui couvre la date (civil préféré).
pub fn ensure_open_fiscal_years_for_import(
    conn: &Connection,
    entry_date: &str,
) -> DbResult<i64> {
    let year = parse_entry_year(entry_date)?;
    let from = if year >= IMPORT_FY_FLOOR_YEAR {
        IMPORT_FY_FLOOR_YEAR
    } else {
        year
    };

    // Rattrapage : rouvre l’exercice clôturé qui couvre déjà la date (si aucun ouvert).
    if open_fy_covering_date(conn, entry_date)?.is_none() {
        if let Some(fy) = fy_overlapping_range(conn, entry_date, entry_date)? {
            if fy.status != "open" {
                reopen_fiscal_year(conn, fy.id)?;
            }
        }
    }

    for y in from..=year {
        // Seule l’année de la pièce doit être ouverte ; les années plancher
        // déjà clôturées ne bloquent pas la création des années manquantes.
        ensure_calendar_year_for_import(conn, y, y == year)?;
    }
    // Toujours forcer le civil de l’année d’émission — même si un décalé
    // chevauchait déjà la date (sinon l’écriture resterait sur le mauvais exercice).
    ensure_calendar_year_for_import(conn, year, true)?;

    match open_fy_covering_date(conn, entry_date)? {
        Some(fy) => Ok(fy.id),
        None => Err(format!(
            "Impossible de créer un exercice ouvert couvrant {entry_date}"
        )
        .into()),
    }
}

/// Réalignement one-shot : écritures (brouillons + postées) dont l’exercice
/// ne couvre pas la date d’émission / pièce, + imports confirmés dont la date
/// d’écriture diverge de la date facture / OCR.
///
/// Règle produit : comptabilisation = date sur la pièce, jamais la date d’import.
/// Retourne le nombre d’écritures mises à jour.
pub fn repair_entries_to_emission_fiscal_year(conn: &Connection) -> DbResult<usize> {
    let mut fixed = 0usize;

    // 1) Imports confirmés : date pièce = facture liée, sinon OCR issueDate.
    let has_imports: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='document_import'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    let has_invoice: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='invoice'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();

    if has_imports {
        let sql = if has_invoice {
            "SELECT di.entry_id,
                    COALESCE(
                      NULLIF(TRIM(i.issue_date), ''),
                      NULLIF(TRIM(json_extract(di.extraction_json, '$.issueDate')), ''),
                      e.entry_date
                    ) AS piece_date
             FROM document_import di
             JOIN entry e ON e.id = di.entry_id
             LEFT JOIN invoice i ON i.id = di.invoice_id
             WHERE di.status = 'confirmed'
               AND di.entry_id IS NOT NULL"
        } else {
            "SELECT di.entry_id,
                    COALESCE(
                      NULLIF(TRIM(json_extract(di.extraction_json, '$.issueDate')), ''),
                      e.entry_date
                    ) AS piece_date
             FROM document_import di
             JOIN entry e ON e.id = di.entry_id
             WHERE di.status = 'confirmed'
               AND di.entry_id IS NOT NULL"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);

        for (entry_id, piece_date) in rows {
            let piece = piece_date.trim();
            if piece.is_empty() {
                continue;
            }
            if chrono::NaiveDate::parse_from_str(piece, "%Y-%m-%d").is_err() {
                continue;
            }
            let (cur_date, cur_fy, status): (String, i64, String) = conn.query_row(
                "SELECT entry_date, fiscal_year_id, status FROM entry WHERE id = ?1",
                params![entry_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let fy_id = match ensure_open_fiscal_years_for_import(conn, piece) {
                Ok(id) => id,
                Err(_) => continue,
            };
            if cur_date == piece && cur_fy == fy_id {
                continue;
            }
            // Exercice clôturé sur l’écriture actuelle : skip (réouverture HITL).
            if assert_entry_fy_writable(conn, entry_id).is_err() {
                continue;
            }
            if status == "posted" {
                conn.execute(
                    "UPDATE entry SET entry_date = ?1, fiscal_year_id = ?2, piece_date = ?1
                     WHERE id = ?3",
                    params![piece, fy_id, entry_id],
                )?;
            } else {
                conn.execute(
                    "UPDATE entry SET entry_date = ?1, fiscal_year_id = ?2 WHERE id = ?3",
                    params![piece, fy_id, entry_id],
                )?;
            }
            // Facture liée : garder issue_date = date pièce.
            if has_invoice {
                conn.execute(
                    "UPDATE invoice SET issue_date = ?1, updated_at = ?2
                     WHERE entry_id = ?3 AND (issue_date IS NULL OR TRIM(issue_date) != ?1)",
                    params![piece, chrono::Utc::now().to_rfc3339(), entry_id],
                )?;
            }
            fixed += 1;
        }
    }

    // 2) Écritures dont l’exercice attaché ne couvre pas entry_date,
    //    + brouillons / imports encore sur un exercice chevauchant non civil.
    let sql = if has_imports {
        "SELECT e.id, e.entry_date
         FROM entry e
         JOIN fiscal_year fy ON fy.id = e.fiscal_year_id
         WHERE e.entry_date < fy.start_date
            OR e.entry_date > fy.end_date
            OR e.status = 'draft'
            OR EXISTS (
                 SELECT 1 FROM document_import di
                 WHERE di.entry_id = e.id AND di.status = 'confirmed'
               )"
    } else {
        "SELECT e.id, e.entry_date
         FROM entry e
         JOIN fiscal_year fy ON fy.id = e.fiscal_year_id
         WHERE e.entry_date < fy.start_date
            OR e.entry_date > fy.end_date
            OR e.status = 'draft'"
    };
    let mut stmt = conn.prepare(sql)?;
    let candidates: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    for (entry_id, entry_date) in candidates {
        if assert_entry_fy_writable(conn, entry_id).is_err() {
            continue;
        }
        let fy_id = match ensure_open_fiscal_years_for_import(conn, &entry_date) {
            Ok(id) => id,
            Err(_) => continue,
        };
        let cur_fy: i64 = conn.query_row(
            "SELECT fiscal_year_id FROM entry WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?;
        if cur_fy == fy_id {
            continue;
        }
        conn.execute(
            "UPDATE entry SET fiscal_year_id = ?1 WHERE id = ?2",
            params![fy_id, entry_id],
        )?;
        fixed += 1;
    }

    Ok(fixed)
}

pub fn fiscal_year_by_id(conn: &Connection, id: i64) -> DbResult<FiscalYear> {
    conn.query_row(
        "SELECT id, label, start_date, end_date, status FROM fiscal_year WHERE id = ?1",
        params![id],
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
    .map_err(|e| e.into())
}

/// Refuse toute mutation si l'exercice de l'écriture est `closed`.
pub fn assert_entry_fy_writable(conn: &Connection, entry_id: i64) -> DbResult<()> {
    let status: String = conn.query_row(
        "SELECT fy.status FROM entry e JOIN fiscal_year fy ON fy.id = e.fiscal_year_id WHERE e.id = ?1",
        params![entry_id],
        |r| r.get(0),
    )?;
    if status == "closed" {
        return Err("Exercice clôturé — écriture en lecture seule".into());
    }
    Ok(())
}

pub fn assert_has_open_fy(conn: &Connection) -> DbResult<()> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM fiscal_year WHERE status = 'open'",
        [],
        |r| r.get(0),
    )?;
    if n == 0 {
        return Err("Aucun exercice ouvert — clôture en cours ou workspace verrouillé".into());
    }
    Ok(())
}

fn year_filter(fy: &FiscalYear) -> LedgerFilter {
    statements::year_filter(&fy.start_date, &fy.end_date)
}

pub fn closing_checklist(conn: &Connection) -> DbResult<ClosingChecklist> {
    let fy = current_fiscal_year(conn)?;
    let filter = year_filter(&fy);
    let mut items = Vec::new();

    // 1. Balance équilibrée
    let bal = balance_report(conn, &filter)?;
    items.push(ChecklistItem {
        code: "BALANCE".into(),
        label: "Balance générale équilibrée (écart = 0)".into(),
        ok: bal.ecart_cents == 0,
        detail: Some(format!("écart {}", crate::db::tax::format_cents_csv(bal.ecart_cents))),
    });

    // 2. Aucun brouillon sur l'exercice
    let drafts: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry WHERE fiscal_year_id = ?1 AND status = 'draft'",
        params![fy.id],
        |r| r.get(0),
    )?;
    items.push(ChecklistItem {
        code: "DRAFTS".into(),
        label: "Aucun brouillon restant sur l'exercice".into(),
        ok: drafts == 0,
        detail: Some(format!("{drafts} brouillon(s)")),
    });

    // 3. Bilan cohérent
    let sheet = statements::build_balance_sheet(conn, &filter)?;
    items.push(ChecklistItem {
        code: "BILAN".into(),
        label: "Bilan équilibré (actif = passif)".into(),
        ok: sheet.ecart_cents == 0,
        detail: Some(format!(
            "actif {} / passif {} / résultat {}",
            crate::db::tax::format_cents_csv(sheet.total_actif_cents),
            crate::db::tax::format_cents_csv(sheet.total_passif_cents),
            crate::db::tax::format_cents_csv(sheet.resultat_cents),
        )),
    });

    // 4. Dotations immos pour le label d'exercice (si registre non vide)
    let assets = assets::list_assets(conn)?;
    let active_assets: Vec<_> = assets.into_iter().filter(|a| a.active).collect();
    if active_assets.is_empty() {
        items.push(ChecklistItem {
            code: "IMMO".into(),
            label: "Dotations immobilisations (aucun bien actif)".into(),
            ok: true,
            detail: Some("N/A".into()),
        });
    } else {
        let runs = assets::list_depreciation_runs(conn, None)?;
        let missing: Vec<String> = active_assets
            .iter()
            .filter(|a| {
                !runs
                    .iter()
                    .any(|r| r.asset_id == a.id && r.period_label == fy.label)
            })
            .map(|a| a.code.clone())
            .collect();
        items.push(ChecklistItem {
            code: "IMMO".into(),
            label: format!("Dotations amortissement générées pour {}", fy.label),
            ok: missing.is_empty(),
            detail: if missing.is_empty() {
                Some("OK".into())
            } else {
                Some(format!("Manquant: {}", missing.join(", ")))
            },
        });
    }

    // 5. Au moins une écriture posted
    let posted: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry WHERE fiscal_year_id = ?1 AND status = 'posted'",
        params![fy.id],
        |r| r.get(0),
    )?;
    items.push(ChecklistItem {
        code: "POSTED".into(),
        label: "Écritures validées présentes".into(),
        ok: posted > 0,
        detail: Some(format!("{posted} écriture(s)")),
    });

    // 6. Statut encore ouvert
    items.push(ChecklistItem {
        code: "OPEN".into(),
        label: "Exercice encore ouvert (prêt à clôturer)".into(),
        ok: fy.status == "open",
        detail: Some(fy.status.clone()),
    });

    let all_ok = items.iter().all(|i| i.ok);
    Ok(ClosingChecklist {
        fiscal_year: fy,
        items,
        all_ok,
        resultat_cents: sheet.resultat_cents,
    })
}

fn next_year_dates(end_date: &str) -> DbResult<(String, String, String)> {
    // end_date = YYYY-MM-DD → next start = day after, label = year+1 if civil
    let parts: Vec<&str> = end_date.split('-').collect();
    if parts.len() != 3 {
        return Err("Date de fin d'exercice invalide".into());
    }
    let y: i32 = parts[0].parse().map_err(|_| "Année invalide")?;
    let m: u32 = parts[1].parse().map_err(|_| "Mois invalide")?;
    let d: u32 = parts[2].parse().map_err(|_| "Jour invalide")?;
    let date = chrono::NaiveDate::from_ymd_opt(y, m, d).ok_or("Date invalide")?;
    let next_start = date
        .succ_opt()
        .ok_or("Impossible de calculer le jour suivant")?;
    let next_end = chrono::NaiveDate::from_ymd_opt(next_start.year() + 1, m, d)
        .or_else(|| chrono::NaiveDate::from_ymd_opt(next_start.year() + 1, m, d.saturating_sub(1)))
        .ok_or("Impossible de calculer la fin N+1")?;
    // Prefer same month-day end; for 12-31 → next 12-31
    let next_end = if m == 12 && d == 31 {
        chrono::NaiveDate::from_ymd_opt(next_start.year(), 12, 31).unwrap()
    } else {
        next_end
    };
    let label = next_start.year().to_string();
    Ok((
        label,
        next_start.format("%Y-%m-%d").to_string(),
        next_end.format("%Y-%m-%d").to_string(),
    ))
}

/// Construit les lignes d'à-nouveaux (classes 1–5 + résultat → 120).
pub fn build_an_lines(conn: &Connection, fy: &FiscalYear) -> DbResult<Vec<EntryLineInput>> {
    let filter = year_filter(fy);
    let bal = balance_report(conn, &filter)?;
    let income = statements::build_income_statement(conn, &filter)?;
    let mut lines = Vec::new();

    for row in &bal.rows {
        let class = row.class;
        if !(1..=5).contains(&class) {
            continue;
        }
        let net = row.solde_debit_cents - row.solde_credit_cents;
        if net == 0 {
            continue;
        }
        if net > 0 {
            lines.push(EntryLineInput {
                account_number: row.account_number.clone(),
                label: Some(format!("AN {}", row.account_label)),
                debit_cents: net,
                credit_cents: 0,
                vat_code: None,
                third_party_id: None,
                comp_aux_type: None,
                comp_aux_num: None,
            });
        } else {
            lines.push(EntryLineInput {
                account_number: row.account_number.clone(),
                label: Some(format!("AN {}", row.account_label)),
                debit_cents: 0,
                credit_cents: -net,
                vat_code: None,
                third_party_id: None,
                comp_aux_type: None,
                comp_aux_num: None,
            });
        }
    }

    // Résultat → 120 (bénéfice au crédit) ou 129 si perte — on utilise 120 avec sens
    if income.resultat_cents > 0 {
        lines.push(EntryLineInput {
            account_number: "120".into(),
            label: Some(format!("Résultat reporté exercice {}", fy.label)),
            debit_cents: 0,
            credit_cents: income.resultat_cents,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        });
    } else if income.resultat_cents < 0 {
        lines.push(EntryLineInput {
            account_number: "120".into(),
            label: Some(format!("Perte reportée exercice {}", fy.label)),
            debit_cents: -income.resultat_cents,
            credit_cents: 0,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        });
    }

    let d: i64 = lines.iter().map(|l| l.debit_cents).sum();
    let c: i64 = lines.iter().map(|l| l.credit_cents).sum();
    if d != c {
        return Err(format!("AN déséquilibré : débit {d} ≠ crédit {c}").into());
    }
    if lines.len() < 2 {
        return Err("AN : pas assez de soldes à reporter".into());
    }
    Ok(lines)
}

/// Clôture l'exercice courant : checklist → AN N+1 → verrouillage `closed`.
pub fn close_fiscal_year(conn: &Connection) -> DbResult<CloseYearResult> {
    let checklist = closing_checklist(conn)?;
    if !checklist.all_ok {
        let fails: Vec<_> = checklist
            .items
            .iter()
            .filter(|i| !i.ok)
            .map(|i| i.code.clone())
            .collect();
        return Err(format!("Checklist incomplète : {}", fails.join(", ")).into());
    }
    let fy = checklist.fiscal_year.clone();
    if fy.status != "open" {
        return Err("Exercice déjà clôturé ou en cours de clôture".into());
    }

    conn.execute(
        "UPDATE fiscal_year SET status = 'closing' WHERE id = ?1",
        params![fy.id],
    )?;

    let (next_label, next_start, next_end) = next_year_dates(&fy.end_date)?;
    conn.execute(
        "INSERT INTO fiscal_year(label, start_date, end_date, status) VALUES (?1, ?2, ?3, 'open')",
        params![next_label, next_start, next_end],
    )?;
    let next_fy_id = conn.last_insert_rowid();

    let an_lines = build_an_lines(conn, &fy)?;
    let draft = ledger::create_draft(
        conn,
        &CreateEntryInput {
            journal_code: "AN".into(),
            entry_date: next_start.clone(),
            piece_ref: format!("AN-{}", next_label),
            label: format!("À-nouveaux exercice {}", next_label),
            lines: an_lines,
        },
    )?;
    let an_entry = ledger::post_entry(conn, draft.id)?;

    conn.execute(
        "UPDATE fiscal_year SET status = 'closed' WHERE id = ?1",
        params![fy.id],
    )?;

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO closing_event(fiscal_year_id, closed_at, an_entry_id, next_fiscal_year_id, notes)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            fy.id,
            now,
            an_entry.id,
            next_fy_id,
            format!("Clôture {} → ouverture {}", fy.label, next_label)
        ],
    )?;

    let next = fiscal_year_by_id(conn, next_fy_id)?;
    Ok(CloseYearResult {
        closed_year: fiscal_year_by_id(conn, fy.id)?,
        next_year: next,
        an_entry_id: an_entry.id,
        an_ecriture_num: an_entry.ecriture_num.clone(),
        resultat_cents: checklist.resultat_cents,
    })
}

// ——— FEC brouillon ———

fn fec_amount(cents: i64) -> String {
    crate::db::tax::format_cents_csv(cents)
}

fn fec_date(iso: &str) -> String {
    // YYYY-MM-DD → YYYYMMDD
    iso.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Export FEC brouillon (TSV, séparateur tabulation) — non certifié DGFiP.
pub fn export_fec_draft(conn: &Connection, filter: &LedgerFilter) -> DbResult<String> {
    let movements = super::reporting::ledger_movements(conn, filter)?;
    // Enrich with aux lib / journal lib / piece_date / validation_date from DB
    let mut out = String::new();
    out.push_str(
        "JournalCode\tJournalLib\tEcritureNum\tEcritureDate\tCompteNum\tCompteLib\tCompAuxNum\tCompAuxLib\tPieceRef\tPieceDate\tEcritureLib\tDebit\tCredit\tEcritureLet\tDateLet\tValidDate\tMontantdevise\tIdevise\n",
    );

    let mut stmt = conn.prepare(
        "SELECT e.id, j.code, j.label, e.ecriture_num, e.entry_date, a.number, a.label,
                COALESCE(el.comp_aux_num, ''), COALESCE(tp.name, ''),
                e.piece_ref, COALESCE(e.piece_date, e.entry_date),
                COALESCE(el.label, e.label), el.debit_cents, el.credit_cents,
                COALESCE(e.ecriture_lettre, ''), COALESCE(e.ecriture_date_lettre, ''),
                COALESCE(e.validation_date, '')
         FROM entry_line el
         JOIN entry e ON e.id = el.entry_id
         JOIN journal j ON j.id = e.journal_id
         JOIN account a ON a.id = el.account_id
         LEFT JOIN third_party tp ON tp.id = el.third_party_id
         WHERE e.status = 'posted'
           AND e.entry_date >= ?1 AND e.entry_date <= ?2
         ORDER BY e.entry_date, e.id, el.line_no",
    )?;
    let from = filter.from_date.as_deref().unwrap_or("0000-01-01");
    let to = filter.to_date.as_deref().unwrap_or("9999-12-31");
    let rows = stmt.query_map(params![from, to], |r| {
        Ok((
            r.get::<_, String>(1)?,  // journal code
            r.get::<_, String>(2)?,  // journal lib
            r.get::<_, Option<String>>(3)?,
            r.get::<_, String>(4)?,  // date
            r.get::<_, String>(5)?,  // compte
            r.get::<_, String>(6)?,  // compte lib
            r.get::<_, String>(7)?,  // aux num
            r.get::<_, String>(8)?,  // aux lib
            r.get::<_, String>(9)?,  // piece
            r.get::<_, String>(10)?, // piece date
            r.get::<_, String>(11)?, // lib
            r.get::<_, i64>(12)?,
            r.get::<_, i64>(13)?,
            r.get::<_, String>(14)?,
            r.get::<_, String>(15)?,
            r.get::<_, String>(16)?,
        ))
    })?;

    let mut n = 0usize;
    for row in rows.flatten() {
        let (
            jcode,
            jlib,
            enum_,
            edate,
            cnum,
            clib,
            auxn,
            auxl,
            pref,
            pdate,
            elib,
            debit,
            credit,
            elet,
            dlet,
            vdate,
        ) = row;
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t\t\n",
            jcode,
            jlib.replace('\t', " "),
            enum_.unwrap_or_default(),
            fec_date(&edate),
            cnum,
            clib.replace('\t', " "),
            auxn,
            auxl.replace('\t', " "),
            pref.replace('\t', " "),
            fec_date(&pdate),
            elib.replace('\t', " "),
            fec_amount(debit),
            fec_amount(credit),
            elet,
            if dlet.is_empty() {
                String::new()
            } else {
                fec_date(&dlet)
            },
            if vdate.is_empty() {
                String::new()
            } else {
                fec_date(&vdate)
            },
        ));
        n += 1;
    }
    let _ = (movements.len(), n);
    Ok(out)
}

// ——— Pack publication ZIP ———

fn zip_add_bytes(zip: &mut ZipWriter<BufWriter<File>>, name: &str, data: &[u8]) -> DbResult<()> {
    zip.start_file(name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated))
        .map_err(|e| format!("ZIP start {name}: {e}"))?;
    zip.write_all(data)
        .map_err(|e| format!("ZIP write {name}: {e}"))?;
    Ok(())
}

pub fn build_publication_pack(conn: &Connection, fy: &FiscalYear) -> DbResult<PublicationPackMeta> {
    let filter = year_filter(fy);
    let pack = statements::build_annual_pack(conn, &filter)?;
    let bal = balance_report(conn, &filter)?;
    Ok(PublicationPackMeta {
        organization_name: pack.organization_name.clone(),
        siren: pack.siren.clone(),
        fiscal_year_label: fy.label.clone(),
        from_date: fy.start_date.clone(),
        to_date: fy.end_date.clone(),
        fy_status: fy.status.clone(),
        resultat_cents: pack.compte_resultat.resultat_cents,
        total_actif_cents: pack.bilan.total_actif_cents,
        total_passif_cents: pack.bilan.total_passif_cents,
        balance_ecart_cents: bal.ecart_cents,
        generated_at: Utc::now().to_rfc3339(),
        disclaimer: "Pack d'aide au dépôt manuel greffe — non certifié. FEC brouillon non certifié DGFiP.".into(),
    })
}

pub fn export_publication_zip(conn: &Connection, fy: &FiscalYear, zip_path: &Path) -> DbResult<PublicationPackMeta> {
    let filter = year_filter(fy);
    let annual = statements::build_annual_pack(conn, &filter)?;
    let meta = build_publication_pack(conn, fy)?;
    let bal = balance_report(conn, &filter)?;
    let fec = export_fec_draft(conn, &filter)?;

    if let Some(parent) = zip_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(zip_path)?;
    let mut zip = ZipWriter::new(BufWriter::new(file));

    let meta_json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    zip_add_bytes(&mut zip, "meta.json", meta_json.as_bytes())?;
    zip_add_bytes(
        &mut zip,
        "bilan.csv",
        statements::export_bilan_csv(&annual.bilan).as_bytes(),
    )?;
    zip_add_bytes(
        &mut zip,
        "compte-resultat.csv",
        statements::export_cr_csv(&annual.compte_resultat).as_bytes(),
    )?;
    zip_add_bytes(
        &mut zip,
        "annexe.csv",
        statements::export_annexe_csv(&annual.annexe).as_bytes(),
    )?;
    zip_add_bytes(
        &mut zip,
        "balance.csv",
        super::reporting::export_balance_csv(&bal).as_bytes(),
    )?;
    zip_add_bytes(&mut zip, "fec-brouillon.txt", fec.as_bytes())?;

    // PDF to temp then into zip
    let tmp_pdf = zip_path.with_extension("tmp.pdf");
    statements::export_annual_pdf(&tmp_pdf, &annual)?;
    let pdf_bytes = std::fs::read(&tmp_pdf)?;
    zip_add_bytes(&mut zip, "comptes-annuels.pdf", &pdf_bytes)?;
    let _ = std::fs::remove_file(&tmp_pdf);

    let readme = format!(
        "SasCompta — Pack comptes annuels {}\nSociété: {} (SIREN {})\nExercice: {} → {}\n\nContenu:\n- comptes-annuels.pdf\n- bilan.csv / compte-resultat.csv / annexe.csv / balance.csv\n- meta.json\n- fec-brouillon.txt (BROUILLON — non certifié DGFiP)\n\nDéposer manuellement auprès du greffe. Outil d'aide uniquement.\n",
        fy.label, meta.organization_name, meta.siren, fy.start_date, fy.end_date
    );
    zip_add_bytes(&mut zip, "README.txt", readme.as_bytes())?;

    zip.finish()
        .map_err(|e| format!("ZIP finish: {e}"))?;

    // Trace path on last closing event if any
    let _ = conn.execute(
        "UPDATE closing_event SET pack_path = ?1 WHERE id = (
            SELECT id FROM closing_event ORDER BY id DESC LIMIT 1
         )",
        params![zip_path.display().to_string()],
    );

    Ok(meta)
}

pub fn write_fec_file(conn: &Connection, filter: &LedgerFilter, path: &Path) -> DbResult<()> {
    let fec = export_fec_draft(conn, filter)?;
    write_text_file(path, &fec)
}

pub fn last_closing_event(conn: &Connection) -> DbResult<Option<ClosingEventInfo>> {
    let row = conn
        .query_row(
            "SELECT id, fiscal_year_id, closed_at, an_entry_id, next_fiscal_year_id, pack_path, notes
             FROM closing_event ORDER BY id DESC LIMIT 1",
            [],
            |r| {
                Ok(ClosingEventInfo {
                    id: r.get(0)?,
                    fiscal_year_id: r.get(1)?,
                    closed_at: r.get(2)?,
                    an_entry_id: r.get(3)?,
                    next_fiscal_year_id: r.get(4)?,
                    pack_path: r.get(5)?,
                    notes: r.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_demo_workspace, open_connection};
    use tempfile::tempdir;

    #[test]
    fn checklist_ok_on_demo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("j7.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let cl = closing_checklist(&conn).unwrap();
        assert!(cl.all_ok, "{:?}", cl.items);
        assert_eq!(cl.resultat_cents, 567_500);
    }

    #[test]
    fn close_locks_and_creates_an() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("j7c.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let res = close_fiscal_year(&conn).unwrap();
        assert_eq!(res.closed_year.status, "closed");
        assert_eq!(res.next_year.status, "open");
        assert_eq!(res.next_year.label, "2027");
        assert!(res.an_ecriture_num.is_some());

        // Lecture seule sur N
        let old_id: i64 = conn
            .query_row(
                "SELECT id FROM entry WHERE fiscal_year_id = ?1 AND status = 'posted' LIMIT 1",
                params![res.closed_year.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(assert_entry_fy_writable(&conn, old_id).is_err());
        assert!(ledger::reverse_entry(&conn, old_id).is_err());

        // AN équilibré sur 2027
        let an = ledger::get_entry(&conn, res.an_entry_id).unwrap();
        assert_eq!(an.journal_code, "AN");
        let d: i64 = an.lines.iter().map(|l| l.debit_cents).sum();
        let c: i64 = an.lines.iter().map(|l| l.credit_cents).sum();
        assert_eq!(d, c);
    }

    #[test]
    fn fec_and_zip_pack() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("j7p.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let fy = current_fiscal_year(&conn).unwrap();
        let filter = year_filter(&fy);

        let fec = export_fec_draft(&conn, &filter).unwrap();
        assert!(fec.contains("JournalCode"));
        assert!(fec.contains("AN\t"));
        assert!(fec.contains("512"));

        let zip_path = dir.path().join("pack-2026.zip");
        let meta = export_publication_zip(&conn, &fy, &zip_path).unwrap();
        assert!(zip_path.exists());
        assert!(zip_path.metadata().unwrap().len() > 100);
        assert_eq!(meta.resultat_cents, 567_500);
        assert_eq!(meta.siren, "123456782");
    }

    #[test]
    fn import_ensure_creates_open_years_from_2024_without_closing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-import.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let before = current_fiscal_year(&conn).unwrap();
        assert_eq!(before.label, "2026");
        assert_eq!(before.status, "open");

        // 2025 → crée 2024 + 2025 ouverts ; 2026 reste l’exercice « courant ».
        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2025-06-15").unwrap();
        let fy2025 = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy2025.label, "2025");
        assert_eq!(fy2025.status, "open");
        assert_eq!(fy2025.start_date, "2025-01-01");
        assert_eq!(fy2025.end_date, "2025-12-31");

        let fy2024 = open_fy_covering_date(&conn, "2024-01-01")
            .unwrap()
            .expect("2024 créé");
        assert_eq!(fy2024.label, "2024");
        assert_eq!(fy2024.status, "open");

        let cur = current_fiscal_year(&conn).unwrap();
        assert_eq!(cur.label, "2026");
        assert_eq!(cur.status, "open");

        // Idempotent : pas de doublon.
        let again = ensure_open_fiscal_years_for_import(&conn, "2025-06-15").unwrap();
        assert_eq!(again, fy_id);
        let n2025: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fiscal_year WHERE label = '2025'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n2025, 1);

        // Aucune clôture automatique.
        let closed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fiscal_year WHERE status != 'open'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(closed, 0);
    }

    #[test]
    fn import_ensure_pre_2024_creates_document_year_only() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-pre.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2023-03-01").unwrap();
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.label, "2023");
        assert_eq!(fy.status, "open");

        let n2024: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fiscal_year WHERE label = '2024'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n2024, 0, "ne pas inventer 2024 pour une pièce 2023");
    }

    #[test]
    fn import_ensure_reopens_closed_overlapping_year() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-closed.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        conn.execute(
            "INSERT INTO fiscal_year(label, start_date, end_date, status)
             VALUES ('2024', '2024-01-01', '2024-12-31', 'closed')",
            [],
        )
        .unwrap();
        let closed_id: i64 = conn
            .query_row(
                "SELECT id FROM fiscal_year WHERE label = '2024'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2024-05-01").unwrap();
        assert_eq!(fy_id, closed_id);
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.status, "open");
        assert_eq!(fy.label, "2024");
    }

    #[test]
    fn import_ensure_reopens_closed_current_year_2026() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-2026-closed.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let cur = current_fiscal_year(&conn).unwrap();
        assert_eq!(cur.label, "2026");
        conn.execute(
            "UPDATE fiscal_year SET status = 'closed' WHERE id = ?1",
            params![cur.id],
        )
        .unwrap();

        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2026-03-15").unwrap();
        assert_eq!(fy_id, cur.id);
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.status, "open");
        assert_eq!(fy.label, "2026");
    }

    #[test]
    fn ensure_catchup_creates_and_opens_2024_to_2027() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-catchup.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // 2026 seul au départ ; 2025 clos artificiellement.
        conn.execute(
            "INSERT INTO fiscal_year(label, start_date, end_date, status)
             VALUES ('2025', '2025-01-01', '2025-12-31', 'closed')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE fiscal_year SET status = 'closed' WHERE label = '2026'",
            [],
        )
        .unwrap();

        let years = ensure_catchup_fiscal_years_open(&conn).unwrap();
        assert_eq!(years.len(), 4);
        for (i, y) in (CATCHUP_FY_FROM..=CATCHUP_FY_TO).enumerate() {
            assert_eq!(years[i].label, y.to_string());
            assert_eq!(years[i].status, "open");
            assert_eq!(years[i].start_date, format!("{y}-01-01"));
            assert_eq!(years[i].end_date, format!("{y}-12-31"));
        }

        // Idempotent
        let again = ensure_catchup_fiscal_years_open(&conn).unwrap();
        assert_eq!(again.len(), 4);
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fiscal_year WHERE label IN ('2024','2025','2026','2027')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 4);

        // 2026 factureable après catch-up
        let fy2026 = ensure_open_fiscal_years_for_import(&conn, "2026-06-01").unwrap();
        assert_eq!(fiscal_year_by_id(&conn, fy2026).unwrap().status, "open");
    }

    /// P0 live : pièce 2026-04-17 alors qu’un exercice décalé ouvert se termine
    /// au 31/03/2026 — le catch-up 2024→2027 doit créer le civil 2026 complet,
    /// et ensure_open doit couvrir la date (pas « Impossible de créer… »).
    #[test]
    fn import_2026_04_17_after_catchup_despite_offset_fy_ending_march() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-offset-apr17.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // Transforme le civil démo 2026 en exercice décalé ouvert qui chevauche
        // 2026 mais s’arrête avant le 17/04 (cas live après #165 / catch-up naïf).
        let cur = current_fiscal_year(&conn).unwrap();
        assert_eq!(cur.label, "2026");
        conn.execute(
            "UPDATE fiscal_year SET start_date = '2025-04-01', end_date = '2026-03-31'
             WHERE id = ?1",
            params![cur.id],
        )
        .unwrap();

        assert!(
            open_fy_covering_date(&conn, "2026-04-17")
                .unwrap()
                .is_none(),
            "précondition : le décalé ne couvre pas le 17/04"
        );

        let years = ensure_catchup_fiscal_years_open(&conn).unwrap();
        assert_eq!(years.len(), 4);
        let civil_2026 = years
            .iter()
            .find(|y| y.start_date == "2026-01-01" && y.end_date == "2026-12-31")
            .expect("catch-up doit créer le civil 2026 malgré le décalé");
        assert_eq!(civil_2026.status, "open");
        assert_ne!(civil_2026.id, cur.id, "civil 2026 ≠ décalé existant");

        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2026-04-17").unwrap();
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.status, "open");
        assert!(fy.start_date.as_str() <= "2026-04-17");
        assert!(fy.end_date.as_str() >= "2026-04-17");
        assert_eq!(fy.start_date, "2026-01-01");
        assert_eq!(fy.end_date, "2026-12-31");
    }

    #[test]
    fn import_2026_04_17_on_open_civil_current_year() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-civil-apr17.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let cur = current_fiscal_year(&conn).unwrap();
        assert_eq!(cur.label, "2026");
        assert_eq!(cur.status, "open");

        let _ = ensure_catchup_fiscal_years_open(&conn).unwrap();
        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2026-04-17").unwrap();
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.status, "open");
        assert!(fy.start_date.as_str() <= "2026-04-17");
        assert!(fy.end_date.as_str() >= "2026-04-17");
    }

    /// Date d’émission dans le chevauchement décalé+civil → rattache au civil
    /// de l’année d’émission (pas au décalé « courant »).
    #[test]
    fn emission_date_prefers_civil_year_over_offset_overlap() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-emission-civil.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let cur = current_fiscal_year(&conn).unwrap();
        conn.execute(
            "UPDATE fiscal_year SET start_date = '2025-04-01', end_date = '2026-03-31',
             label = '2025-2026'
             WHERE id = ?1",
            params![cur.id],
        )
        .unwrap();

        // Ensure crée le civil 2026 et le préfère pour une pièce du 15/02/2026.
        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2026-02-15").unwrap();
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.start_date, "2026-01-01");
        assert_eq!(fy.end_date, "2026-12-31");
        assert_ne!(fy.id, cur.id);

        let picked = open_fy_covering_date(&conn, "2026-02-15").unwrap().unwrap();
        assert_eq!(picked.id, fy.id);
    }

    #[test]
    fn repair_reattaches_draft_from_offset_to_civil_emission_year() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-repair-draft.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let cur = current_fiscal_year(&conn).unwrap();
        conn.execute(
            "UPDATE fiscal_year SET start_date = '2025-04-01', end_date = '2026-03-31'
             WHERE id = ?1",
            params![cur.id],
        )
        .unwrap();

        // Brouillon mal classé : date émission 2026-02-10 mais FY = décalé.
        let journal_id: i64 = conn
            .query_row(
                "SELECT id FROM journal WHERE code = 'OD'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO entry(journal_id, entry_date, piece_ref, label, status, fiscal_year_id, created_at)
             VALUES (?1, '2026-02-10', 'IMP-BAD', 'Brouillon mal classé', 'draft', ?2, '2026-12-08T10:00:00Z')",
            params![journal_id, cur.id],
        )
        .unwrap();
        let entry_id = conn.last_insert_rowid();

        let n = repair_entries_to_emission_fiscal_year(&conn).unwrap();
        assert!(n >= 1);

        let (date, fy_id): (String, i64) = conn
            .query_row(
                "SELECT entry_date, fiscal_year_id FROM entry WHERE id = ?1",
                params![entry_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(date, "2026-02-10");
        let fy = fiscal_year_by_id(&conn, fy_id).unwrap();
        assert_eq!(fy.start_date, "2026-01-01");
        assert_eq!(fy.end_date, "2026-12-31");
    }

    #[test]
    fn reopen_fiscal_year_allows_import_on_prior_period() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-reopen-hitl.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        conn.execute(
            "INSERT INTO fiscal_year(label, start_date, end_date, status)
             VALUES ('2024', '2024-01-01', '2024-12-31', 'closed')",
            [],
        )
        .unwrap();
        let closed_id: i64 = conn
            .query_row(
                "SELECT id FROM fiscal_year WHERE label = '2024'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        // Import rouvre maintenant automatiquement ; HITL reste disponible.
        let fy_id = ensure_open_fiscal_years_for_import(&conn, "2024-05-01").unwrap();
        assert_eq!(fy_id, closed_id);
        assert_eq!(fiscal_year_by_id(&conn, closed_id).unwrap().status, "open");

        let again = reopen_fiscal_year(&conn, closed_id).unwrap();
        assert_eq!(again.status, "open");

        // L’exercice courant (2026) reste ouvert et le plus récent.
        let cur = current_fiscal_year(&conn).unwrap();
        assert_eq!(cur.label, "2026");
        assert_eq!(cur.status, "open");
    }

    #[test]
    fn reopen_unlocks_entry_mutations() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-reopen-unlock.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let res = close_fiscal_year(&conn).unwrap();
        assert_eq!(res.closed_year.status, "closed");
        let old_id: i64 = conn
            .query_row(
                "SELECT id FROM entry WHERE fiscal_year_id = ?1 AND status = 'posted' LIMIT 1",
                params![res.closed_year.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(assert_entry_fy_writable(&conn, old_id).is_err());

        let opened = reopen_fiscal_year(&conn, res.closed_year.id).unwrap();
        assert_eq!(opened.status, "open");
        assert!(assert_entry_fy_writable(&conn, old_id).is_ok());
    }

    #[test]
    fn reopen_all_fiscal_years_opens_closed() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-reopen-all.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        conn.execute(
            "INSERT INTO fiscal_year(label, start_date, end_date, status)
             VALUES ('2025', '2025-01-01', '2025-12-31', 'closed')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE fiscal_year SET status = 'closing' WHERE label = '2026'",
            [],
        )
        .unwrap();

        let n = reopen_all_fiscal_years(&conn).unwrap();
        assert!(n >= 2);
        let closed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fiscal_year WHERE status != 'open'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(closed, 0);
    }

    /// SC-215 : catch-up civil 2027 (01/01–31/12) ne doit pas masquer l’exercice
    /// décalé fin 31/05 déjà configuré dans Ma SAS / workspace.
    #[test]
    fn current_fy_prefers_may_end_offset_over_catchup_civil() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-may-end-current.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let cur = current_fiscal_year(&conn).unwrap();
        // Société : exercice « 2027 » se terminant au 31/05/2027 (déjà indiqué).
        conn.execute(
            "UPDATE fiscal_year SET label = '2027', start_date = '2026-06-01', end_date = '2027-05-31'
             WHERE id = ?1",
            params![cur.id],
        )
        .unwrap();
        let offset_id = cur.id;

        let years = ensure_catchup_fiscal_years_open(&conn).unwrap();
        assert!(
            years
                .iter()
                .any(|y| y.start_date == "2027-01-01" && y.end_date == "2027-12-31"),
            "précondition : civil 2027 créé par catch-up"
        );

        // Ancien bug : ORDER BY start_date DESC → civil 2027 (01/01).
        let shown = current_fiscal_year_on(&conn, "2026-12-09").unwrap();
        assert_eq!(shown.id, offset_id);
        assert_eq!(shown.start_date, "2026-06-01");
        assert_eq!(shown.end_date, "2027-05-31");
        assert_eq!(shown.label, "2027");

        // Les bornes décalées restent intactes (pas de rewrite).
        let stored = fiscal_year_by_id(&conn, offset_id).unwrap();
        assert_eq!(stored.start_date, "2026-06-01");
        assert_eq!(stored.end_date, "2027-05-31");

        // Import continue de préférer le civil pour la date pièce.
        let attach = open_fy_covering_date(&conn, "2027-02-15").unwrap().unwrap();
        assert_eq!(attach.start_date, "2027-01-01");
        assert_eq!(attach.end_date, "2027-12-31");
    }

    #[test]
    fn current_fy_after_catchup_stays_on_covering_civil_not_future() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-catchup-current-not-future.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        ensure_catchup_fiscal_years_open(&conn).unwrap();
        let shown = current_fiscal_year_on(&conn, "2026-12-09").unwrap();
        assert_eq!(shown.start_date, "2026-01-01");
        assert_eq!(shown.end_date, "2026-12-31");
        assert_ne!(shown.start_date, "2027-01-01");
    }
}
