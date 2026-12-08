//! Module commercial — devis, factures (schéma), PDF, hooks d'écriture VTE.

use super::ledger;
use super::DbResult;
use crate::models::*;
use chrono::{Datelike, Duration, NaiveDate, Utc};
use printpdf::path::PaintMode;
use printpdf::*;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs::File;
use std::io::{BufWriter, Cursor};
use std::path::Path;

/// Logo 3PSI embarqué (PNG RGBA) — rendu PDF offline (Tauri desktop).
/// L’alpha est aplati sur blanc avant embedding : printpdf 0.7 sérialise un SoftMask
/// inline invalide pour Adobe Reader (« erreur 135 » / page blanche).
const COMMERCIAL_LOGO_PNG: &[u8] = include_bytes!("../../../src/assets/brand/3psi-logo.png");
/// Largeur/hauteur logo sur A4 — calé sur la référence 3PSI (~94,5 pt ≈ 33,34 mm).
const COMMERCIAL_LOGO_MM: f32 = 33.34;
/// Hauteur page A4 (mm) — origine PDF en bas à gauche.
const PAGE_H_MM: f32 = 297.0;

/// Décode le PNG logo et aplatit l’alpha sur fond blanc → DeviceRGB sans SoftMask.
fn commercial_logo_image() -> Option<Image> {
    let decoder =
        image_crate::codecs::png::PngDecoder::new(Cursor::new(COMMERCIAL_LOGO_PNG)).ok()?;
    let dyn_img = image_crate::DynamicImage::from_decoder(decoder).ok()?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let mut rgb = image_crate::RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = f32::from(px[3]) / 255.0;
        let blend = |c: u8| ((f32::from(c) * a) + 255.0 * (1.0 - a)).round() as u8;
        rgb.put_pixel(
            x,
            y,
            image_crate::Rgb([blend(px[0]), blend(px[1]), blend(px[2])]),
        );
    }
    let image = Image::from_dynamic_image(&image_crate::DynamicImage::ImageRgb8(rgb));
    // Ceinture : aucune SoftMask ne doit partir dans le PDF commercial.
    debug_assert!(image.image.smask.is_none());
    Some(image)
}

pub const SCHEMA_BILLING_VERSION: i32 = 13;

/// Séries documentaires configurables (compteur annuel calendaire).
/// Les factures (standard / acompte / solde / avoir) partagent la série FACT
/// (`F` + `AAAA-MMNN`) ; les devis utilisent la série DEV (`D` + `AAAA-MMNN`) ;
/// les commandes clients utilisent la série CMD (`C` + `AAAA-MMNN`).
pub const DOCUMENT_SEQUENCE_KINDS: &[&str] = &["FACT", "DEV", "CMD"];

const QUOTE_STATUSES: &[&str] = &[
    "draft",
    "sent",
    "accepted",
    "refused",
    "expired",
    "invoiced",
];

/// Statuts commande client (Commercial → Commandes).
/// Choix distinct des devis (accepted/refused/expired) : cycle commercial
/// draft → sent → confirmed, avec cancelled terminal.
const ORDER_STATUSES: &[&str] = &["draft", "sent", "confirmed", "cancelled"];

const INVOICE_KINDS: &[&str] = &["standard", "deposit", "balance", "credit_note"];
const INVOICE_STATUSES: &[&str] = &[
    "draft",
    "issued",
    "sent",
    "partially_paid",
    "paid",
    "cancelled",
];

pub fn migrate_billing(conn: &Connection) -> DbResult<()> {
    enrich_third_party(conn)?;
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS document_sequence (
            kind TEXT NOT NULL,
            fiscal_year_id INTEGER NOT NULL REFERENCES fiscal_year(id),
            next_num INTEGER NOT NULL DEFAULT 1 CHECK (next_num >= 1),
            PRIMARY KEY (kind, fiscal_year_id)
        );

        -- Compteur annuel calendaire (AAAA), indépendant de l’exercice comptable.
        CREATE TABLE IF NOT EXISTS document_sequence_cal (
            kind TEXT NOT NULL,
            calendar_year TEXT NOT NULL,
            next_num INTEGER NOT NULL DEFAULT 1 CHECK (next_num >= 1),
            PRIMARY KEY (kind, calendar_year)
        );

        CREATE TABLE IF NOT EXISTS quote (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            number TEXT NOT NULL UNIQUE,
            third_party_id INTEGER NOT NULL REFERENCES third_party(id),
            status TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft','sent','accepted','refused','expired','invoiced')),
            issue_date TEXT NOT NULL,
            valid_until TEXT,
            currency TEXT NOT NULL DEFAULT 'EUR',
            ht_cents INTEGER NOT NULL DEFAULT 0,
            vat_cents INTEGER NOT NULL DEFAULT 0,
            ttc_cents INTEGER NOT NULL DEFAULT 0,
            vat_mode TEXT NOT NULL DEFAULT 'normale',
            notes TEXT,
            legal_mentions TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS quote_line (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            quote_id INTEGER NOT NULL REFERENCES quote(id) ON DELETE CASCADE,
            line_no INTEGER NOT NULL,
            label TEXT NOT NULL,
            description TEXT,
            quantity_milli INTEGER NOT NULL DEFAULT 1000 CHECK (quantity_milli > 0),
            unit TEXT NOT NULL DEFAULT 'u',
            unit_price_cents INTEGER NOT NULL DEFAULT 0,
            ht_cents INTEGER NOT NULL DEFAULT 0,
            vat_rate_bp INTEGER NOT NULL DEFAULT 0,
            vat_code TEXT,
            account_number TEXT NOT NULL DEFAULT '706'
        );

        CREATE TABLE IF NOT EXISTS invoice (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            number TEXT,
            kind TEXT NOT NULL DEFAULT 'standard'
                CHECK (kind IN ('standard','deposit','balance','credit_note')),
            third_party_id INTEGER NOT NULL REFERENCES third_party(id),
            quote_id INTEGER REFERENCES quote(id),
            parent_invoice_id INTEGER REFERENCES invoice(id),
            status TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft','issued','sent','partially_paid','paid','cancelled')),
            issue_date TEXT NOT NULL,
            due_date TEXT,
            service_date TEXT,
            ht_cents INTEGER NOT NULL DEFAULT 0,
            vat_cents INTEGER NOT NULL DEFAULT 0,
            ttc_cents INTEGER NOT NULL DEFAULT 0,
            paid_cents INTEGER NOT NULL DEFAULT 0,
            vat_mode TEXT NOT NULL DEFAULT 'normale',
            vat_code TEXT,
            einvoice_profile TEXT NOT NULL DEFAULT 'none',
            einvoice_status TEXT NOT NULL DEFAULT 'local_only',
            pdp_message_id TEXT,
            entry_id INTEGER REFERENCES entry(id),
            pdf_path TEXT,
            facturx_path TEXT,
            notes TEXT,
            legal_mentions TEXT,
            purchase_order_number TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT 'native'
                CHECK (source IN ('native','import')),
            document_import_id INTEGER
        );

        CREATE TABLE IF NOT EXISTS invoice_line (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            invoice_id INTEGER NOT NULL REFERENCES invoice(id) ON DELETE CASCADE,
            line_no INTEGER NOT NULL,
            label TEXT NOT NULL,
            description TEXT,
            quantity_milli INTEGER NOT NULL DEFAULT 1000 CHECK (quantity_milli > 0),
            unit TEXT NOT NULL DEFAULT 'u',
            unit_price_cents INTEGER NOT NULL DEFAULT 0,
            ht_cents INTEGER NOT NULL DEFAULT 0,
            vat_rate_bp INTEGER NOT NULL DEFAULT 0,
            vat_code TEXT,
            account_number TEXT NOT NULL DEFAULT '706',
            analytic_code TEXT
        );

        CREATE TABLE IF NOT EXISTS payment (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            invoice_id INTEGER NOT NULL REFERENCES invoice(id) ON DELETE CASCADE,
            paid_on TEXT NOT NULL,
            amount_cents INTEGER NOT NULL CHECK (amount_cents > 0),
            method TEXT NOT NULL DEFAULT 'virement',
            bank_ref TEXT,
            entry_id INTEGER REFERENCES entry(id),
            fee_cents INTEGER NOT NULL DEFAULT 0,
            fee_account TEXT,
            cession_entry_id INTEGER REFERENCES entry(id)
        );

        CREATE TABLE IF NOT EXISTS reminder (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            invoice_id INTEGER NOT NULL REFERENCES invoice(id) ON DELETE CASCADE,
            level INTEGER NOT NULL CHECK (level IN (7, 15, 30)),
            sent_at TEXT,
            channel TEXT NOT NULL DEFAULT 'pdf',
            body_snapshot TEXT
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_invoice_number_unique
            ON invoice(number) WHERE number IS NOT NULL;
        "#,
    )?;
    enrich_billing_line_description(conn)?;
    enrich_invoice_import_link(conn)?;
    enrich_invoice_purchase_order(conn)?;
    enrich_quote_import_link(conn)?;
    // v20 — commandes clients (Commercial → Commandes).
    migrate_customer_orders(conn)?;
    // v22 — affacturage : commission + écriture de cession sur payment.
    enrich_payment_factoring(conn)?;
    // v26 — lien commande ↔ facture (conversion sans double saisie).
    enrich_order_invoice_link(conn)?;
    Ok(())
}

/// v26 — `invoice.customer_order_id` + `customer_order.invoice_id`.
fn enrich_order_invoice_link(conn: &Connection) -> DbResult<()> {
    let inv_cols = table_columns(conn, "invoice")?;
    if !inv_cols.iter().any(|c| c == "customer_order_id") {
        conn.execute(
            "ALTER TABLE invoice ADD COLUMN customer_order_id INTEGER REFERENCES customer_order(id)",
            [],
        )?;
    }
    let order_cols = table_columns(conn, "customer_order")?;
    if !order_cols.iter().any(|c| c == "invoice_id") {
        conn.execute(
            "ALTER TABLE customer_order ADD COLUMN invoice_id INTEGER REFERENCES invoice(id)",
            [],
        )?;
    }
    Ok(())
}

/// v22 — colonnes affacturage sur `payment` (workspaces antérieurs inclus).
fn enrich_payment_factoring(conn: &Connection) -> DbResult<()> {
    let cols = table_columns(conn, "payment")?;
    if !cols.iter().any(|c| c == "fee_cents") {
        conn.execute(
            "ALTER TABLE payment ADD COLUMN fee_cents INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "fee_account") {
        conn.execute("ALTER TABLE payment ADD COLUMN fee_account TEXT", [])?;
    }
    if !cols.iter().any(|c| c == "cession_entry_id") {
        conn.execute(
            "ALTER TABLE payment ADD COLUMN cession_entry_id INTEGER REFERENCES entry(id)",
            [],
        )?;
    }
    Ok(())
}

/// v20 — tables commande client + lignes (workspaces antérieurs inclus).
fn migrate_customer_orders(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS customer_order (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            number TEXT NOT NULL UNIQUE,
            third_party_id INTEGER NOT NULL REFERENCES third_party(id),
            status TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft','sent','confirmed','cancelled')),
            issue_date TEXT NOT NULL,
            currency TEXT NOT NULL DEFAULT 'EUR',
            ht_cents INTEGER NOT NULL DEFAULT 0,
            vat_cents INTEGER NOT NULL DEFAULT 0,
            ttc_cents INTEGER NOT NULL DEFAULT 0,
            vat_mode TEXT NOT NULL DEFAULT 'normale',
            notes TEXT,
            legal_mentions TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT 'native'
                CHECK (source IN ('native','import')),
            document_import_id INTEGER,
            pdf_path TEXT
        );

        CREATE TABLE IF NOT EXISTS customer_order_line (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            order_id INTEGER NOT NULL REFERENCES customer_order(id) ON DELETE CASCADE,
            line_no INTEGER NOT NULL,
            label TEXT NOT NULL,
            description TEXT,
            quantity_milli INTEGER NOT NULL DEFAULT 1000 CHECK (quantity_milli > 0),
            unit TEXT NOT NULL DEFAULT 'u',
            unit_price_cents INTEGER NOT NULL DEFAULT 0,
            ht_cents INTEGER NOT NULL DEFAULT 0,
            vat_rate_bp INTEGER NOT NULL DEFAULT 0,
            vat_code TEXT,
            account_number TEXT NOT NULL DEFAULT '706'
        );
        "#,
    )?;
    Ok(())
}

/// v12 billing — numéro de bon de commande (saisie manuelle facture).
fn enrich_invoice_purchase_order(conn: &Connection) -> DbResult<()> {
    let cols = table_columns(conn, "invoice")?;
    if !cols.iter().any(|c| c == "purchase_order_number") {
        conn.execute(
            "ALTER TABLE invoice ADD COLUMN purchase_order_number TEXT",
            [],
        )?;
    }
    Ok(())
}

/// v15 — origine import + lien document_import (workspaces antérieurs).
fn enrich_invoice_import_link(conn: &Connection) -> DbResult<()> {
    let cols = table_columns(conn, "invoice")?;
    if !cols.iter().any(|c| c == "source") {
        conn.execute(
            "ALTER TABLE invoice ADD COLUMN source TEXT NOT NULL DEFAULT 'native'",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "document_import_id") {
        conn.execute(
            "ALTER TABLE invoice ADD COLUMN document_import_id INTEGER",
            [],
        )?;
    }
    Ok(())
}

/// v19 — origine import + lien document_import sur devis (workspaces antérieurs).
fn enrich_quote_import_link(conn: &Connection) -> DbResult<()> {
    let cols = table_columns(conn, "quote")?;
    if !cols.iter().any(|c| c == "source") {
        conn.execute(
            "ALTER TABLE quote ADD COLUMN source TEXT NOT NULL DEFAULT 'native'",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "document_import_id") {
        conn.execute(
            "ALTER TABLE quote ADD COLUMN document_import_id INTEGER",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "pdf_path") {
        conn.execute("ALTER TABLE quote ADD COLUMN pdf_path TEXT", [])?;
    }
    Ok(())
}

fn enrich_third_party(conn: &Connection) -> DbResult<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(third_party)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    for (col, ddl) in [
        ("siret", "ALTER TABLE third_party ADD COLUMN siret TEXT"),
        ("email", "ALTER TABLE third_party ADD COLUMN email TEXT"),
        ("address", "ALTER TABLE third_party ADD COLUMN address TEXT"),
        (
            "routing_id",
            "ALTER TABLE third_party ADD COLUMN routing_id TEXT",
        ),
        ("iban", "ALTER TABLE third_party ADD COLUMN iban TEXT"),
        ("bic", "ALTER TABLE third_party ADD COLUMN bic TEXT"),
    ] {
        if !cols.iter().any(|c| c == col) {
            conn.execute(ddl, [])?;
        }
    }
    Ok(())
}

fn table_columns(conn: &Connection, table: &str) -> DbResult<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(cols)
}

fn enrich_billing_line_description(conn: &Connection) -> DbResult<()> {
    for (table, ddl) in [
        (
            "quote_line",
            "ALTER TABLE quote_line ADD COLUMN description TEXT",
        ),
        (
            "invoice_line",
            "ALTER TABLE invoice_line ADD COLUMN description TEXT",
        ),
    ] {
        let cols = table_columns(conn, table)?;
        if !cols.iter().any(|c| c == "description") {
            conn.execute(ddl, [])?;
        }
    }
    Ok(())
}

fn now_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn open_fy_id(conn: &Connection) -> DbResult<i64> {
    conn.query_row(
        "SELECT id FROM fiscal_year WHERE status = 'open'
         ORDER BY start_date DESC, id DESC LIMIT 1",
        [],
        |r| r.get(0),
    )
    .map_err(|_| "Aucun exercice ouvert".into())
}

/// Année civile AAAA pour les compteurs documentaires.
///
/// Priorité : `label` si exactement 4 chiffres ; sinon année de `start_date`.
/// Évite la divergence Ma SAS (compteurs sur label libre) vs allocation
/// (`issue_date` année calendaire).
fn calendar_year_for_open_fy(conn: &Connection, fy_id: i64) -> DbResult<String> {
    let (label, start): (String, String) = conn.query_row(
        "SELECT label, start_date FROM fiscal_year WHERE id = ?1",
        params![fy_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if label.len() == 4 && label.chars().all(|c| c.is_ascii_digit()) {
        return Ok(label);
    }
    if start.len() >= 4 && start.as_bytes()[0..4].iter().all(u8::is_ascii_digit) {
        return Ok(start[0..4].to_string());
    }
    Err(format!(
        "Exercice #{fy_id} : impossible de dériver une année civile (label={label}, start={start})"
    )
    .into())
}

/// Échéance par défaut « 45 j fin de mois » :
/// fin du mois de la date de facture, puis + 45 jours.
/// Ex. 15/03 → 31/03 + 45 j → 15/05.
fn default_due_date(issue_date: &str) -> Option<String> {
    let d = NaiveDate::parse_from_str(issue_date.trim(), "%Y-%m-%d").ok()?;
    let (y, m) = (d.year(), d.month());
    let end_of_month = if m == 12 {
        NaiveDate::from_ymd_opt(y + 1, 1, 1)?.pred_opt()?
    } else {
        NaiveDate::from_ymd_opt(y, m + 1, 1)?.pred_opt()?
    };
    Some((end_of_month + Duration::days(45)).format("%Y-%m-%d").to_string())
}

fn sequence_label_fr(kind: &str) -> String {
    match kind {
        "FACT" => "Factures (standard, acompte, solde, avoir)".into(),
        "DEV" => "Devis".into(),
        "CMD" => "Commandes clients".into(),
        other => other.to_string(),
    }
}

fn validate_sequence_kind(kind: &str) -> DbResult<()> {
    if DOCUMENT_SEQUENCE_KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(format!(
            "Série inconnue « {kind} » (attendu : {}). \
             Acomptes et avoirs partagent la série Factures.",
            DOCUMENT_SEQUENCE_KINDS.join(", ")
        )
        .into())
    }
}

/// Préfixe de série : `F` factures (y compris acomptes / avoirs), `D` devis, `C` commandes.
fn document_number_letter(kind: &str) -> &'static str {
    match kind {
        "DEV" => "D",
        "CMD" => "C",
        _ => "F",
    }
}

/// Format d’émission : `F2026-1101` / `D2026-1101`
/// (`lettre` + année + `-` + mois collé à la séquence annuelle sur 2 chiffres).
fn format_document_number(kind: &str, year: &str, month: &str, num: i64) -> String {
    let letter = document_number_letter(kind);
    format!("{letter}{year}-{month}{num:02}")
}

fn parse_issue_year_month(issue_date: &str) -> DbResult<(String, String)> {
    let t = issue_date.trim();
    if t.len() < 7 || !t.as_bytes().get(4).copied().eq(&Some(b'-')) {
        return Err(format!(
            "Date d’émission invalide « {issue_date} » (attendu AAAA-MM-JJ)"
        )
        .into());
    }
    let year = &t[0..4];
    let month = &t[5..7];
    if !year.chars().all(|c| c.is_ascii_digit())
        || !month.chars().all(|c| c.is_ascii_digit())
    {
        return Err(format!(
            "Date d’émission invalide « {issue_date} » (attendu AAAA-MM-JJ)"
        )
        .into());
    }
    let m: u32 = month
        .parse()
        .map_err(|_| format!("Mois invalide dans la date « {issue_date} »"))?;
    if !(1..=12).contains(&m) {
        return Err(format!("Mois invalide dans la date « {issue_date} »").into());
    }
    Ok((year.to_string(), format!("{m:02}")))
}

fn preview_month_now() -> String {
    Utc::now().format("%m").to_string()
}

/// Extrait le compteur annuel d’un numéro pour l’année civile donnée.
/// Accepte `F2026-1101` / `D2026-1101`, l’ancien `AAAA-MM-NNNN`, et `PREFIX-AAAA-NNNN`.
fn parse_sequence_num_for_year(number: &str, kind: &str, calendar_year: &str) -> Option<i64> {
    let number = number.trim();
    let letter = document_number_letter(kind);

    // Actuel : F2026-1101 / D2026-1101 (mois collé + séquence ≥ 2 chiffres)
    let glued_prefix = format!("{letter}{calendar_year}-");
    if let Some(rest) = number.strip_prefix(&glued_prefix) {
        if rest.len() >= 3 && rest.chars().all(|c| c.is_ascii_digit()) {
            let month = &rest[0..2];
            let seq = &rest[2..];
            let m: u32 = month.parse().ok()?;
            if (1..=12).contains(&m) && !seq.is_empty() {
                return seq.parse().ok();
            }
        }
    }

    // 0.6.8 : 2026-11-0001 (sans lettre, tiret entre mois et séquence)
    let dashed_prefix = format!("{calendar_year}-");
    if let Some(rest) = number.strip_prefix(&dashed_prefix) {
        let mut parts = rest.split('-');
        let month = parts.next()?;
        let seq = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        if month.len() == 2
            && month.chars().all(|c| c.is_ascii_digit())
            && seq.chars().all(|c| c.is_ascii_digit())
        {
            return seq.parse().ok();
        }
    }

    // Legacy : FACT-2026-0042 / DEV-2026-0001 / CMD-… / ACMP-… / AVO-…
    let legacy_kinds: &[&str] = match kind {
        "DEV" => &["DEV"],
        "CMD" => &["CMD"],
        _ => &["FACT", "ACMP", "AVO"],
    };
    for lk in legacy_kinds {
        let prefix = format!("{lk}-{calendar_year}-");
        if let Some(suf) = number.strip_prefix(&prefix) {
            if suf.chars().all(|c| c.is_ascii_digit()) {
                return suf.parse().ok();
            }
        }
    }
    None
}

fn numbers_table_for_kind(kind: &str) -> &'static str {
    match kind {
        "DEV" => "quote",
        "CMD" => "customer_order",
        _ => "invoice",
    }
}

/// Plus grand suffixe numérique déjà utilisé pour cette série / année civile (0 si aucun).
pub fn max_used_document_num(
    conn: &Connection,
    kind: &str,
    calendar_year: &str,
) -> DbResult<i64> {
    let table = numbers_table_for_kind(kind);
    let sql = format!("SELECT number FROM {table} WHERE number IS NOT NULL");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut max = 0i64;
    for row in rows {
        let number = row?;
        if let Some(n) = parse_sequence_num_for_year(&number, kind, calendar_year) {
            if n > max {
                max = n;
            }
        }
    }
    Ok(max)
}

fn migrate_sequence_cal_from_legacy(conn: &Connection) -> DbResult<()> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM document_sequence_cal",
        [],
        |r| r.get(0),
    )?;
    if count > 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO document_sequence_cal(kind, calendar_year, next_num)
         SELECT ds.kind, fy.label, ds.next_num
         FROM document_sequence ds
         JOIN fiscal_year fy ON fy.id = ds.fiscal_year_id
         WHERE ds.kind IN ('FACT', 'DEV')",
        [],
    )?;
    // Reprendre le max des anciennes séries acompte / avoir dans FACT.
    for legacy in ["ACMP", "AVO"] {
        let pairs: Vec<(String, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT fy.label, ds.next_num
                 FROM document_sequence ds
                 JOIN fiscal_year fy ON fy.id = ds.fiscal_year_id
                 WHERE ds.kind = ?1",
            )?;
            let mapped = stmt.query_map(params![legacy], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            mapped.filter_map(|r| r.ok()).collect()
        };
        for (year, next_num) in pairs {
            let current: i64 = conn
                .query_row(
                    "SELECT next_num FROM document_sequence_cal
                     WHERE kind = 'FACT' AND calendar_year = ?1",
                    params![year],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(1);
            if next_num > current {
                conn.execute(
                    "INSERT INTO document_sequence_cal(kind, calendar_year, next_num)
                     VALUES ('FACT', ?1, ?2)
                     ON CONFLICT(kind, calendar_year)
                     DO UPDATE SET next_num = excluded.next_num",
                    params![year, next_num],
                )?;
            }
        }
    }
    Ok(())
}

fn read_stored_next_num(
    conn: &Connection,
    kind: &str,
    calendar_year: &str,
) -> DbResult<i64> {
    migrate_sequence_cal_from_legacy(conn)?;
    Ok(conn
        .query_row(
            "SELECT next_num FROM document_sequence_cal
             WHERE kind = ?1 AND calendar_year = ?2",
            params![kind, calendar_year],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(1))
}

fn upsert_next_num(
    conn: &Connection,
    kind: &str,
    calendar_year: &str,
    next_num: i64,
) -> DbResult<()> {
    if next_num < 1 {
        return Err("Le prochain numéro doit être ≥ 1".into());
    }
    migrate_sequence_cal_from_legacy(conn)?;
    conn.execute(
        "INSERT INTO document_sequence_cal(kind, calendar_year, next_num)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(kind, calendar_year) DO UPDATE SET next_num = excluded.next_num",
        params![kind, calendar_year, next_num],
    )?;
    Ok(())
}

fn document_number_exists(conn: &Connection, kind: &str, number: &str) -> DbResult<bool> {
    let table = numbers_table_for_kind(kind);
    let sql = format!("SELECT 1 FROM {table} WHERE number = ?1 LIMIT 1");
    let found: Option<i64> = conn
        .query_row(&sql, params![number], |r| r.get(0))
        .optional()?;
    Ok(found.is_some())
}

/// Réserve atomiquement le prochain numéro (`F2026-1101` / `D2026-1101`…).
/// Compteur annuel calendaire (depuis le 01/01) ; MM = mois de la date d’émission.
pub fn allocate_document_number(
    conn: &Connection,
    kind: &str,
    issue_date: &str,
) -> DbResult<String> {
    let (year, month) = parse_issue_year_month(issue_date)?;
    let stored = read_stored_next_num(conn, kind, &year)?;
    let max_used = max_used_document_num(conn, kind, &year)?;
    let mut next = stored.max(max_used + 1).max(1);

    // Garde-fou collision (numéros hors format ou importés).
    for _ in 0..10_000 {
        let candidate = format_document_number(kind, &year, &month, next);
        if !document_number_exists(conn, kind, &candidate)? {
            upsert_next_num(conn, kind, &year, next + 1)?;
            return Ok(candidate);
        }
        next += 1;
    }
    Err("Impossible d’allouer un numéro libre pour cette série".into())
}

fn sequence_info_for(
    conn: &Connection,
    kind: &str,
    fiscal_year_id: i64,
    calendar_year: &str,
) -> DbResult<DocumentSequenceInfo> {
    let max_used = max_used_document_num(conn, kind, calendar_year)?;
    let min_next = (max_used + 1).max(1);
    let stored = read_stored_next_num(conn, kind, calendar_year)?;
    let next_num = stored.max(min_next);
    let month = preview_month_now();
    Ok(DocumentSequenceInfo {
        kind: kind.to_string(),
        label: sequence_label_fr(kind),
        fiscal_year_id,
        fiscal_year_label: calendar_year.to_string(),
        next_num,
        min_next_num: min_next,
        preview: format_document_number(kind, calendar_year, &month, next_num),
    })
}

/// Compteurs de l’année civile de l’exercice ouvert (FACT / DEV / CMD).
pub fn list_document_sequences(conn: &Connection) -> DbResult<Vec<DocumentSequenceInfo>> {
    let fy_id = open_fy_id(conn)?;
    let year = calendar_year_for_open_fy(conn, fy_id)?;
    let mut out = Vec::with_capacity(DOCUMENT_SEQUENCE_KINDS.len());
    for kind in DOCUMENT_SEQUENCE_KINDS {
        out.push(sequence_info_for(conn, kind, fy_id, &year)?);
    }
    Ok(out)
}

/// Définit le prochain numéro d’une ou plusieurs séries (année civile de l’exercice ouvert).
pub fn set_document_sequences(
    conn: &Connection,
    inputs: &[SetDocumentSequenceInput],
) -> DbResult<Vec<DocumentSequenceInfo>> {
    if inputs.is_empty() {
        return Err("Aucun compteur à enregistrer".into());
    }
    let fy_id = open_fy_id(conn)?;
    let year = calendar_year_for_open_fy(conn, fy_id)?;
    let month = preview_month_now();
    for input in inputs {
        let kind = input.kind.trim();
        validate_sequence_kind(kind)?;
        if input.next_num < 1 {
            return Err(format!(
                "Série {kind} : le prochain numéro doit être un entier ≥ 1"
            )
            .into());
        }
        let max_used = max_used_document_num(conn, kind, &year)?;
        let min_next = (max_used + 1).max(1);
        if input.next_num < min_next {
            let conflict = format_document_number(kind, &year, &month, max_used);
            return Err(format!(
                "Série {kind} : le prochain numéro doit être ≥ {min_next} \
                 (un document de l’année {year} porte déjà le compteur {max_used}, \
                 ex. {conflict}). Indiquez le numéro suivant votre dernière \
                 pièce hors SasCompta."
            )
            .into());
        }
        let candidate = format_document_number(kind, &year, &month, input.next_num);
        if document_number_exists(conn, kind, &candidate)? {
            return Err(format!(
                "Série {kind} : le numéro {candidate} est déjà attribué. \
                 Choisissez un prochain numéro plus élevé."
            )
            .into());
        }
        upsert_next_num(conn, kind, &year, input.next_num)?;
    }
    list_document_sequences(conn)
}

pub fn compute_line_ht(quantity_milli: i64, unit_price_cents: i64) -> i64 {
    // qty (milli) * prix unitaire / 1000, arrondi au centime
    ((quantity_milli as i128) * (unit_price_cents as i128) / 1000) as i64
}

pub fn compute_vat_cents(ht_cents: i64, rate_bp: i32) -> i64 {
    if ht_cents <= 0 || rate_bp <= 0 {
        return 0;
    }
    (((ht_cents as i128) * (rate_bp as i128) + 5_000) / 10_000) as i64
}

pub fn legal_mentions_for(vat_mode: &str) -> String {
    match vat_mode {
        "autoliquidation_chantier" => {
            "TVA due par le preneur — autoliquidation (art. 283 du CGI). Montant HT facturé ; \
             le client assujetti reverse la TVA."
                .into()
        }
        "sans" => "Opération sans TVA (franchise en base / exonération / hors champ).".into(),
        _ => String::new(),
    }
}

fn effective_vat_for_line(vat_mode: &str, ht: i64, rate_bp: i32) -> i64 {
    match vat_mode {
        "normale" => compute_vat_cents(ht, rate_bp),
        // chantier / sans : pas de TVA sur le document
        _ => 0,
    }
}

fn recompute_quote_totals(
    lines: &[QuoteLineInput],
    vat_mode: &str,
) -> (i64, i64, i64, Vec<(QuoteLineInput, i64)>) {
    let mut ht_total = 0i64;
    let mut vat_total = 0i64;
    let mut computed = Vec::new();
    for line in lines {
        let ht = if line.ht_cents != 0 {
            line.ht_cents
        } else {
            compute_line_ht(line.quantity_milli, line.unit_price_cents)
        };
        let vat = effective_vat_for_line(vat_mode, ht, line.vat_rate_bp);
        ht_total += ht;
        vat_total += vat;
        let mut l = line.clone();
        l.ht_cents = ht;
        computed.push((l, vat));
    }
    (ht_total, vat_total, ht_total + vat_total, computed)
}

fn map_quote_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Quote> {
    Ok(Quote {
        id: r.get(0)?,
        number: r.get(1)?,
        third_party_id: r.get(2)?,
        third_party_code: r.get(3)?,
        third_party_name: r.get(4)?,
        status: r.get(5)?,
        issue_date: r.get(6)?,
        valid_until: r.get(7)?,
        currency: r.get(8)?,
        ht_cents: r.get(9)?,
        vat_cents: r.get(10)?,
        ttc_cents: r.get(11)?,
        vat_mode: r.get(12)?,
        notes: r.get(13)?,
        legal_mentions: r.get(14)?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
        source: r
            .get::<_, Option<String>>(17)?
            .unwrap_or_else(|| "native".into()),
        document_import_id: r.get(18)?,
        pdf_path: r.get(19)?,
        lines: Vec::new(),
    })
}

fn load_quote_lines(conn: &Connection, quote_id: i64) -> DbResult<Vec<QuoteLine>> {
    let mut stmt = conn.prepare(
        "SELECT id, quote_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number
         FROM quote_line WHERE quote_id = ?1 ORDER BY line_no",
    )?;
    let rows = stmt.query_map(params![quote_id], |r| {
        Ok(QuoteLine {
            id: r.get(0)?,
            quote_id: r.get(1)?,
            line_no: r.get(2)?,
            label: r.get(3)?,
            description: r.get(4)?,
            quantity_milli: r.get(5)?,
            unit: r.get(6)?,
            unit_price_cents: r.get(7)?,
            ht_cents: r.get(8)?,
            vat_rate_bp: r.get(9)?,
            vat_code: r.get(10)?,
            account_number: r.get(11)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

fn get_quote_header(conn: &Connection, id: i64) -> DbResult<Quote> {
    conn.query_row(
        "SELECT q.id, q.number, q.third_party_id, tp.code, tp.name, q.status,
                q.issue_date, q.valid_until, q.currency, q.ht_cents, q.vat_cents, q.ttc_cents,
                q.vat_mode, q.notes, q.legal_mentions, q.created_at, q.updated_at,
                q.source, q.document_import_id, q.pdf_path
         FROM quote q
         JOIN third_party tp ON tp.id = q.third_party_id
         WHERE q.id = ?1",
        params![id],
        map_quote_row,
    )
    .map_err(|_| "Devis introuvable".into())
}

pub fn get_quote(conn: &Connection, id: i64) -> DbResult<Quote> {
    let mut q = get_quote_header(conn, id)?;
    q.lines = load_quote_lines(conn, id)?;
    Ok(q)
}

pub fn list_quotes(conn: &Connection) -> DbResult<Vec<Quote>> {
    let mut stmt = conn.prepare(
        "SELECT q.id, q.number, q.third_party_id, tp.code, tp.name, q.status,
                q.issue_date, q.valid_until, q.currency, q.ht_cents, q.vat_cents, q.ttc_cents,
                q.vat_mode, q.notes, q.legal_mentions, q.created_at, q.updated_at,
                q.source, q.document_import_id, q.pdf_path
         FROM quote q
         JOIN third_party tp ON tp.id = q.third_party_id
         ORDER BY q.issue_date DESC, q.id DESC",
    )?;
    let rows = stmt.query_map([], map_quote_row)?;
    let mut out = Vec::new();
    for row in rows {
        let mut q = row?;
        q.lines = load_quote_lines(conn, q.id)?;
        out.push(q);
    }
    Ok(out)
}

fn ensure_customer(conn: &Connection, third_party_id: i64) -> DbResult<()> {
    let kind: String = conn
        .query_row(
            "SELECT kind FROM third_party WHERE id = ?1 AND active = 1",
            params![third_party_id],
            |r| r.get(0),
        )
        .map_err(|_| "Client introuvable ou inactif")?;
    if kind != "customer" {
        return Err("Le devis doit cibler un tiers client".into());
    }
    Ok(())
}

fn validate_vat_mode(mode: &str) -> DbResult<()> {
    match mode {
        "normale" | "sans" | "autoliquidation_chantier" => Ok(()),
        _ => Err("Régime TVA devis invalide".into()),
    }
}

fn normalize_description(raw: &Option<String>) -> Option<String> {
    raw.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn insert_quote_lines(
    conn: &Connection,
    quote_id: i64,
    lines: &[(QuoteLineInput, i64)],
) -> DbResult<()> {
    for (i, (line, _)) in lines.iter().enumerate() {
        let label = line.label.trim();
        if label.is_empty() {
            return Err("Titre de ligne requis".into());
        }
        if line.quantity_milli <= 0 {
            return Err("Quantité invalide".into());
        }
        let account = if line.account_number.trim().is_empty() {
            "706"
        } else {
            line.account_number.trim()
        };
        let description = normalize_description(&line.description);
        conn.execute(
            "INSERT INTO quote_line(
                quote_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                quote_id,
                (i + 1) as i32,
                label,
                description,
                line.quantity_milli,
                if line.unit.trim().is_empty() {
                    "u"
                } else {
                    line.unit.trim()
                },
                line.unit_price_cents,
                line.ht_cents,
                line.vat_rate_bp,
                line.vat_code,
                account,
            ],
        )?;
    }
    Ok(())
}

pub fn create_quote(conn: &Connection, input: &CreateQuoteInput) -> DbResult<Quote> {
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne au devis".into());
    }
    let number = allocate_document_number(conn, "DEV", &input.issue_date)?;
    let (ht, vat, ttc, lines) = recompute_quote_totals(&input.lines, &input.vat_mode);
    let now = now_iso();
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    conn.execute(
        "INSERT INTO quote(
            number, third_party_id, status, issue_date, valid_until, currency,
            ht_cents, vat_cents, ttc_cents, vat_mode, notes, legal_mentions,
            created_at, updated_at
         ) VALUES (?1, ?2, 'draft', ?3, ?4, 'EUR', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
        params![
            number,
            input.third_party_id,
            input.issue_date,
            input.valid_until,
            ht,
            vat,
            ttc,
            input.vat_mode,
            input.notes,
            if legal.is_empty() { None } else { Some(legal) },
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    insert_quote_lines(conn, id, &lines)?;
    get_quote(conn, id)
}

/// Un devis reste entièrement modifiable tant qu’il n’a pas quitté le cycle
/// commercial « devis » (refusé / expiré / facturé).
fn quote_is_editable(status: &str) -> bool {
    matches!(status, "draft" | "sent" | "accepted")
}

pub fn update_quote(conn: &Connection, id: i64, input: &CreateQuoteInput) -> DbResult<Quote> {
    let existing = get_quote_header(conn, id)?;
    if !quote_is_editable(&existing.status) {
        return Err(
            "Devis non modifiable une fois refusé, expiré ou facturé".into(),
        );
    }
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne au devis".into());
    }
    let (ht, vat, ttc, lines) = recompute_quote_totals(&input.lines, &input.vat_mode);
    let now = now_iso();
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    conn.execute(
        "UPDATE quote SET third_party_id = ?1, issue_date = ?2, valid_until = ?3,
            ht_cents = ?4, vat_cents = ?5, ttc_cents = ?6, vat_mode = ?7,
            notes = ?8, legal_mentions = ?9, updated_at = ?10
         WHERE id = ?11",
        params![
            input.third_party_id,
            input.issue_date,
            input.valid_until,
            ht,
            vat,
            ttc,
            input.vat_mode,
            input.notes,
            if legal.is_empty() { None } else { Some(legal) },
            now,
            id,
        ],
    )?;
    conn.execute("DELETE FROM quote_line WHERE quote_id = ?1", params![id])?;
    insert_quote_lines(conn, id, &lines)?;
    get_quote(conn, id)
}

pub fn set_quote_status(conn: &Connection, id: i64, status: &str) -> DbResult<Quote> {
    if !QUOTE_STATUSES.contains(&status) {
        return Err("Statut de devis invalide".into());
    }
    let existing = get_quote_header(conn, id)?;
    let allowed = match existing.status.as_str() {
        "draft" => matches!(status, "sent" | "refused" | "expired"),
        "sent" => matches!(status, "accepted" | "refused" | "expired" | "draft"),
        "accepted" => matches!(status, "invoiced" | "expired"),
        "refused" | "expired" => false,
        "invoiced" => false,
        _ => false,
    };
    // allow direct draft→accepted for UX shortcuts
    let allowed = allowed
        || (existing.status == "draft" && matches!(status, "accepted" | "sent"))
        || (existing.status == "sent" && status == "accepted");
    if !allowed {
        return Err(format!(
            "Transition de statut interdite : {} → {}",
            existing.status, status
        )
        .into());
    }
    if status == "invoiced" {
        return Err("Passez par la conversion devis → facture".into());
    }
    conn.execute(
        "UPDATE quote SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![status, now_iso(), id],
    )?;
    get_quote(conn, id)
}

pub fn delete_quote(conn: &Connection, id: i64) -> DbResult<()> {
    let existing = get_quote_header(conn, id)?;
    if existing.status != "draft" {
        return Err("Seuls les devis brouillon peuvent être supprimés".into());
    }
    let n = conn.execute("DELETE FROM quote WHERE id = ?1", params![id])?;
    if n == 0 {
        return Err("Devis introuvable".into());
    }
    Ok(())
}

/// Purge HITL d’un devis **importé** (`source=import`) — jamais un devis natif.
/// Détache les factures liées (`quote_id`) puis hard-delete (lignes en CASCADE).
pub fn purge_imported_quote(conn: &Connection, id: i64) -> DbResult<()> {
    let existing = get_quote_header(conn, id)?;
    if existing.source != "import" {
        return Err("Purge devis : réservée aux devis importés (pas les natifs SasCompta)".into());
    }
    conn.execute(
        "UPDATE invoice SET quote_id = NULL WHERE quote_id = ?1",
        params![id],
    )?;
    let n = conn.execute("DELETE FROM quote WHERE id = ?1 AND source = 'import'", params![id])?;
    if n == 0 {
        return Err("Devis importé introuvable".into());
    }
    Ok(())
}

/// Purge tous les devis `source=import` (orphelins ou restants) — natifs intacts.
pub fn purge_all_imported_quotes(conn: &Connection) -> DbResult<usize> {
    let ids: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT id FROM quote WHERE source = 'import'")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        let mut out = Vec::new();
        for id in rows {
            out.push(id?);
        }
        out
    };
    let mut n = 0usize;
    for id in ids {
        purge_imported_quote(conn, id)?;
        n += 1;
    }
    Ok(n)
}

fn map_invoice_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Invoice> {
    Ok(Invoice {
        id: r.get(0)?,
        number: r.get(1)?,
        kind: r.get(2)?,
        third_party_id: r.get(3)?,
        third_party_code: r.get(4)?,
        third_party_name: r.get(5)?,
        quote_id: r.get(6)?,
        parent_invoice_id: r.get(7)?,
        customer_order_id: r.get(8)?,
        status: r.get(9)?,
        issue_date: r.get(10)?,
        due_date: r.get(11)?,
        service_date: r.get(12)?,
        ht_cents: r.get(13)?,
        vat_cents: r.get(14)?,
        ttc_cents: r.get(15)?,
        paid_cents: r.get(16)?,
        vat_mode: r.get(17)?,
        vat_code: r.get(18)?,
        einvoice_profile: r.get(19)?,
        einvoice_status: r.get(20)?,
        entry_id: r.get(21)?,
        pdf_path: r.get(22)?,
        facturx_path: r.get(23)?,
        notes: r.get(24)?,
        legal_mentions: r.get(25)?,
        purchase_order_number: r.get(26)?,
        created_at: r.get(27)?,
        updated_at: r.get(28)?,
        source: r.get::<_, Option<String>>(29)?.unwrap_or_else(|| "native".into()),
        document_import_id: r.get(30)?,
        lines: Vec::new(),
    })
}

fn load_invoice_lines(conn: &Connection, invoice_id: i64) -> DbResult<Vec<InvoiceLine>> {
    let mut stmt = conn.prepare(
        "SELECT id, invoice_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number, analytic_code
         FROM invoice_line WHERE invoice_id = ?1 ORDER BY line_no",
    )?;
    let rows = stmt.query_map(params![invoice_id], |r| {
        Ok(InvoiceLine {
            id: r.get(0)?,
            invoice_id: r.get(1)?,
            line_no: r.get(2)?,
            label: r.get(3)?,
            description: r.get(4)?,
            quantity_milli: r.get(5)?,
            unit: r.get(6)?,
            unit_price_cents: r.get(7)?,
            ht_cents: r.get(8)?,
            vat_rate_bp: r.get(9)?,
            vat_code: r.get(10)?,
            account_number: r.get(11)?,
            analytic_code: r.get(12)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

const INVOICE_SELECT: &str = "SELECT i.id, i.number, i.kind, i.third_party_id, tp.code, tp.name,
                i.quote_id, i.parent_invoice_id, i.customer_order_id, i.status, i.issue_date, i.due_date,
                i.service_date, i.ht_cents, i.vat_cents, i.ttc_cents, i.paid_cents,
                i.vat_mode, i.vat_code, i.einvoice_profile, i.einvoice_status,
                i.entry_id, i.pdf_path, i.facturx_path, i.notes, i.legal_mentions,
                i.purchase_order_number, i.created_at, i.updated_at, i.source, i.document_import_id
         FROM invoice i
         JOIN third_party tp ON tp.id = i.third_party_id";

pub fn get_invoice(conn: &Connection, id: i64) -> DbResult<Invoice> {
    let mut inv = conn
        .query_row(
            &format!("{INVOICE_SELECT} WHERE i.id = ?1"),
            params![id],
            map_invoice_row,
        )
        .map_err(|_| "Facture introuvable")?;
    inv.lines = load_invoice_lines(conn, id)?;
    Ok(inv)
}

pub fn list_invoices(conn: &Connection) -> DbResult<Vec<Invoice>> {
    // Dernières créées en haut (import ancien exercice reste en tête).
    let mut stmt = conn.prepare(&format!(
        "{INVOICE_SELECT} ORDER BY i.created_at DESC, i.id DESC"
    ))?;
    let rows = stmt.query_map([], map_invoice_row)?;
    let mut out = Vec::new();
    for row in rows {
        let mut inv = row?;
        inv.lines = load_invoice_lines(conn, inv.id)?;
        out.push(inv);
    }
    Ok(out)
}

/// Liste Factures pour un exercice : toutes les non-payées (tous exercices)
/// + les payées dont `issue_date` tombe dans l’exercice sélectionné.
///
/// Les factures payées des autres exercices restent accessibles en changeant
/// d’exercice (UI « exercices précédents »).
pub fn list_invoices_for_exercice(
    conn: &Connection,
    fiscal_year_id: i64,
) -> DbResult<Vec<Invoice>> {
    let fy = super::closing::fiscal_year_by_id(conn, fiscal_year_id)?;
    let mut stmt = conn.prepare(&format!(
        "{INVOICE_SELECT}
         WHERE i.status != 'paid'
            OR (i.issue_date >= ?1 AND i.issue_date <= ?2)
         ORDER BY i.created_at DESC, i.id DESC"
    ))?;
    let rows = stmt.query_map(params![fy.start_date, fy.end_date], map_invoice_row)?;
    let mut out = Vec::new();
    for row in rows {
        let mut inv = row?;
        inv.lines = load_invoice_lines(conn, inv.id)?;
        out.push(inv);
    }
    Ok(out)
}

fn sequence_kind_for_invoice(_kind: &str) -> &'static str {
    // Une seule série annuelle pour toutes les factures (format FAAAA-MMNN).
    "FACT"
}

fn validate_invoice_kind(kind: &str) -> DbResult<()> {
    if INVOICE_KINDS.contains(&kind) {
        Ok(())
    } else {
        Err("Type de facture invalide (standard|deposit|balance|credit_note)".into())
    }
}

fn default_account_for_kind(kind: &str) -> &'static str {
    match kind {
        "deposit" => "4191",
        _ => "706",
    }
}

fn recompute_invoice_totals(
    lines: &[InvoiceLineInput],
    vat_mode: &str,
) -> (i64, i64, i64, Vec<InvoiceLineInput>) {
    let mut ht_total = 0i64;
    let mut vat_total = 0i64;
    let mut computed = Vec::new();
    for line in lines {
        let ht = if line.ht_cents != 0 {
            line.ht_cents
        } else {
            compute_line_ht(line.quantity_milli, line.unit_price_cents)
        };
        let vat = effective_vat_for_line(vat_mode, ht, line.vat_rate_bp);
        ht_total += ht;
        vat_total += vat;
        let mut l = line.clone();
        l.ht_cents = ht;
        if l.account_number.trim().is_empty() {
            l.account_number = "706".into();
        }
        computed.push(l);
    }
    (ht_total, vat_total, ht_total + vat_total, computed)
}

fn insert_invoice_lines(
    conn: &Connection,
    invoice_id: i64,
    lines: &[InvoiceLineInput],
) -> DbResult<()> {
    for (i, line) in lines.iter().enumerate() {
        let label = line.label.trim();
        if label.is_empty() {
            return Err("Titre de ligne requis".into());
        }
        if line.quantity_milli <= 0 {
            return Err("Quantité invalide".into());
        }
        let description = normalize_description(&line.description);
        conn.execute(
            "INSERT INTO invoice_line(
                invoice_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number, analytic_code
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                invoice_id,
                (i + 1) as i32,
                label,
                description,
                line.quantity_milli,
                if line.unit.trim().is_empty() {
                    "u"
                } else {
                    line.unit.trim()
                },
                line.unit_price_cents,
                line.ht_cents,
                line.vat_rate_bp,
                line.vat_code,
                line.account_number.trim(),
                line.analytic_code,
            ],
        )?;
    }
    Ok(())
}

pub fn create_invoice(conn: &Connection, input: &CreateInvoiceInput) -> DbResult<Invoice> {
    validate_invoice_kind(&input.kind)?;
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne à la facture".into());
    }
    if input.kind == "credit_note" && input.parent_invoice_id.is_none() {
        return Err("Un avoir doit référencer la facture d'origine".into());
    }
    if input.kind == "balance" && input.parent_invoice_id.is_none() {
        return Err("Une facture de solde doit référencer le marché / acompte parent".into());
    }
    let (ht, vat, ttc, lines) = recompute_invoice_totals(&input.lines, &input.vat_mode);
    let now = now_iso();
    // Défaut 45 j fin de mois si aucune échéance fournie (toujours surchargeable à l'édition).
    let due_date = input
        .due_date
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| default_due_date(&input.issue_date));
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    let vat_code = lines.iter().find_map(|l| l.vat_code.clone());
    let po = input
        .purchase_order_number
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    // Snapshot fourni, sinon modèle permanent société (conditions / Bibby).
    let notes = input
        .notes
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            crate::db::load_organization(conn)
                .ok()
                .and_then(|o| o.invoice_billing_notes)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    conn.execute(
        "INSERT INTO invoice(
            number, kind, third_party_id, quote_id, parent_invoice_id, status,
            issue_date, due_date, service_date, ht_cents, vat_cents, ttc_cents, paid_cents,
            vat_mode, vat_code, notes, legal_mentions, purchase_order_number, created_at, updated_at
         ) VALUES (NULL, ?1, ?2, ?3, ?4, 'draft', ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
        params![
            input.kind,
            input.third_party_id,
            input.quote_id,
            input.parent_invoice_id,
            input.issue_date,
            due_date,
            input.service_date,
            ht,
            vat,
            ttc,
            input.vat_mode,
            vat_code,
            notes,
            if legal.is_empty() { None } else { Some(legal) },
            po,
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    insert_invoice_lines(conn, id, &lines)?;
    get_invoice(conn, id)
}

pub fn update_invoice(
    conn: &Connection,
    id: i64,
    input: &CreateInvoiceInput,
) -> DbResult<Invoice> {
    let existing = get_invoice(conn, id)?;
    if existing.status != "draft" {
        return Err("Seules les factures brouillon sont modifiables".into());
    }
    validate_invoice_kind(&input.kind)?;
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne à la facture".into());
    }
    let (ht, vat, ttc, lines) = recompute_invoice_totals(&input.lines, &input.vat_mode);
    let now = now_iso();
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    let vat_code = lines.iter().find_map(|l| l.vat_code.clone());
    let po = input
        .purchase_order_number
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    conn.execute(
        "UPDATE invoice SET kind = ?1, third_party_id = ?2, quote_id = ?3, parent_invoice_id = ?4,
            issue_date = ?5, due_date = ?6, service_date = ?7,
            ht_cents = ?8, vat_cents = ?9, ttc_cents = ?10, vat_mode = ?11, vat_code = ?12,
            notes = ?13, legal_mentions = ?14, purchase_order_number = ?15, updated_at = ?16
         WHERE id = ?17",
        params![
            input.kind,
            input.third_party_id,
            input.quote_id,
            input.parent_invoice_id,
            input.issue_date,
            input.due_date,
            input.service_date,
            ht,
            vat,
            ttc,
            input.vat_mode,
            vat_code,
            input.notes,
            if legal.is_empty() { None } else { Some(legal) },
            po,
            now,
            id,
        ],
    )?;
    conn.execute("DELETE FROM invoice_line WHERE invoice_id = ?1", params![id])?;
    insert_invoice_lines(conn, id, &lines)?;
    get_invoice(conn, id)
}

/// Corrige uniquement la date facture / compta (`issue_date`) — sans toucher
/// lignes, tiers, montants. Synchronise l’écriture VTE liée (`entry_date` /
/// `piece_date` / exercice) pour que la comptabilisation suive la pièce.
pub fn update_invoice_issue_date(
    conn: &Connection,
    id: i64,
    issue_date: &str,
) -> DbResult<Invoice> {
    let existing = get_invoice(conn, id)?;
    if existing.status == "cancelled" {
        return Err("Facture annulée — date non modifiable".into());
    }
    let date = issue_date.trim();
    if date.is_empty() {
        return Err(
            "Date facture / pièce requise (date figurant sur le document, pas la date d’import)"
                .into(),
        );
    }
    if NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() {
        return Err("Date facture / pièce invalide (attendu AAAA-MM-JJ)".into());
    }

    // Même stance que l’import : garantir un exercice ouvert couvrant la pièce.
    let fy_id = super::closing::ensure_open_fiscal_years_for_import(conn, date)?;

    // Recalcule l’échéance « 45 j fin de mois » seulement si elle était encore
    // au défaut dérivé de l’ancienne date (surcharge manuelle conservée).
    let due_date = match &existing.due_date {
        Some(prev) if default_due_date(&existing.issue_date).as_deref() == Some(prev.as_str()) => {
            default_due_date(date)
        }
        other => other.clone(),
    };

    let now = now_iso();
    conn.execute(
        "UPDATE invoice SET issue_date = ?1, due_date = ?2, updated_at = ?3 WHERE id = ?4",
        params![date, due_date, now, id],
    )?;

    if let Some(entry_id) = existing.entry_id {
        super::closing::assert_entry_fy_writable(conn, entry_id)?;
        conn.execute(
            "UPDATE entry SET entry_date = ?1, fiscal_year_id = ?2,
                piece_date = CASE WHEN status = 'posted' THEN ?1 ELSE piece_date END
             WHERE id = ?3",
            params![date, fy_id, entry_id],
        )?;
    }

    get_invoice(conn, id)
}

fn is_imported_invoice_row(inv: &Invoice) -> bool {
    inv.source == "import" || inv.document_import_id.is_some()
}

/// Message HITL stable — l’UI propose une confirmation explicite (pas de mute ledger).
pub const IMPORTED_INVOICE_HITL_RESYNC: &str = "HITL_RESYNC_VTE_REQUIS";

fn invoice_lines_ledger_fingerprint(lines: &[InvoiceLine]) -> Vec<(String, i64, i32, String, String)> {
    let mut out: Vec<_> = lines
        .iter()
        .map(|l| {
            (
                l.account_number.clone(),
                l.ht_cents,
                l.vat_rate_bp,
                l.vat_code.clone().unwrap_or_default(),
                l.label.clone(),
            )
        })
        .collect();
    out.sort();
    out
}

fn input_lines_ledger_fingerprint(
    lines: &[InvoiceLineInput],
) -> Vec<(String, i64, i32, String, String)> {
    let mut out: Vec<_> = lines
        .iter()
        .map(|l| {
            (
                l.account_number.clone(),
                l.ht_cents,
                l.vat_rate_bp,
                l.vat_code.clone().unwrap_or_default(),
                l.label.clone(),
            )
        })
        .collect();
    out.sort();
    out
}

/// True si tiers / kind / régime / montants / comptes changent (pas la seule date).
fn imported_invoice_needs_ledger_rebuild(
    existing: &Invoice,
    input: &CreateInvoiceInput,
    ht: i64,
    vat: i64,
    lines: &[InvoiceLineInput],
) -> bool {
    if existing.third_party_id != input.third_party_id {
        return true;
    }
    if existing.kind != input.kind {
        return true;
    }
    if existing.vat_mode != input.vat_mode {
        return true;
    }
    if existing.ht_cents != ht || existing.vat_cents != vat {
        return true;
    }
    invoice_lines_ledger_fingerprint(&existing.lines) != input_lines_ledger_fingerprint(lines)
}

fn status_after_imported_amount_edit(existing: &Invoice, new_ttc: i64) -> String {
    if matches!(existing.status.as_str(), "draft" | "cancelled") {
        return existing.status.clone();
    }
    if existing.paid_cents <= 0 {
        // Conserve issued / sent (pas de rétrogradation artificielle).
        return existing.status.clone();
    }
    if existing.paid_cents >= new_ttc {
        "paid".into()
    } else {
        "partially_paid".into()
    }
}

/// Corrige une facture **importée** même si payée : tiers, montants/TVA, dates,
/// classification (kind / régime / comptes).
///
/// Intégrité comptable :
/// - VTE **brouillon** → rebuild des lignes ;
/// - VTE **postée** + changement ledger → exige `confirm_ledger_resync` (HITL) :
///   contrepassation + nouvelle VTE postée (jamais de mute silencieux) ;
/// - changement de **date seule** → sync `entry_date` / `piece_date` (comme
///   [`update_invoice_issue_date`]) sans reverse.
pub fn update_imported_invoice(
    conn: &Connection,
    id: i64,
    input: &CreateInvoiceInput,
    confirm_ledger_resync: bool,
) -> DbResult<Invoice> {
    let existing = get_invoice(conn, id)?;
    if !is_imported_invoice_row(&existing) {
        return Err(
            "Correction réservée aux factures importées — utilisez Éditer / Dévalider pour le natif"
                .into(),
        );
    }
    if existing.status == "cancelled" {
        return Err("Facture annulée — non modifiable".into());
    }
    validate_invoice_kind(&input.kind)?;
    // Import : standard ou avoir seulement (pas acompte / solde improvisés).
    if !matches!(input.kind.as_str(), "standard" | "credit_note") {
        return Err("Type importé invalide (standard ou credit_note)".into());
    }
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne à la facture".into());
    }
    let date = input.issue_date.trim();
    if date.is_empty() {
        return Err(
            "Date facture / pièce requise (date figurant sur le document, pas la date d’import)"
                .into(),
        );
    }
    if NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() {
        return Err("Date facture / pièce invalide (attendu AAAA-MM-JJ)".into());
    }

    let (ht, vat, ttc, lines) = recompute_invoice_totals(&input.lines, &input.vat_mode);
    if ht <= 0 {
        return Err("Montant HT invalide".into());
    }
    if existing.paid_cents > ttc {
        return Err(format!(
            "TTC corrigé ({ttc} cts) inférieur aux encaissements ({}) — contrepasses / ajuste les paiements avant",
            existing.paid_cents
        )
        .into());
    }

    let needs_rebuild = imported_invoice_needs_ledger_rebuild(&existing, input, ht, vat, &lines);
    let date_changed = existing.issue_date != date;

    let entry_status: Option<String> = if let Some(entry_id) = existing.entry_id {
        Some(conn.query_row(
            "SELECT status FROM entry WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?)
    } else {
        None
    };

    if needs_rebuild && entry_status.as_deref() == Some("posted") && !confirm_ledger_resync {
        return Err(format!(
            "{IMPORTED_INVOICE_HITL_RESYNC} : écriture VTE postée — confirmez la contrepassation et le re-post (intégrité comptable ; pas de mute silencieux des soldes)"
        )
        .into());
    }

    let fy_id = super::closing::ensure_open_fiscal_years_for_import(conn, date)?;
    let due_date = match &input.due_date {
        Some(d) if !d.trim().is_empty() => Some(d.trim().to_string()),
        _ => match &existing.due_date {
            Some(prev)
                if default_due_date(&existing.issue_date).as_deref() == Some(prev.as_str()) =>
            {
                default_due_date(date)
            }
            other => other.clone(),
        },
    };
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    let vat_code = lines.iter().find_map(|l| l.vat_code.clone());
    let po = input
        .purchase_order_number
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let next_status = status_after_imported_amount_edit(&existing, ttc);
    let now = now_iso();

    let tx = conn.unchecked_transaction()?;

    tx.execute(
        "UPDATE invoice SET kind = ?1, third_party_id = ?2, parent_invoice_id = ?3,
            issue_date = ?4, due_date = ?5, service_date = ?6,
            ht_cents = ?7, vat_cents = ?8, ttc_cents = ?9, vat_mode = ?10, vat_code = ?11,
            notes = ?12, legal_mentions = ?13, purchase_order_number = ?14,
            status = ?15, updated_at = ?16
         WHERE id = ?17",
        params![
            input.kind,
            input.third_party_id,
            input.parent_invoice_id.or(existing.parent_invoice_id),
            date,
            due_date,
            input.service_date,
            ht,
            vat,
            ttc,
            input.vat_mode,
            vat_code,
            input.notes,
            if legal.is_empty() { None } else { Some(legal) },
            po,
            next_status,
            now,
            id,
        ],
    )?;
    tx.execute("DELETE FROM invoice_line WHERE invoice_id = ?1", params![id])?;
    insert_invoice_lines(&tx, id, &lines)?;

    match (existing.entry_id, entry_status.as_deref(), needs_rebuild) {
        (Some(entry_id), Some("posted"), true) => {
            super::closing::assert_entry_fy_writable(&tx, entry_id)?;
            let already_reversed: bool = tx
                .query_row(
                    "SELECT id FROM entry WHERE reversal_of_id = ?1",
                    params![entry_id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
                .is_some();
            if !already_reversed {
                ledger::reverse_entry(&tx, entry_id)?;
            }
            tx.execute(
                "UPDATE invoice SET entry_id = NULL WHERE id = ?1",
                params![id],
            )?;
            let draft = build_invoice_entry_draft(&tx, id)?;
            ledger::post_entry(&tx, draft.id)?;
        }
        (Some(entry_id), Some("draft"), true) => {
            super::closing::assert_entry_fy_writable(&tx, entry_id)?;
            let _ = build_invoice_entry_draft(&tx, id)?;
        }
        (Some(entry_id), Some("posted" | "draft"), false) if date_changed => {
            super::closing::assert_entry_fy_writable(&tx, entry_id)?;
            tx.execute(
                "UPDATE entry SET entry_date = ?1, fiscal_year_id = ?2,
                    piece_date = CASE WHEN status = 'posted' THEN ?1 ELSE piece_date END
                 WHERE id = ?3",
                params![date, fy_id, entry_id],
            )?;
        }
        (Some(entry_id), Some("draft"), false) => {
            // Rebuild léger pour coller piece_ref / label si besoin.
            let _ = entry_id;
            let _ = build_invoice_entry_draft(&tx, id)?;
        }
        (Some(_), Some(other), _) => {
            return Err(format!(
                "Écriture liée en statut « {other} » — correction refusée"
            )
            .into());
        }
        _ => {}
    }

    tx.commit()?;
    get_invoice(conn, id)
}

pub fn delete_invoice(conn: &Connection, id: i64) -> DbResult<()> {
    let existing = get_invoice(conn, id)?;
    if existing.status != "draft" {
        return Err("Seules les factures brouillon peuvent être supprimées".into());
    }
    if existing.number.is_some() {
        return Err(
            "Facture déjà numérotée — réémettez-la ou créez un avoir ; suppression interdite (intégrité de série)"
                .into(),
        );
    }
    if let Some(entry_id) = existing.entry_id {
        let status: String = conn.query_row(
            "SELECT status FROM entry WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?;
        if status == "posted" {
            return Err("Écriture validée liée — suppression interdite".into());
        }
        conn.execute(
            "UPDATE invoice SET entry_id = NULL WHERE id = ?1",
            params![id],
        )?;
        let _ = ledger::delete_draft(conn, entry_id);
    }
    let n = conn.execute("DELETE FROM invoice WHERE id = ?1", params![id])?;
    if n == 0 {
        return Err("Facture introuvable".into());
    }
    Ok(())
}

/// Remet une facture émise / envoyée en brouillon éditable (dévalidation).
///
/// Règles d’intégrité :
/// - refuse si paiement / affacturage enregistré ;
/// - refuse si acompte ou avoir enfant non annulé ;
/// - VTE **brouillon** : suppression ;
/// - VTE **postée** : contrepassation (jamais de mute / delete FEC) puis détachement ;
/// - conserve le numéro (`F…`) — pas de trou ni de réallocation.
pub fn unvalidate_invoice(conn: &Connection, id: i64) -> DbResult<Invoice> {
    let existing = get_invoice(conn, id)?;
    match existing.status.as_str() {
        "draft" => return Err("Facture déjà en brouillon".into()),
        "cancelled" => {
            return Err("Facture annulée — dévalidation impossible".into());
        }
        "partially_paid" | "paid" => {
            return Err(
                "Encaissement enregistré — contrepasses les écritures BQ / annule les paiements avant dévalidation"
                    .into(),
            );
        }
        "issued" | "sent" => {}
        other => {
            return Err(format!("Statut « {other} » non dévalidable").into());
        }
    }
    if existing.paid_cents != 0 {
        return Err(
            "Montant payé non nul — traitez les encaissements avant dévalidation".into(),
        );
    }
    let pay_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM payment WHERE invoice_id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    if pay_count > 0 {
        return Err(
            "Paiement(s) liés — contrepasses / retire les encaissements avant dévalidation"
                .into(),
        );
    }
    let child_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM invoice
         WHERE parent_invoice_id = ?1 AND status != 'cancelled'",
        params![id],
        |r| r.get(0),
    )?;
    if child_count > 0 {
        return Err(
            "Acompte(s) ou avoir(s) liés — traitez-les avant dévalidation".into(),
        );
    }

    let tx = conn.unchecked_transaction()?;
    if let Some(entry_id) = existing.entry_id {
        let status: String = tx.query_row(
            "SELECT status FROM entry WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?;
        match status.as_str() {
            "draft" => {
                tx.execute(
                    "UPDATE invoice SET entry_id = NULL WHERE id = ?1",
                    params![id],
                )?;
                ledger::delete_draft(&tx, entry_id)?;
            }
            "posted" => {
                let already_reversed: bool = tx
                    .query_row(
                        "SELECT id FROM entry WHERE reversal_of_id = ?1",
                        params![entry_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_some();
                if !already_reversed {
                    ledger::reverse_entry(&tx, entry_id)?;
                }
                tx.execute(
                    "UPDATE invoice SET entry_id = NULL WHERE id = ?1",
                    params![id],
                )?;
            }
            other => {
                return Err(format!(
                    "Écriture liée en statut « {other} » — dévalidation refusée"
                )
                .into());
            }
        }
    }

    let now = now_iso();
    tx.execute(
        "UPDATE invoice SET status = 'draft', entry_id = NULL,
            pdf_path = NULL, facturx_path = NULL,
            einvoice_status = 'local_only', updated_at = ?1
         WHERE id = ?2",
        params![now, id],
    )?;
    tx.commit()?;
    get_invoice(conn, id)
}

/// Émet la facture : réserve le numéro (`FAAAA-MMNN`) + statut issued + brouillon VTE.
///
/// Atomique : si le brouillon VTE échoue, numéro + statut `issued` sont annulés
/// (pas de facture numérotée orpheline sans écriture).
///
/// Réémission après [`unvalidate_invoice`] : conserve le numéro déjà attribué
/// et recrée uniquement le brouillon VTE.
pub fn issue_invoice(conn: &Connection, id: i64) -> DbResult<Invoice> {
    let existing = get_invoice(conn, id)?;
    if existing.status != "draft" {
        return Err("Seules les factures brouillon peuvent être émises".into());
    }
    if existing.lines.is_empty() {
        return Err("Facture sans lignes".into());
    }
    let tx = conn.unchecked_transaction()?;
    let now = now_iso();
    if existing.number.is_some() {
        // Réémission après dévalidation — numéro conservé (intégrité de série).
        tx.execute(
            "UPDATE invoice SET status = 'issued', updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
    } else {
        let seq = sequence_kind_for_invoice(&existing.kind);
        let number = allocate_document_number(&tx, seq, &existing.issue_date)?;
        tx.execute(
            "UPDATE invoice SET number = ?1, status = 'issued', updated_at = ?2 WHERE id = ?3",
            params![number, now, id],
        )?;
    }
    // Max automation : brouillon VTE dès l'émission (post humain ensuite)
    build_invoice_entry_draft(&tx, id)?;
    tx.commit()?;
    get_invoice(conn, id)
}

/// Numéro externe (logiciel tiers) pour une facture importée — ne consomme pas la série FACT.
fn resolve_external_invoice_number(
    conn: &Connection,
    piece_ref: &str,
    document_import_id: i64,
) -> DbResult<String> {
    let base = piece_ref.trim();
    let candidate = if base.is_empty() {
        format!("IMP-{document_import_id}")
    } else {
        base.to_string()
    };
    let taken: bool = conn
        .query_row(
            "SELECT 1 FROM invoice WHERE number = ?1 LIMIT 1",
            params![candidate],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !taken {
        return Ok(candidate);
    }
    let alt = format!("{candidate}·imp{document_import_id}");
    let alt_taken: bool = conn
        .query_row(
            "SELECT 1 FROM invoice WHERE number = ?1 LIMIT 1",
            params![alt],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if alt_taken {
        return Err(format!(
            "Numéro de facture « {candidate} » déjà utilisé — renommez la pièce"
        )
        .into());
    }
    Ok(alt)
}

/// Numéro externe (logiciel tiers) pour un devis importé — ne consomme pas la série DEV.
fn resolve_external_quote_number(
    conn: &Connection,
    piece_ref: &str,
    document_import_id: i64,
) -> DbResult<String> {
    let base = piece_ref.trim();
    let candidate = if base.is_empty() {
        format!("IMP-D-{document_import_id}")
    } else {
        base.to_string()
    };
    let taken: bool = conn
        .query_row(
            "SELECT 1 FROM quote WHERE number = ?1 LIMIT 1",
            params![candidate],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !taken {
        return Ok(candidate);
    }
    let alt = format!("{candidate}·imp{document_import_id}");
    let alt_taken: bool = conn
        .query_row(
            "SELECT 1 FROM quote WHERE number = ?1 LIMIT 1",
            params![alt],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if alt_taken {
        return Err(format!(
            "Numéro de devis « {candidate} » déjà utilisé — renommez la pièce"
        )
        .into());
    }
    Ok(alt)
}

/// Crée un devis **envoyé** depuis un import document (pas d’écriture comptable).
/// Conserve le numéro externe (`piece_ref`) — pas d’allocation série DEV.
pub fn create_imported_quote(
    conn: &Connection,
    document_import_id: i64,
    third_party_id: i64,
    issue_date: &str,
    piece_ref: &str,
    label: &str,
    ht_cents: i64,
    vat_cents: i64,
    rate_bp: i32,
    vat_mode: &str,
    vat_code: &str,
    ht_account: &str,
    pdf_path: Option<&str>,
) -> DbResult<Quote> {
    ensure_customer(conn, third_party_id)?;
    validate_vat_mode(vat_mode)?;
    if ht_cents <= 0 {
        return Err("Montant HT invalide pour le devis importé".into());
    }
    // Idempotence : un même import ne crée qu’un devis.
    if let Some(existing_id) = conn
        .query_row(
            "SELECT id FROM quote WHERE document_import_id = ?1 LIMIT 1",
            params![document_import_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        return get_quote(conn, existing_id);
    }
    let vat = if vat_mode == "normale" {
        vat_cents.max(0)
    } else {
        0
    };
    let ttc = ht_cents + vat;
    let number = resolve_external_quote_number(conn, piece_ref, document_import_id)?;
    let account = if ht_account.trim().is_empty() {
        "706".to_string()
    } else {
        ht_account.trim().to_string()
    };
    let line_label = {
        let t = label.trim();
        if t.is_empty() {
            format!("Import {number}")
        } else {
            t.to_string()
        }
    };
    let notes = format!("Import document #{document_import_id}");
    let legal = legal_mentions_for(vat_mode);
    let now = now_iso();
    let vat_code_opt = if vat_code.trim().is_empty() {
        None
    } else {
        Some(vat_code.trim().to_string())
    };
    let line_vat_code = vat_code_opt.clone();
    conn.execute(
        "INSERT INTO quote(
            number, third_party_id, status, issue_date, valid_until, currency,
            ht_cents, vat_cents, ttc_cents, vat_mode, notes, legal_mentions,
            created_at, updated_at, source, document_import_id, pdf_path
         ) VALUES (?1, ?2, 'sent', ?3, NULL, 'EUR', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10,
            'import', ?11, ?12)",
        params![
            number,
            third_party_id,
            issue_date,
            ht_cents,
            vat,
            ttc,
            vat_mode,
            notes,
            if legal.is_empty() { None } else { Some(legal) },
            now,
            document_import_id,
            pdf_path,
        ],
    )?;
    let id = conn.last_insert_rowid();
    let line = QuoteLineInput {
        label: line_label,
        description: Some("Devis client importé (autre logiciel)".into()),
        quantity_milli: 1000,
        unit: "u".into(),
        unit_price_cents: ht_cents,
        ht_cents,
        vat_rate_bp: rate_bp.max(0),
        vat_code: line_vat_code,
        account_number: account,
    };
    insert_quote_lines(conn, id, &[(line, ht_cents)])?;
    get_quote(conn, id)
}


/* ——— Commandes clients (Commercial → Commandes) ——— */

fn order_line_from_quote_input(line: &CustomerOrderLineInput) -> QuoteLineInput {
    QuoteLineInput {
        label: line.label.clone(),
        description: line.description.clone(),
        quantity_milli: line.quantity_milli,
        unit: line.unit.clone(),
        unit_price_cents: line.unit_price_cents,
        ht_cents: line.ht_cents,
        vat_rate_bp: line.vat_rate_bp,
        vat_code: line.vat_code.clone(),
        account_number: line.account_number.clone(),
    }
}

fn recompute_order_totals(
    lines: &[CustomerOrderLineInput],
    vat_mode: &str,
) -> (i64, i64, i64, Vec<(CustomerOrderLineInput, i64)>) {
    let quote_lines: Vec<QuoteLineInput> = lines.iter().map(order_line_from_quote_input).collect();
    let (ht, vat, ttc, computed) = recompute_quote_totals(&quote_lines, vat_mode);
    let mapped = computed
        .into_iter()
        .map(|(ql, v)| {
            (
                CustomerOrderLineInput {
                    label: ql.label,
                    description: ql.description,
                    quantity_milli: ql.quantity_milli,
                    unit: ql.unit,
                    unit_price_cents: ql.unit_price_cents,
                    ht_cents: ql.ht_cents,
                    vat_rate_bp: ql.vat_rate_bp,
                    vat_code: ql.vat_code,
                    account_number: ql.account_number,
                },
                v,
            )
        })
        .collect();
    (ht, vat, ttc, mapped)
}

fn map_order_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CustomerOrder> {
    Ok(CustomerOrder {
        id: r.get(0)?,
        number: r.get(1)?,
        third_party_id: r.get(2)?,
        third_party_code: r.get(3)?,
        third_party_name: r.get(4)?,
        status: r.get(5)?,
        issue_date: r.get(6)?,
        currency: r.get(7)?,
        ht_cents: r.get(8)?,
        vat_cents: r.get(9)?,
        ttc_cents: r.get(10)?,
        vat_mode: r.get(11)?,
        notes: r.get(12)?,
        legal_mentions: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
        source: r
            .get::<_, Option<String>>(16)?
            .unwrap_or_else(|| "native".into()),
        document_import_id: r.get(17)?,
        pdf_path: r.get(18)?,
        invoice_id: r.get(19)?,
        lines: Vec::new(),
    })
}

fn load_order_lines(conn: &Connection, order_id: i64) -> DbResult<Vec<CustomerOrderLine>> {
    let mut stmt = conn.prepare(
        "SELECT id, order_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number
         FROM customer_order_line WHERE order_id = ?1 ORDER BY line_no",
    )?;
    let rows = stmt.query_map(params![order_id], |r| {
        Ok(CustomerOrderLine {
            id: r.get(0)?,
            order_id: r.get(1)?,
            line_no: r.get(2)?,
            label: r.get(3)?,
            description: r.get(4)?,
            quantity_milli: r.get(5)?,
            unit: r.get(6)?,
            unit_price_cents: r.get(7)?,
            ht_cents: r.get(8)?,
            vat_rate_bp: r.get(9)?,
            vat_code: r.get(10)?,
            account_number: r.get(11)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

fn get_order_header(conn: &Connection, id: i64) -> DbResult<CustomerOrder> {
    conn.query_row(
        "SELECT o.id, o.number, o.third_party_id, tp.code, tp.name, o.status,
                o.issue_date, o.currency, o.ht_cents, o.vat_cents, o.ttc_cents,
                o.vat_mode, o.notes, o.legal_mentions, o.created_at, o.updated_at,
                o.source, o.document_import_id, o.pdf_path, o.invoice_id
         FROM customer_order o
         JOIN third_party tp ON tp.id = o.third_party_id
         WHERE o.id = ?1",
        params![id],
        map_order_row,
    )
    .map_err(|_| "Commande introuvable".into())
}

pub fn get_customer_order(conn: &Connection, id: i64) -> DbResult<CustomerOrder> {
    let mut o = get_order_header(conn, id)?;
    o.lines = load_order_lines(conn, id)?;
    Ok(o)
}

pub fn list_customer_orders(conn: &Connection) -> DbResult<Vec<CustomerOrder>> {
    let mut stmt = conn.prepare(
        "SELECT o.id, o.number, o.third_party_id, tp.code, tp.name, o.status,
                o.issue_date, o.currency, o.ht_cents, o.vat_cents, o.ttc_cents,
                o.vat_mode, o.notes, o.legal_mentions, o.created_at, o.updated_at,
                o.source, o.document_import_id, o.pdf_path, o.invoice_id
         FROM customer_order o
         JOIN third_party tp ON tp.id = o.third_party_id
         ORDER BY o.issue_date DESC, o.id DESC",
    )?;
    let rows = stmt.query_map([], map_order_row)?;
    let mut out = Vec::new();
    for row in rows {
        let mut o = row?;
        o.lines = load_order_lines(conn, o.id)?;
        out.push(o);
    }
    Ok(out)
}

fn insert_order_lines(
    conn: &Connection,
    order_id: i64,
    lines: &[(CustomerOrderLineInput, i64)],
) -> DbResult<()> {
    for (i, (line, _)) in lines.iter().enumerate() {
        let label = line.label.trim();
        if label.is_empty() {
            return Err("Titre de ligne requis".into());
        }
        if line.quantity_milli <= 0 {
            return Err("Quantité invalide".into());
        }
        let account = if line.account_number.trim().is_empty() {
            "706"
        } else {
            line.account_number.trim()
        };
        let description = normalize_description(&line.description);
        conn.execute(
            "INSERT INTO customer_order_line(
                order_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                order_id,
                (i + 1) as i32,
                label,
                description,
                line.quantity_milli,
                if line.unit.trim().is_empty() {
                    "u"
                } else {
                    line.unit.trim()
                },
                line.unit_price_cents,
                line.ht_cents,
                line.vat_rate_bp,
                line.vat_code,
                account,
            ],
        )?;
    }
    Ok(())
}

pub fn create_customer_order(
    conn: &Connection,
    input: &CreateCustomerOrderInput,
) -> DbResult<CustomerOrder> {
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne à la commande".into());
    }
    let number = allocate_document_number(conn, "CMD", &input.issue_date)?;
    let (ht, vat, ttc, lines) = recompute_order_totals(&input.lines, &input.vat_mode);
    let now = now_iso();
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    conn.execute(
        "INSERT INTO customer_order(
            number, third_party_id, status, issue_date, currency,
            ht_cents, vat_cents, ttc_cents, vat_mode, notes, legal_mentions,
            created_at, updated_at
         ) VALUES (?1, ?2, 'draft', ?3, 'EUR', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
        params![
            number,
            input.third_party_id,
            input.issue_date,
            ht,
            vat,
            ttc,
            input.vat_mode,
            input.notes,
            if legal.is_empty() { None } else { Some(legal) },
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    insert_order_lines(conn, id, &lines)?;
    get_customer_order(conn, id)
}

pub fn update_customer_order(
    conn: &Connection,
    id: i64,
    input: &CreateCustomerOrderInput,
) -> DbResult<CustomerOrder> {
    let existing = get_order_header(conn, id)?;
    if existing.invoice_id.is_some() {
        return Err(
            "Commande déjà facturée : non modifiable (ouvrez la facture liée)".into(),
        );
    }
    if existing.status != "draft" && existing.status != "sent" {
        return Err(
            "Seules les commandes brouillon ou envoyées restent modifiables (lignes / montants)"
                .into(),
        );
    }
    ensure_customer(conn, input.third_party_id)?;
    validate_vat_mode(&input.vat_mode)?;
    if input.lines.is_empty() {
        return Err("Ajoutez au moins une ligne à la commande".into());
    }
    let (ht, vat, ttc, lines) = recompute_order_totals(&input.lines, &input.vat_mode);
    let now = now_iso();
    let legal = input
        .legal_mentions
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| legal_mentions_for(&input.vat_mode));
    conn.execute(
        "UPDATE customer_order SET third_party_id = ?1, issue_date = ?2,
            ht_cents = ?3, vat_cents = ?4, ttc_cents = ?5, vat_mode = ?6,
            notes = ?7, legal_mentions = ?8, updated_at = ?9
         WHERE id = ?10",
        params![
            input.third_party_id,
            input.issue_date,
            ht,
            vat,
            ttc,
            input.vat_mode,
            input.notes,
            if legal.is_empty() { None } else { Some(legal) },
            now,
            id,
        ],
    )?;
    conn.execute(
        "DELETE FROM customer_order_line WHERE order_id = ?1",
        params![id],
    )?;
    insert_order_lines(conn, id, &lines)?;
    get_customer_order(conn, id)
}

pub fn set_customer_order_status(
    conn: &Connection,
    id: i64,
    status: &str,
) -> DbResult<CustomerOrder> {
    if !ORDER_STATUSES.contains(&status) {
        return Err("Statut de commande invalide".into());
    }
    let existing = get_order_header(conn, id)?;
    if existing.invoice_id.is_some() {
        return Err(
            "Commande déjà facturée : statut verrouillé (utilisez la facture / un avoir)"
                .into(),
        );
    }
    let allowed = match existing.status.as_str() {
        "draft" => matches!(status, "sent" | "confirmed" | "cancelled"),
        "sent" => matches!(status, "confirmed" | "cancelled" | "draft"),
        "confirmed" => matches!(status, "cancelled"),
        "cancelled" => false,
        _ => false,
    };
    if !allowed {
        return Err(format!(
            "Transition de statut interdite : {} → {}",
            existing.status, status
        )
        .into());
    }
    conn.execute(
        "UPDATE customer_order SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![status, now_iso(), id],
    )?;
    get_customer_order(conn, id)
}

pub fn delete_customer_order(conn: &Connection, id: i64) -> DbResult<()> {
    let existing = get_order_header(conn, id)?;
    if existing.status != "draft" {
        return Err("Seules les commandes brouillon peuvent être supprimées".into());
    }
    let n = conn.execute("DELETE FROM customer_order WHERE id = ?1", params![id])?;
    if n == 0 {
        return Err("Commande introuvable".into());
    }
    Ok(())
}

fn resolve_external_order_number(
    conn: &Connection,
    piece_ref: &str,
    document_import_id: i64,
) -> DbResult<String> {
    let base = piece_ref.trim();
    let candidate = if base.is_empty() {
        format!("IMP-C-{document_import_id}")
    } else {
        base.to_string()
    };
    let taken: bool = conn
        .query_row(
            "SELECT 1 FROM customer_order WHERE number = ?1 LIMIT 1",
            params![candidate],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !taken {
        return Ok(candidate);
    }
    let alt = format!("{candidate}·imp{document_import_id}");
    let alt_taken: bool = conn
        .query_row(
            "SELECT 1 FROM customer_order WHERE number = ?1 LIMIT 1",
            params![alt],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if alt_taken {
        return Err(format!(
            "Numéro de commande « {candidate} » déjà utilisé — renommez la pièce"
        )
        .into());
    }
    Ok(alt)
}

/// Crée une commande **confirmée** depuis un import document (pas d’écriture).
/// Conserve le numéro externe (`piece_ref`) — pas d’allocation série CMD.
pub fn create_imported_order(
    conn: &Connection,
    document_import_id: i64,
    third_party_id: i64,
    issue_date: &str,
    piece_ref: &str,
    label: &str,
    ht_cents: i64,
    vat_cents: i64,
    rate_bp: i32,
    vat_mode: &str,
    vat_code: &str,
    ht_account: &str,
    pdf_path: Option<&str>,
) -> DbResult<CustomerOrder> {
    ensure_customer(conn, third_party_id)?;
    validate_vat_mode(vat_mode)?;
    if ht_cents <= 0 {
        return Err("Montant HT invalide pour la commande importée".into());
    }
    if let Some(existing_id) = conn
        .query_row(
            "SELECT id FROM customer_order WHERE document_import_id = ?1 LIMIT 1",
            params![document_import_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        return get_customer_order(conn, existing_id);
    }
    let vat = if vat_mode == "normale" {
        vat_cents.max(0)
    } else {
        0
    };
    let ttc = ht_cents + vat;
    let number = resolve_external_order_number(conn, piece_ref, document_import_id)?;
    let account = if ht_account.trim().is_empty() {
        "706".to_string()
    } else {
        ht_account.trim().to_string()
    };
    let line_label = {
        let t = label.trim();
        if t.is_empty() {
            format!("Import {number}")
        } else {
            t.to_string()
        }
    };
    let notes = format!("Import document #{document_import_id}");
    let legal = legal_mentions_for(vat_mode);
    let now = now_iso();
    let vat_code_opt = if vat_code.trim().is_empty() {
        None
    } else {
        Some(vat_code.trim().to_string())
    };
    let line_vat_code = vat_code_opt.clone();
    conn.execute(
        "INSERT INTO customer_order(
            number, third_party_id, status, issue_date, currency,
            ht_cents, vat_cents, ttc_cents, vat_mode, notes, legal_mentions,
            created_at, updated_at, source, document_import_id, pdf_path
         ) VALUES (?1, ?2, 'confirmed', ?3, 'EUR', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10,
            'import', ?11, ?12)",
        params![
            number,
            third_party_id,
            issue_date,
            ht_cents,
            vat,
            ttc,
            vat_mode,
            notes,
            if legal.is_empty() { None } else { Some(legal) },
            now,
            document_import_id,
            pdf_path,
        ],
    )?;
    let id = conn.last_insert_rowid();
    let line = CustomerOrderLineInput {
        label: line_label,
        description: Some("Commande client importée (autre logiciel)".into()),
        quantity_milli: 1000,
        unit: "u".into(),
        unit_price_cents: ht_cents,
        ht_cents,
        vat_rate_bp: rate_bp.max(0),
        vat_code: line_vat_code,
        account_number: account,
    };
    insert_order_lines(conn, id, &[(line, ht_cents)])?;
    get_customer_order(conn, id)
}

pub fn export_customer_order_pdf(
    conn: &Connection,
    order_id: i64,
    path: &Path,
) -> DbResult<()> {
    let order = get_customer_order(conn, order_id)?;
    let org = crate::db::load_organization(conn)?;
    let client = load_party(conn, order.third_party_id)?;

    let meta = vec![
        ("Numéro de commande", order.number.clone()),
        ("Date d'émission", format_date_fr(&order.issue_date)),
    ];

    let lines: Vec<PdfLineView<'_>> = order
        .lines
        .iter()
        .map(|l| PdfLineView {
            label: &l.label,
            description: l.description.as_deref(),
            quantity_milli: l.quantity_milli,
            unit_price_cents: l.unit_price_cents,
            ht_cents: l.ht_cents,
            vat_rate_bp: l.vat_rate_bp,
        })
        .collect();

    let footer_left = commercial_footer_left(&org);
    let org_email = org.email.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let spec = CommercialPdf {
        title: "Commande",
        number: &order.number,
        meta,
        org: &org,
        org_email,
        client: &client,
        lines,
        ht_cents: order.ht_cents,
        vat_cents: order.vat_cents,
        ttc_cents: order.ttc_cents,
        notes: order.notes.as_deref(),
        legal_mentions: order.legal_mentions.as_deref(),
        footer_left,
    };
    render_commercial_pdf("SasCompta Commande", &spec, path)
}


/// Crée une facture **émise** liée à une écriture VTE déjà produite par l’import client.
/// Conserve le numéro externe (`piece_ref`) — pas d’allocation série FACT, pas de 2ᵉ VTE.
/// Si `is_credit_note`, kind = `credit_note` (sans `parent_invoice_id` : l’import n’offre pas
/// encore le lien facture d’origine — l’écriture VTE est déjà inversée par documents).
pub fn create_imported_customer_invoice(
    conn: &Connection,
    document_import_id: i64,
    third_party_id: i64,
    entry_id: i64,
    issue_date: &str,
    piece_ref: &str,
    label: &str,
    ht_cents: i64,
    vat_cents: i64,
    rate_bp: i32,
    vat_mode: &str,
    vat_code: &str,
    ht_account: &str,
    pdf_path: Option<&str>,
    is_credit_note: bool,
) -> DbResult<Invoice> {
    ensure_customer(conn, third_party_id)?;
    validate_vat_mode(vat_mode)?;
    if ht_cents <= 0 {
        return Err("Montant HT invalide pour la facture importée".into());
    }
    let vat = vat_cents.max(0);
    let ttc = ht_cents + vat;
    let number = resolve_external_invoice_number(conn, piece_ref, document_import_id)?;
    let account = if ht_account.trim().is_empty() {
        "706".to_string()
    } else {
        ht_account.trim().to_string()
    };
    let line_label = {
        let t = label.trim();
        if t.is_empty() {
            format!("Import {number}")
        } else {
            t.to_string()
        }
    };
    let kind = if is_credit_note {
        "credit_note"
    } else {
        "standard"
    };
    let notes = if is_credit_note {
        format!("Import avoir #{document_import_id}")
    } else {
        format!("Import document #{document_import_id}")
    };
    let legal = legal_mentions_for(vat_mode);
    let now = now_iso();
    let vat_code_opt = if vat_code.trim().is_empty() {
        None
    } else {
        Some(vat_code.trim().to_string())
    };
    let line_vat_code = vat_code_opt.clone();
    let line_description = if is_credit_note {
        "Avoir client importé (autre logiciel)"
    } else {
        "Facture client importée (autre logiciel)"
    };
    conn.execute(
        "INSERT INTO invoice(
            number, kind, third_party_id, quote_id, parent_invoice_id, status,
            issue_date, due_date, service_date, ht_cents, vat_cents, ttc_cents, paid_cents,
            vat_mode, vat_code, notes, legal_mentions, entry_id, pdf_path,
            created_at, updated_at, source, document_import_id
         ) VALUES (?1, ?2, ?3, NULL, NULL, 'issued', ?4, NULL, NULL, ?5, ?6, ?7, 0,
            ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14, 'import', ?15)",
        params![
            number,
            kind,
            third_party_id,
            issue_date,
            ht_cents,
            vat,
            ttc,
            vat_mode,
            vat_code_opt,
            notes,
            if legal.is_empty() { None } else { Some(legal) },
            entry_id,
            pdf_path,
            now,
            document_import_id,
        ],
    )?;
    let id = conn.last_insert_rowid();
    let line = InvoiceLineInput {
        label: line_label,
        description: Some(line_description.into()),
        quantity_milli: 1000,
        unit: "u".into(),
        unit_price_cents: ht_cents,
        ht_cents,
        vat_rate_bp: rate_bp.max(0),
        vat_code: line_vat_code,
        account_number: account,
        analytic_code: None,
    };
    insert_invoice_lines(conn, id, &[line])?;
    get_invoice(conn, id)
}

/// Avoir brouillon inversant une facture émise (numéro AVO à l'émission).
pub fn create_credit_note(conn: &Connection, invoice_id: i64) -> DbResult<Invoice> {
    let src = get_invoice(conn, invoice_id)?;
    if !matches!(src.status.as_str(), "issued" | "sent" | "partially_paid" | "paid") {
        return Err("L'avoir nécessite une facture déjà émise".into());
    }
    if src.kind == "credit_note" {
        return Err("Impossible de créer un avoir sur un avoir".into());
    }
    let lines: Vec<InvoiceLineInput> = src
        .lines
        .iter()
        .map(|l| InvoiceLineInput {
            label: format!("Avoir — {}", l.label),
            description: l.description.clone(),
            quantity_milli: l.quantity_milli,
            unit: l.unit.clone(),
            unit_price_cents: l.unit_price_cents,
            ht_cents: l.ht_cents,
            vat_rate_bp: l.vat_rate_bp,
            vat_code: l.vat_code.clone(),
            account_number: l.account_number.clone(),
            analytic_code: l.analytic_code.clone(),
        })
        .collect();
    let input = CreateInvoiceInput {
        kind: "credit_note".into(),
        third_party_id: src.third_party_id,
        quote_id: None,
        parent_invoice_id: Some(src.id),
        issue_date: src.issue_date.clone(),
        due_date: None,
        service_date: src.service_date.clone(),
        vat_mode: src.vat_mode.clone(),
        notes: Some(format!(
            "Avoir sur {}",
            src.number.as_deref().unwrap_or(&format!("#{}", src.id))
        )),
        legal_mentions: src.legal_mentions.clone(),
        purchase_order_number: src.purchase_order_number.clone(),
        lines,
    };
    create_invoice(conn, &input)
}

/// Acompte brouillon lié à une facture marché (compte 4191 par défaut).
pub fn create_deposit_invoice(
    conn: &Connection,
    parent_invoice_id: i64,
    amount_ht_cents: i64,
    vat_rate_bp: i32,
    vat_code: Option<String>,
) -> DbResult<Invoice> {
    let parent = get_invoice(conn, parent_invoice_id)?;
    if parent.kind == "credit_note" {
        return Err("Pas d'acompte sur un avoir".into());
    }
    if amount_ht_cents <= 0 {
        return Err("Montant d'acompte invalide".into());
    }
    let input = CreateInvoiceInput {
        kind: "deposit".into(),
        third_party_id: parent.third_party_id,
        quote_id: parent.quote_id,
        parent_invoice_id: Some(parent.id),
        issue_date: parent.issue_date.clone(),
        due_date: parent.due_date.clone(),
        service_date: None,
        vat_mode: parent.vat_mode.clone(),
        notes: Some(format!(
            "Acompte sur {}",
            parent.number.as_deref().unwrap_or(&format!("#{}", parent.id))
        )),
        legal_mentions: parent.legal_mentions.clone(),
        purchase_order_number: parent.purchase_order_number.clone(),
        lines: vec![InvoiceLineInput {
            label: "Acompte".into(),
            description: None,
            quantity_milli: 1000,
            unit: "u".into(),
            unit_price_cents: amount_ht_cents,
            ht_cents: amount_ht_cents,
            vat_rate_bp,
            vat_code,
            account_number: default_account_for_kind("deposit").into(),
            analytic_code: None,
        }],
    };
    create_invoice(conn, &input)
}

/// Conversion devis accepté → facture brouillon (numéro réservé à l'émission).
pub fn convert_quote_to_invoice(conn: &Connection, quote_id: i64) -> DbResult<Invoice> {
    // Idempotence d'abord : un devis déjà converti renvoie la facture liée.
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM invoice WHERE quote_id = ?1 LIMIT 1",
            params![quote_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return get_invoice(conn, id);
    }
    let quote = get_quote(conn, quote_id)?;
    if quote.status != "accepted" {
        return Err("Seuls les devis acceptés peuvent être transformés en facture".into());
    }
    let now = now_iso();
    // Échéance par défaut : 45 j fin de mois (sinon relances silencieusement absentes).
    let due_date = default_due_date(&quote.issue_date);
    conn.execute(
        "INSERT INTO invoice(
            number, kind, third_party_id, quote_id, status, issue_date, due_date,
            ht_cents, vat_cents, ttc_cents, paid_cents, vat_mode, notes, legal_mentions,
            created_at, updated_at
         ) VALUES (NULL, 'standard', ?1, ?2, 'draft', ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?10, ?11, ?11)",
        params![
            quote.third_party_id,
            quote_id,
            quote.issue_date,
            due_date,
            quote.ht_cents,
            quote.vat_cents,
            quote.ttc_cents,
            quote.vat_mode,
            quote.notes,
            quote.legal_mentions,
            now,
        ],
    )?;
    let invoice_id = conn.last_insert_rowid();
    for line in &quote.lines {
        conn.execute(
            "INSERT INTO invoice_line(
                invoice_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                invoice_id,
                line.line_no,
                line.label,
                line.description,
                line.quantity_milli,
                line.unit,
                line.unit_price_cents,
                line.ht_cents,
                line.vat_rate_bp,
                line.vat_code,
                line.account_number,
            ],
        )?;
    }
    conn.execute(
        "UPDATE quote SET status = 'invoiced', updated_at = ?1 WHERE id = ?2",
        params![now, quote_id],
    )?;
    get_invoice(conn, invoice_id)
}

/// Conversion commande confirmée → facture brouillon (sans re-saisie des lignes).
pub fn convert_order_to_invoice(conn: &Connection, order_id: i64) -> DbResult<Invoice> {
    // Idempotence : commande déjà convertie → facture liée.
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM invoice WHERE customer_order_id = ?1 LIMIT 1",
            params![order_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return get_invoice(conn, id);
    }
    let order = get_customer_order(conn, order_id)?;
    if let Some(inv_id) = order.invoice_id {
        return get_invoice(conn, inv_id);
    }
    if order.status != "confirmed" {
        return Err(
            "Seules les commandes confirmées peuvent être transformées en facture".into(),
        );
    }
    if order.lines.is_empty() {
        return Err("Commande sans lignes".into());
    }
    let now = now_iso();
    let due_date = default_due_date(&order.issue_date);
    let po_number = Some(order.number.clone());
    conn.execute(
        "INSERT INTO invoice(
            number, kind, third_party_id, quote_id, customer_order_id, status, issue_date, due_date,
            ht_cents, vat_cents, ttc_cents, paid_cents, vat_mode, notes, legal_mentions,
            purchase_order_number, created_at, updated_at
         ) VALUES (NULL, 'standard', ?1, NULL, ?2, 'draft', ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?10, ?11, ?12, ?12)",
        params![
            order.third_party_id,
            order_id,
            order.issue_date,
            due_date,
            order.ht_cents,
            order.vat_cents,
            order.ttc_cents,
            order.vat_mode,
            order.notes,
            order.legal_mentions,
            po_number,
            now,
        ],
    )?;
    let invoice_id = conn.last_insert_rowid();
    for line in &order.lines {
        conn.execute(
            "INSERT INTO invoice_line(
                invoice_id, line_no, label, description, quantity_milli, unit, unit_price_cents,
                ht_cents, vat_rate_bp, vat_code, account_number
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                invoice_id,
                line.line_no,
                line.label,
                line.description,
                line.quantity_milli,
                line.unit,
                line.unit_price_cents,
                line.ht_cents,
                line.vat_rate_bp,
                line.vat_code,
                line.account_number,
            ],
        )?;
    }
    conn.execute(
        "UPDATE customer_order SET invoice_id = ?1, updated_at = ?2 WHERE id = ?3",
        params![invoice_id, now, order_id],
    )?;
    get_invoice(conn, invoice_id)
}

/// Construit (ou remplace) un brouillon VTE lié à la facture — jamais de double post.
pub fn build_invoice_entry_draft(conn: &Connection, invoice_id: i64) -> DbResult<Entry> {
    let inv = get_invoice(conn, invoice_id)?;
    if !INVOICE_KINDS.contains(&inv.kind.as_str()) {
        return Err("Type de facture inconnu".into());
    }
    if matches!(inv.status.as_str(), "cancelled") {
        return Err("Facture annulée : pas d'écriture".into());
    }
    if inv.lines.is_empty() {
        return Err("Facture sans lignes".into());
    }

    let piece = inv
        .number
        .clone()
        .unwrap_or_else(|| format!("FAC-DRAFT-{}", inv.id));
    let label = format!("Vente {piece}");
    let lines = build_vte_lines_from_invoice(&inv)?;
    let input = CreateEntryInput {
        journal_code: "VTE".into(),
        entry_date: inv.issue_date.clone(),
        piece_ref: piece,
        label,
        lines,
    };

    // Idempotence : postée → refus ; draft existant → remplace les lignes (pas de double)
    if let Some(entry_id) = inv.entry_id {
        let status: String = conn.query_row(
            "SELECT status FROM entry WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?;
        if status == "posted" {
            return Err(
                "Écriture déjà validée — proposez un avoir / contrepassation, ne mutez pas"
                    .into(),
            );
        }
        let entry = ledger::update_draft(conn, entry_id, &input)?;
        conn.execute(
            "UPDATE invoice SET updated_at = ?1 WHERE id = ?2",
            params![now_iso(), invoice_id],
        )?;
        return Ok(entry);
    }

    let entry = ledger::create_draft(conn, &input)?;
    conn.execute(
        "UPDATE invoice SET entry_id = ?1, updated_at = ?2 WHERE id = ?3",
        params![entry.id, now_iso(), invoice_id],
    )?;
    Ok(entry)
}

fn is_reverse_vat_code(code: &str) -> bool {
    let c = code.trim();
    c.ends_with('R') || matches!(c, "T20R" | "T10R" | "T55R")
}

fn build_vte_lines_from_invoice(inv: &Invoice) -> DbResult<Vec<EntryLineInput>> {
    let reverse = inv.kind == "credit_note";
    let mut lines = Vec::new();
    let mut ht_sum = 0i64;
    let header_reverse = inv
        .vat_code
        .as_deref()
        .map(is_reverse_vat_code)
        .unwrap_or(false);
    let lines_reverse = inv
        .lines
        .iter()
        .any(|l| l.vat_code.as_deref().map(is_reverse_vat_code).unwrap_or(false));
    // Autoliquidation chantier / sans / code reverse : jamais de 44571 (TVA collectée).
    let post_collected_vat = inv.vat_mode == "normale" && !header_reverse && !lines_reverse;
    for l in &inv.lines {
        ht_sum += l.ht_cents;
        let account = if inv.kind == "deposit" && l.account_number.starts_with('7') {
            default_account_for_kind("deposit").to_string()
        } else {
            l.account_number.clone()
        };
        // Vente : crédit produit / 4191 ; avoir : débit (sens inverse)
        let (debit, credit) = if reverse {
            (l.ht_cents, 0)
        } else {
            (0, l.ht_cents)
        };
        lines.push(EntryLineInput {
            account_number: account,
            label: Some(l.label.clone()),
            debit_cents: debit,
            credit_cents: credit,
            vat_code: l.vat_code.clone(),
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        });
    }
    let vat = inv.vat_cents;
    let ttc = if post_collected_vat {
        ht_sum + vat
    } else {
        ht_sum // sans / autoliquidation chantier
    };
    if post_collected_vat && vat > 0 {
        let (debit, credit) = if reverse { (vat, 0) } else { (0, vat) };
        lines.push(EntryLineInput {
            account_number: "44571".into(),
            label: Some(if reverse {
                "TVA collectée (avoir)".into()
            } else {
                "TVA collectée".into()
            }),
            debit_cents: debit,
            credit_cents: credit,
            vat_code: inv.vat_code.clone().or_else(|| {
                inv.lines.iter().find_map(|l| l.vat_code.clone())
            }),
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        });
    }
    // Client 411 : débit TTC en vente, crédit TTC en avoir
    let (debit, credit) = if reverse { (0, ttc) } else { (ttc, 0) };
    lines.push(EntryLineInput {
        account_number: "411".into(),
        label: Some(format!("Client {}", inv.third_party_code)),
        debit_cents: debit,
        credit_cents: credit,
        vat_code: None,
        third_party_id: Some(inv.third_party_id),
        comp_aux_type: Some("client".into()),
        comp_aux_num: Some(inv.third_party_code.clone()),
    });
    let _ = INVOICE_STATUSES;
    Ok(lines)
}

/// Texte PDF Helvetica / WinAnsi : accents FR + euro + séparateurs FR conservés.
fn ascii_safe(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '—' | '–' | '−' => '-',
            '•' => '·',
            '’' | '‘' | '‛' => '\'',
            '“' | '”' | '„' => '"',
            '…' => '.',
            '«' | '»' => '"',
            '\u{202F}' => '\u{00A0}', // espace fine → nbsp WinAnsi
            '·' | '\u{00A0}' | 'à' | 'â' | 'ä' | 'é' | 'è' | 'ê' | 'ë' | 'î' | 'ï' | 'ô' | 'ö'
            | 'ù' | 'û' | 'ü' | 'ç' | 'À' | 'Â' | 'Ä' | 'É' | 'È' | 'Ê' | 'Ë' | 'Î' | 'Ï' | 'Ô'
            | 'Ö' | 'Ù' | 'Û' | 'Ü' | 'Ç' | '€' => c,
            c if c.is_ascii() => c,
            _ => '?',
        })
        .collect()
}

fn cents_fr(cents: i64) -> String {
    crate::db::tax::format_cents_csv(cents)
}

/// Montant FR type référence 3PSI : `3 500,00 €`.
/// Espaces ASCII : Helvetica/printpdf ignore les nbsp WinAnsi dans `use_text`.
fn money_fr(cents: i64) -> String {
    let raw = cents_fr(cents);
    let (sign, body) = if let Some(rest) = raw.strip_prefix('-') {
        ("-", rest)
    } else {
        ("", raw.as_str())
    };
    let (int_part, dec) = body.split_once(',').unwrap_or((body, "00"));
    let grouped = group_thousands(int_part);
    format!("{sign}{grouped},{dec} €")
}

fn group_thousands(digits: &str) -> String {
    let chars: Vec<char> = digits.chars().collect();
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && (chars.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(*c);
    }
    out
}

fn approx_width_mm(s: &str, size_pt: f32) -> f32 {
    let mut w_pt = 0.0_f32;
    for c in s.chars() {
        let factor = match c {
            'i' | 'l' | 'I' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ' ' | '\u{00A0}' | '\'' => 0.28,
            'm' | 'w' | 'M' | 'W' => 0.83,
            '%' | '@' | '/' => 0.72,
            '€' | '·' => 0.55,
            _ => 0.55,
        };
        w_pt += factor * size_pt;
    }
    w_pt * 25.4 / 72.0
}

fn draw_text_right(
    layer: &PdfLayerReference,
    text: &str,
    size_pt: f32,
    right_x_mm: f32,
    y_mm: f32,
    font: &IndirectFontRef,
) {
    let safe = ascii_safe(text);
    let x = right_x_mm - approx_width_mm(&safe, size_pt);
    layer.use_text(safe, size_pt, Mm(x), Mm(y_mm), font);
}

fn spaced_siren(siren: &str) -> String {
    let digits: String = siren.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 9 {
        format!("{} {} {}", &digits[0..3], &digits[3..6], &digits[6..9])
    } else if siren.is_empty() {
        String::new()
    } else {
        siren.to_string()
    }
}

fn city_from_address(address: Option<&str>) -> Option<String> {
    let last = address?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .last()?;
    // « 75008 Paris, FR » / « 75011 Paris » → Paris
    let mut tokens = last
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .filter(|t| !t.chars().all(|c| c.is_ascii_digit()))
        .filter(|t| t.len() > 1 && t.to_ascii_uppercase() != "FR");
    tokens.next().map(|s| s.to_string())
}

fn commercial_footer_left(org: &Organization) -> String {
    let city = city_from_address(org.address.as_deref());
    let siren = spaced_siren(&org.siren);
    match city {
        Some(c) if !siren.is_empty() => {
            format!("{}, {} · {} {}", org.name, org.legal_form, c, siren)
        }
        Some(c) => format!("{}, {} · {}", org.name, org.legal_form, c),
        None if !siren.is_empty() => format!("{}, {} · {}", org.name, org.legal_form, siren),
        None => format!("{}, {}", org.name, org.legal_form),
    }
}

fn format_date_fr(iso: &str) -> String {
    // YYYY-MM-DD -> DD/MM/YYYY
    let b = iso.as_bytes();
    if b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        format!("{}/{}/{}", &iso[8..10], &iso[5..7], &iso[0..4])
    } else {
        iso.to_string()
    }
}

fn qty_fr(quantity_milli: i64) -> String {
    if quantity_milli % 1000 == 0 {
        format!("{}", quantity_milli / 1000)
    } else {
        let whole = quantity_milli / 1000;
        let frac = (quantity_milli % 1000).abs();
        format!("{whole},{frac:03}").trim_end_matches('0').trim_end_matches(',').to_string()
    }
}

fn vat_pct_fr(bp: i32) -> String {
    if bp % 100 == 0 {
        format!("{} %", bp / 100)
    } else {
        format!("{},{:02} %", bp / 100, bp % 100)
    }
}

fn ink_color() -> Color {
    // Texte courant : anthracite lisible (pas le gris des bandeaux).
    Color::Rgb(Rgb::new(0.18, 0.18, 0.17, None))
}

/// Remplissage bandeaux (en-tête tableau, Total TTC, pied) — gris clair.
fn header_fill() -> Color {
    Color::Rgb(Rgb::new(0.91, 0.91, 0.898, None)) // ≈ #E8E8E5
}

fn rule_color() -> Color {
    Color::Rgb(Rgb::new(0.863, 0.863, 0.851, None))
}

/// Texte sur bandeau clair — anthracite pour le contraste.
fn band_text_color() -> Color {
    ink_color()
}

fn note_box_fill() -> Color {
    Color::Rgb(Rgb::new(0.965, 0.965, 0.961, None))
}

fn fill_rect(layer: &PdfLayerReference, x0: f32, y0: f32, x1: f32, y1: f32, color: Color) {
    layer.set_fill_color(color);
    let mut rect = Rect::new(Mm(x0), Mm(y0), Mm(x1), Mm(y1));
    rect = rect.with_mode(PaintMode::Fill);
    layer.add_rect(rect);
}

/// Cadre 1 pt via bandes remplies (évite Stroke selon versions printpdf).
fn stroke_rect(
    layer: &PdfLayerReference,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    color: Color,
) {
    fill_rect(layer, x0, y0, x1, y0 + thickness, color.clone());
    fill_rect(layer, x0, y1 - thickness, x1, y1, color.clone());
    fill_rect(layer, x0, y0, x0 + thickness, y1, color.clone());
    fill_rect(layer, x1 - thickness, y0, x1, y1, color);
}

fn load_party(conn: &Connection, id: i64) -> DbResult<ThirdParty> {
    conn.query_row(
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE id = ?1",
        params![id],
        |r| {
            Ok(ThirdParty {
                id: r.get(0)?,
                code: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                account_number: r.get(4)?,
                active: r.get::<_, i32>(5)? != 0,
                siret: r.get(6)?,
                email: r.get(7)?,
                address: r.get(8)?,
                routing_id: r.get(9)?,
                iban: r.get(10)?,
                bic: r.get(11)?,
            })
        },
    )
    .map_err(|_| "Tiers introuvable".into())
}

struct PdfLineView<'a> {
    label: &'a str,
    description: Option<&'a str>,
    quantity_milli: i64,
    unit_price_cents: i64,
    ht_cents: i64,
    vat_rate_bp: i32,
}

struct CommercialPdf<'a> {
    title: &'a str,
    number: &'a str,
    meta: Vec<(&'a str, String)>,
    org: &'a Organization,
    /// E-mail émetteur (optionnel — affiché sous l’adresse si présent).
    org_email: Option<&'a str>,
    client: &'a ThirdParty,
    lines: Vec<PdfLineView<'a>>,
    ht_cents: i64,
    vat_cents: i64,
    ttc_cents: i64,
    notes: Option<&'a str>,
    legal_mentions: Option<&'a str>,
    footer_left: String,
}

/// Métriques typo / verticales de référence (densité 1.0).
const PDF_TITLE_PT: f32 = 24.0;
const PDF_BODY_PT: f32 = 7.5;
const PDF_PARTY_NAME_PT: f32 = 9.0;
const PDF_CONTINUATION_TITLE_PT: f32 = 11.0;
const PDF_LINE_LEADING: f32 = 4.76;
const PDF_TITLE_GAP: f32 = 16.2;
const PDF_META_ROW: f32 = 5.3;
const PDF_AFTER_META_GAP: f32 = 10.0;
const PDF_PARTY_NAME_GAP: f32 = 6.5;
const PDF_AFTER_PARTIES_GAP: f32 = 12.0;
const PDF_TABLE_HEADER_H: f32 = 6.35;
const PDF_AFTER_HEADER_GAP: f32 = 6.0;
const PDF_AFTER_ROW_GAP: f32 = 2.0;
const PDF_AFTER_RULE_GAP: f32 = 8.0;
const PDF_TOTALS_ROW: f32 = 8.47;
const PDF_AFTER_TTC_GAP: f32 = 14.0;
const PDF_NOTES_PAD_TOP: f32 = 4.2;
const PDF_NOTES_PAD_BOT: f32 = 3.2;
const PDF_NOTES_TITLE_H: f32 = 4.8;
const PDF_AFTER_NOTES_GAP: f32 = 4.0;
/// Pied identité — hauteur fixe (non densifiée) pour garder le bandeau lisible.
const PDF_FOOTER_BAND_H: f32 = 23.28;
const PDF_START_Y: f32 = 273.0;
/// Densité minimale avant overflow contrôlé (pagination secondaire).
const PDF_MIN_DENSITY: f32 = 0.55;
/// Réserve sous le contenu avant le pied (mm, non densifiée).
const PDF_CONTENT_BOTTOM_PAD: f32 = 6.0;

/// Densité typo/verticale : 1.0 = métriques référence 3PSI.
/// < 1.0 = polices + interlignes + espacements verticaux proportionnels
/// pour tenir le contenu standard sur une seule page A4 (structure inchangée).
#[derive(Clone, Copy)]
struct PdfDensity {
    s: f32,
}

impl PdfDensity {
    fn full() -> Self {
        Self { s: 1.0 }
    }

    fn mm(self, v: f32) -> f32 {
        v * self.s
    }

    fn pt(self, v: f32) -> f32 {
        // Plancher lisible pour le corps (~5,1 pt à dens. 0,68).
        (v * self.s).max(4.5)
    }

    fn wrap_cols(self, base: usize) -> usize {
        if self.s >= 0.999 {
            return base;
        }
        let scaled = (base as f32) / self.s;
        scaled
            .round()
            .clamp(base as f32, (base as f32) * 1.85) as usize
    }
}

fn party_block_line_count(
    address: Option<&str>,
    email: Option<&str>,
    has_id_line: bool,
) -> usize {
    let mut n = 0usize;
    if let Some(addr) = address {
        // Compter toutes les lignes (y compris vides) comme le rendu.
        n = addr.lines().count();
    }
    if email.map(str::trim).filter(|s| !s.is_empty()).is_some() {
        n += 1;
    }
    if has_id_line {
        n += 1;
    }
    n
}

fn line_desc_chunks(line: &PdfLineView<'_>, wrap_w: usize) -> (usize, Vec<String>) {
    let mut label_chunks = wrap_text(line.label, wrap_w);
    if label_chunks.is_empty() {
        label_chunks.push(line.label.to_string());
    }
    let detail_chunks = line
        .description
        .map(|desc| wrap_text_pre(desc, wrap_w))
        .unwrap_or_default();
    let label_n = label_chunks.len();
    let desc_chunks: Vec<String> = label_chunks
        .into_iter()
        .chain(detail_chunks.into_iter())
        .collect();
    (label_n, desc_chunks)
}

/// Hauteur verticale estimée du contenu (sous le baseline titre → fin notes/légal).
fn estimate_commercial_content_mm(spec: &CommercialPdf<'_>, d: PdfDensity) -> f32 {
    let leading = d.mm(PDF_LINE_LEADING);
    let wrap_line = d.wrap_cols(52);
    let wrap_notes = d.wrap_cols(92);
    let wrap_legal = d.wrap_cols(95);

    let mut h = 0.0_f32;
    h += d.mm(PDF_TITLE_GAP);
    h += (spec.meta.len() as f32) * d.mm(PDF_META_ROW);
    h += d.mm(PDF_AFTER_META_GAP);

    let left_n = party_block_line_count(
        spec.org.address.as_deref(),
        spec.org_email,
        true, // SIRET/SIREN toujours dessiné
    );
    let right_n = party_block_line_count(
        spec.client.address.as_deref(),
        spec.client.email.as_deref(),
        spec.client.siret.as_ref().map(|s| !s.is_empty()).unwrap_or(false),
    );
    h += d.mm(PDF_PARTY_NAME_GAP);
    h += (left_n.max(right_n) as f32) * leading;
    h += d.mm(PDF_AFTER_PARTIES_GAP);

    h += d.mm(PDF_TABLE_HEADER_H) + d.mm(PDF_AFTER_HEADER_GAP);

    for line in &spec.lines {
        let (_, chunks) = line_desc_chunks(line, wrap_line);
        h += (chunks.len() as f32) * leading + d.mm(PDF_AFTER_ROW_GAP);
    }

    h += d.mm(PDF_AFTER_RULE_GAP);
    // Total HT + TVA + bandeau TTC (inclut l’espace après TTC).
    h += d.mm(PDF_TOTALS_ROW) + d.mm(PDF_TOTALS_ROW) + d.mm(PDF_AFTER_TTC_GAP);

    if let Some(notes) = spec.notes {
        let body = wrap_text_pre(notes, wrap_notes);
        let body_h = (body.len().max(1) as f32) * leading;
        h += d.mm(PDF_NOTES_PAD_TOP)
            + d.mm(PDF_NOTES_TITLE_H)
            + body_h
            + d.mm(PDF_NOTES_PAD_BOT)
            + d.mm(PDF_AFTER_NOTES_GAP);
    }
    if let Some(legal) = spec.legal_mentions {
        h += (wrap_text(legal, wrap_legal).len() as f32) * leading;
    }
    h
}

/// Choisit la densité pour prioriser 1 page A4 ; plancher → overflow contrôlé.
fn compute_pdf_density(spec: &CommercialPdf<'_>) -> PdfDensity {
    let available = PDF_START_Y - (PDF_FOOTER_BAND_H + PDF_CONTENT_BOTTOM_PAD);
    // Petite marge de sécurité (estimation ≠ rendu pixel-perfect).
    let target = available * 0.985;
    let full = estimate_commercial_content_mm(spec, PdfDensity::full());
    if full <= target {
        return PdfDensity::full();
    }
    let mut dens = (target / full).clamp(PDF_MIN_DENSITY, 1.0);
    for _ in 0..6 {
        let d = PdfDensity { s: dens };
        let needed = estimate_commercial_content_mm(spec, d);
        if needed <= target {
            break;
        }
        dens = (dens * (target / needed)).clamp(PDF_MIN_DENSITY, 1.0);
        if (dens - PDF_MIN_DENSITY).abs() < 0.0005 {
            break;
        }
    }
    PdfDensity { s: dens }
}

fn count_pdf_pages(path: &Path) -> usize {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => return 0,
    };
    // Compte `/Type /Page` et `/Type/Page`, ignore `/Type /Pages`.
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 10 < bytes.len() {
        let Some(rel) = find_bytes(&bytes[i..], b"/Type") else {
            break;
        };
        let abs = i + rel;
        let after_type = abs + 5; // len("/Type")
        let mut j = after_type;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes.get(j..).is_some_and(|s| s.starts_with(b"/Page")) {
            let after_page = j + 5;
            if bytes.get(after_page) == Some(&b's') {
                // /Pages
                i = after_page + 1;
                continue;
            }
            count += 1;
            i = after_page;
        } else {
            i = after_type.max(abs + 1);
        }
    }
    count
}

/// Layout calqué sur le modèle devis/facture 3PSI (A4 exact, métriques référence).
/// Densifie typo/espacements verticaux si besoin pour tenir sur **une page A4**
/// (contenu standard : lignes, totaux, notes permanentes type Bibby, conditions).
/// Structure inchangée. Cas extrême sous `PDF_MIN_DENSITY` : pagination contrôlée.
fn render_commercial_pdf(doc_title: &str, spec: &CommercialPdf<'_>, path: &Path) -> DbResult<()> {
    let (doc, page1, layer1) = PdfDocument::new(doc_title, Mm(210.0), Mm(PAGE_H_MM), "L1");
    let font = doc
        .add_builtin_font(BuiltinFont::Helvetica)
        .map_err(|e| format!("PDF font: {e}"))?;
    let font_bold = doc
        .add_builtin_font(BuiltinFont::HelveticaBold)
        .map_err(|e| format!("PDF font bold: {e}"))?;

    let dens = compute_pdf_density(spec);
    let body_pt = dens.pt(PDF_BODY_PT);
    let title_pt = dens.pt(PDF_TITLE_PT);
    let party_name_pt = dens.pt(PDF_PARTY_NAME_PT);
    let cont_title_pt = dens.pt(PDF_CONTINUATION_TITLE_PT);
    let line_leading = dens.mm(PDF_LINE_LEADING);
    let title_gap = dens.mm(PDF_TITLE_GAP);
    let meta_row = dens.mm(PDF_META_ROW);
    let after_meta_gap = dens.mm(PDF_AFTER_META_GAP);
    let party_name_gap = dens.mm(PDF_PARTY_NAME_GAP);
    let after_parties_gap = dens.mm(PDF_AFTER_PARTIES_GAP);
    let header_h = dens.mm(PDF_TABLE_HEADER_H);
    let after_header_gap = dens.mm(PDF_AFTER_HEADER_GAP);
    let after_row_gap = dens.mm(PDF_AFTER_ROW_GAP);
    let after_rule_gap = dens.mm(PDF_AFTER_RULE_GAP);
    let totals_row = dens.mm(PDF_TOTALS_ROW);
    let after_ttc_gap = dens.mm(PDF_AFTER_TTC_GAP);
    let notes_pad_top = dens.mm(PDF_NOTES_PAD_TOP);
    let notes_pad_bot = dens.mm(PDF_NOTES_PAD_BOT);
    let notes_title_h = dens.mm(PDF_NOTES_TITLE_H);
    let after_notes_gap = dens.mm(PDF_AFTER_NOTES_GAP);
    let wrap_line = dens.wrap_cols(52);
    let wrap_notes = dens.wrap_cols(92);
    let wrap_legal = dens.wrap_cols(95);
    // Ascent titre (réf. 6,1 mm à 24 pt) proportionnel.
    let title_ascent = 6.1 * (title_pt / PDF_TITLE_PT);

    let margin_l = 12.7_f32;
    let margin_r = 11.6_f32;
    let page_w = 210.0_f32;
    let content_r = page_w - margin_r;
    // Colonnes tableau (mm) — bords droits calés sur la référence 3PSI (non densifiés)
    let col_desc_r = 103.19_f32;
    let col_qty_right = 118.0_f32;
    let col_unit_right = 145.0_f32;
    let col_vat_right = 164.0_f32;
    let col_ht_right = 195.3_f32;
    let meta_value_x = 52.02_f32;
    let mid_x = 108.74_f32;
    let totals_label_x = 123.3_f32;
    // Pied identité seul — pas de bandeau « Détails du paiement ».
    let footer_band_h = PDF_FOOTER_BAND_H;

    let mut layer = doc.get_page(page1).get_layer(layer1);
    let mut page_idx = 1usize;
    // Baseline titre : ~24 mm sous le bord haut (réf. glyph-top ≈ 17,6 mm)
    let mut y = PDF_START_Y;

    let draw_logo = |layer: &PdfLayerReference, title_baseline: f32| {
        let Some(image) = commercial_logo_image() else {
            return;
        };
        let px_w = image.image.width.0.max(1) as f32;
        // dpi tel que largeur image = COMMERCIAL_LOGO_MM (logo non densifié).
        let dpi = px_w * 25.4 / COMMERCIAL_LOGO_MM;
        let logo_top = title_baseline + title_ascent;
        let translate_x = content_r - COMMERCIAL_LOGO_MM;
        let translate_y = logo_top - COMMERCIAL_LOGO_MM;
        image.add_to_layer(
            layer.clone(),
            ImageTransform {
                translate_x: Some(Mm(translate_x)),
                translate_y: Some(Mm(translate_y)),
                dpi: Some(dpi),
                ..Default::default()
            },
        );
    };

    let draw_table_header = |layer: &PdfLayerReference, y_top: f32, header_h: f32| {
        let header_bot = y_top - header_h;
        // Cellules distinctes comme le modèle Qonto/3PSI
        let edges = [
            margin_l,
            col_desc_r,
            119.59_f32,
            146.58_f32,
            165.63_f32,
            content_r,
        ];
        for win in edges.windows(2) {
            fill_rect(layer, win[0], header_bot, win[1], y_top, header_fill());
        }
        layer.set_fill_color(band_text_color());
        let head_y = header_bot + dens.mm(2.0);
        layer.use_text(
            "Description",
            body_pt,
            Mm(margin_l + 3.18),
            Mm(head_y),
            &font_bold,
        );
        draw_text_right(layer, "Qté", body_pt, col_qty_right, head_y, &font_bold);
        draw_text_right(layer, "Prix unitaire", body_pt, col_unit_right, head_y, &font_bold);
        draw_text_right(layer, "TVA (%)", body_pt, col_vat_right, head_y, &font_bold);
        draw_text_right(layer, "Total HT", body_pt, col_ht_right, head_y, &font_bold);
    };

    let draw_footer = |layer: &PdfLayerReference, page_idx: usize, total_pages: &str| {
        fill_rect(layer, 0.0, 0.0, page_w, footer_band_h, header_fill());
        layer.set_fill_color(band_text_color());
        // Identité / folio : taille fixe (lisibilité pied), indépendante de la densification.
        layer.use_text(
            ascii_safe(&spec.footer_left),
            PDF_BODY_PT,
            Mm(margin_l),
            Mm(15.8),
            &font,
        );
        let right = format!("{} · {}", spec.number, total_pages);
        draw_text_right(layer, &right, PDF_BODY_PT, content_r, 9.5, &font);
        let _ = page_idx;
    };

    let start_page = |layer: &mut PdfLayerReference,
                      doc: &PdfDocumentReference,
                      page_idx: &mut usize,
                      y: &mut f32,
                      full_header: bool|
     -> DbResult<()> {
        if !full_header {
            let (p, l) = doc.add_page(Mm(210.0), Mm(PAGE_H_MM), "L");
            *layer = doc.get_page(p).get_layer(l);
            *page_idx += 1;
            *y = 280.0;
            layer.set_fill_color(ink_color());
            layer.use_text(
                ascii_safe(&format!("{} {}", spec.title, spec.number)),
                cont_title_pt,
                Mm(margin_l),
                Mm(*y),
                &font_bold,
            );
            *y -= dens.mm(10.0);
        }
        Ok(())
    };

    // ——— En-tête titre + logo haut-droite + méta ———
    let title_baseline = y;
    draw_logo(&layer, title_baseline);
    layer.set_fill_color(ink_color());
    layer.use_text(ascii_safe(spec.title), title_pt, Mm(margin_l), Mm(y), &font_bold);
    y -= title_gap;

    for (label, value) in &spec.meta {
        if y < footer_band_h + dens.mm(18.0) {
            draw_footer(&layer, page_idx, &format!("{page_idx}/?"));
            start_page(&mut layer, &doc, &mut page_idx, &mut y, false)?;
        }
        layer.set_fill_color(ink_color());
        layer.use_text(ascii_safe(label), body_pt, Mm(margin_l), Mm(y), &font_bold);
        layer.use_text(
            ascii_safe(value),
            body_pt,
            Mm(meta_value_x),
            Mm(y),
            &font,
        );
        y -= meta_row;
    }

    y -= after_meta_gap;

    // ——— Parties : émetteur (gauche) / client (droite) ———
    let party_top = y;
    layer.set_fill_color(ink_color());
    layer.use_text(
        ascii_safe(&spec.org.name),
        party_name_pt,
        Mm(margin_l),
        Mm(party_top),
        &font_bold,
    );
    layer.use_text(
        ascii_safe(&spec.client.name),
        party_name_pt,
        Mm(mid_x),
        Mm(party_top),
        &font_bold,
    );
    let mut y_left = party_top - party_name_gap;
    let mut y_right = party_top - party_name_gap;

    if let Some(addr) = &spec.org.address {
        for line in addr.lines() {
            layer.use_text(ascii_safe(line), body_pt, Mm(margin_l), Mm(y_left), &font);
            y_left -= line_leading;
        }
    }
    if let Some(addr) = &spec.client.address {
        for line in addr.lines() {
            layer.use_text(ascii_safe(line), body_pt, Mm(mid_x), Mm(y_right), &font);
            y_right -= line_leading;
        }
    }
    if let Some(email) = spec.org_email {
        layer.use_text(ascii_safe(email), body_pt, Mm(margin_l), Mm(y_left), &font);
        y_left -= line_leading;
    }
    if let Some(email) = &spec.client.email {
        layer.use_text(ascii_safe(email), body_pt, Mm(mid_x), Mm(y_right), &font);
        y_right -= line_leading;
    }
    let org_id = spec
        .org
        .siret
        .clone()
        .unwrap_or_else(|| spec.org.siren.clone());
    layer.use_text(ascii_safe(&org_id), body_pt, Mm(margin_l), Mm(y_left), &font);
    y_left -= line_leading;
    if let Some(siret) = &spec.client.siret {
        layer.use_text(ascii_safe(siret), body_pt, Mm(mid_x), Mm(y_right), &font);
        y_right -= line_leading;
    }

    y = y_left.min(y_right) - after_parties_gap;

    // ——— En-tête tableau ———
    draw_table_header(&layer, y, header_h);
    y = y - header_h - after_header_gap;

    // ——— Lignes (titre + détail, miroir aperçu live) ———
    for line in &spec.lines {
        let (label_chunk_count, desc_chunks) = line_desc_chunks(line, wrap_line);
        let block_h = (desc_chunks.len() as f32) * line_leading + dens.mm(3.0);
        if y - block_h < footer_band_h + dens.mm(12.0) {
            draw_footer(&layer, page_idx, &format!("{page_idx}/+"));
            start_page(&mut layer, &doc, &mut page_idx, &mut y, false)?;
            draw_table_header(&layer, y, header_h);
            y = y - header_h - after_header_gap;
        }

        let row_y = y;
        let last_y = row_y - ((desc_chunks.len().saturating_sub(1)) as f32) * line_leading;
        let amount_y = (row_y + last_y) / 2.0;

        layer.set_fill_color(ink_color());
        let mut dy = row_y;
        for (i, chunk) in desc_chunks.iter().enumerate() {
            let face = if i < label_chunk_count {
                &font_bold
            } else {
                &font
            };
            layer.use_text(
                ascii_safe(chunk),
                body_pt,
                Mm(margin_l + 3.0),
                Mm(dy),
                face,
            );
            dy -= line_leading;
        }
        draw_text_right(
            &layer,
            &qty_fr(line.quantity_milli),
            body_pt,
            col_qty_right,
            amount_y,
            &font,
        );
        draw_text_right(
            &layer,
            &money_fr(line.unit_price_cents),
            body_pt,
            col_unit_right,
            amount_y,
            &font,
        );
        draw_text_right(
            &layer,
            &vat_pct_fr(line.vat_rate_bp),
            body_pt,
            col_vat_right,
            amount_y,
            &font,
        );
        draw_text_right(
            &layer,
            &money_fr(line.ht_cents),
            body_pt,
            col_ht_right,
            amount_y,
            &font,
        );
        y = dy - after_row_gap;
    }

    // Règle sous les lignes (segments colonnes)
    let rule_y = y + dens.mm(1.5);
    let edges = [
        margin_l,
        col_desc_r,
        119.59_f32,
        146.58_f32,
        165.63_f32,
        content_r,
    ];
    for win in edges.windows(2) {
        fill_rect(&layer, win[0], rule_y, win[1], rule_y + 0.26, rule_color());
    }
    y -= after_rule_gap;

    // Totaux + cadre notes : réserver la place (sinon les conditions disparaissaient).
    let totals_block_h = totals_row + totals_row + after_ttc_gap;
    if y - totals_block_h < footer_band_h + dens.mm(10.0) {
        draw_footer(&layer, page_idx, &format!("{page_idx}/+"));
        start_page(&mut layer, &doc, &mut page_idx, &mut y, false)?;
    }

    // ——— Totaux (à droite) ———
    layer.set_fill_color(ink_color());
    layer.use_text("Total HT", body_pt, Mm(totals_label_x), Mm(y), &font_bold);
    draw_text_right(
        &layer,
        &money_fr(spec.ht_cents),
        body_pt,
        col_ht_right,
        y,
        &font,
    );
    y -= totals_row;
    layer.use_text(
        "Montant total de la TVA",
        body_pt,
        Mm(totals_label_x),
        Mm(y),
        &font_bold,
    );
    draw_text_right(
        &layer,
        &money_fr(spec.vat_cents),
        body_pt,
        col_ht_right,
        y,
        &font,
    );
    y -= totals_row;

    // Total TTC : deux cellules sombres adjacentes (réf. 3PSI), pas une barre unique.
    let ttc_h = totals_row;
    let ttc_str = money_fr(spec.ttc_cents);
    let ttc_value_pad = 6.0_f32;
    let ttc_split = (content_r - approx_width_mm(&ttc_str, body_pt) - ttc_value_pad)
        .max(totals_label_x + 40.0)
        .min(content_r - 18.0);
    let ttc_bot = y - dens.mm(2.0);
    fill_rect(
        &layer,
        totals_label_x - 3.18,
        ttc_bot,
        ttc_split,
        ttc_bot + ttc_h,
        header_fill(),
    );
    fill_rect(
        &layer,
        ttc_split,
        ttc_bot,
        content_r,
        ttc_bot + ttc_h,
        header_fill(),
    );
    layer.set_fill_color(band_text_color());
    layer.use_text("Total TTC", body_pt, Mm(totals_label_x), Mm(y), &font_bold);
    draw_text_right(
        &layer,
        &ttc_str,
        body_pt,
        col_ht_right,
        y,
        &font_bold,
    );
    y -= after_ttc_gap;

    // Carré « conditions de facturation » sous les totaux (masqué si vide).
    // Mise en page = aperçu live (`white-space: pre-wrap`) : conserver CR / paragraphes.
    // Important : ne jamais omettre le bloc s’il ne tient pas — densifier d’abord,
    // sinon paginer (overflow contrôlé sous PDF_MIN_DENSITY).
    if let Some(notes) = spec.notes {
        let title = "Conditions de facturation";
        let body_chunks = wrap_text_pre(notes, wrap_notes);
        let pad_x = 3.0_f32;
        let pad_top = notes_pad_top;
        let pad_bot = notes_pad_bot;
        let title_h = notes_title_h;
        let min_body_lines = 1usize;
        let min_box_h =
            pad_top + title_h + (min_body_lines as f32) * line_leading + pad_bot;

        let mut remaining: &[String] = &body_chunks;
        let mut first_segment = true;
        while first_segment || !remaining.is_empty() {
            // Place minimale : titre + au moins une ligne de corps.
            if y + dens.mm(2.0) - min_box_h < footer_band_h + PDF_CONTENT_BOTTOM_PAD {
                draw_footer(&layer, page_idx, &format!("{page_idx}/+"));
                start_page(&mut layer, &doc, &mut page_idx, &mut y, false)?;
            }

            let box_top = y + dens.mm(2.0);
            let avail_body = (box_top
                - (footer_band_h + PDF_CONTENT_BOTTOM_PAD)
                - pad_top
                - pad_bot
                - title_h)
                .max(line_leading);
            let max_lines = ((avail_body / line_leading).floor() as usize).max(1);
            let take = if remaining.is_empty() {
                0
            } else {
                remaining.len().min(max_lines)
            };
            let segment = if take == 0 {
                &[][..]
            } else {
                &remaining[..take]
            };
            let body_h = (segment.len().max(1) as f32) * line_leading;
            let box_h = pad_top + title_h + body_h + pad_bot;
            let box_bot = box_top - box_h;

            fill_rect(
                &layer,
                margin_l,
                box_bot,
                content_r,
                box_top,
                note_box_fill(),
            );
            stroke_rect(
                &layer,
                margin_l,
                box_bot,
                content_r,
                box_top,
                0.35,
                rule_color(),
            );
            layer.set_fill_color(ink_color());
            let mut ty = box_top - pad_top - dens.mm(1.5);
            layer.use_text(title, body_pt, Mm(margin_l + pad_x), Mm(ty), &font_bold);
            ty -= title_h;
            for chunk in segment {
                layer.use_text(
                    ascii_safe(chunk),
                    body_pt,
                    Mm(margin_l + pad_x),
                    Mm(ty),
                    &font,
                );
                ty -= line_leading;
            }
            y = box_bot - after_notes_gap;
            remaining = if take == 0 {
                &[]
            } else {
                &remaining[take..]
            };
            first_segment = false;
            if !remaining.is_empty() {
                draw_footer(&layer, page_idx, &format!("{page_idx}/+"));
                start_page(&mut layer, &doc, &mut page_idx, &mut y, false)?;
            }
        }
    }
    layer.set_fill_color(ink_color());
    if let Some(legal) = spec.legal_mentions {
        for chunk in wrap_text(legal, wrap_legal) {
            if y < footer_band_h + dens.mm(8.0) {
                break;
            }
            layer.use_text(ascii_safe(&chunk), body_pt, Mm(margin_l), Mm(y), &font);
            y -= line_leading;
        }
    }

    let _ = y;
    // Pied de page identité uniquement (pas de bandeau paiement / RIB).
    draw_footer(
        &layer,
        page_idx,
        &format!("{page_idx}/{page_idx}"),
    );

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    doc.save(&mut BufWriter::new(File::create(path)?))
        .map_err(|e| format!("PDF save: {e}"))?;
    // printpdf 0.7 pose `/SMask null` + `/BBox` sur chaque Image XObject (invalide pour
    // Subtype/Image). Adobe Reader peut alors afficher une page blanche + erreur 135.
    sanitize_printpdf_image_dict(path)?;
    Ok(())
}

/// Neutralise `/SMask null` + `/BBox` émis par printpdf 0.7 sur les Image XObject.
/// Remplacement à longueur égale (espaces) pour ne pas invalider la table xref.
fn sanitize_printpdf_image_dict(path: &Path) -> DbResult<()> {
    let mut bytes = std::fs::read(path).map_err(|e| format!("PDF read: {e}"))?;
    // Artefact exact produit par `From<ImageXObject> for lopdf::Stream` (printpdf 0.7).
    const ARTIFACT: &[u8] = b"/SMask null/BBox[1 0 0 1 0 0]";
    let blank = vec![b' '; ARTIFACT.len()];
    let mut changed = false;
    let mut start = 0usize;
    while let Some(rel) = find_bytes(&bytes[start..], ARTIFACT) {
        let pos = start + rel;
        bytes[pos..pos + ARTIFACT.len()].copy_from_slice(&blank);
        changed = true;
        start = pos + ARTIFACT.len();
    }
    if changed {
        std::fs::write(path, &bytes).map_err(|e| format!("PDF rewrite: {e}"))?;
    }
    Ok(())
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub fn export_quote_pdf(
    conn: &Connection,
    quote_id: i64,
    path: &Path,
) -> DbResult<()> {
    let quote = get_quote(conn, quote_id)?;
    let org = crate::db::load_organization(conn)?;
    let client = load_party(conn, quote.third_party_id)?;

    let mut meta = vec![
        ("Numéro de devis", quote.number.clone()),
        ("Date d'émission", format_date_fr(&quote.issue_date)),
    ];
    if let Some(vu) = &quote.valid_until {
        meta.push(("Date d'expiration", format_date_fr(vu)));
    }

    let lines: Vec<PdfLineView<'_>> = quote
        .lines
        .iter()
        .map(|l| PdfLineView {
            label: &l.label,
            description: l.description.as_deref(),
            quantity_milli: l.quantity_milli,
            unit_price_cents: l.unit_price_cents,
            ht_cents: l.ht_cents,
            vat_rate_bp: l.vat_rate_bp,
        })
        .collect();

    let footer_left = commercial_footer_left(&org);
    let org_email = org.email.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let spec = CommercialPdf {
        title: "Devis",
        number: &quote.number,
        meta,
        org: &org,
        org_email,
        client: &client,
        lines,
        ht_cents: quote.ht_cents,
        vat_cents: quote.vat_cents,
        ttc_cents: quote.ttc_cents,
        notes: quote.notes.as_deref(),
        legal_mentions: quote.legal_mentions.as_deref(),
        footer_left,
    };
    render_commercial_pdf("SasCompta Devis", &spec, path)
}

pub fn export_invoice_pdf(
    conn: &Connection,
    invoice_id: i64,
    path: &Path,
) -> DbResult<()> {
    let inv = get_invoice(conn, invoice_id)?;
    let org = crate::db::load_organization(conn)?;
    let client = load_party(conn, inv.third_party_id)?;
    let title = match inv.kind.as_str() {
        "deposit" => "Facture d'acompte",
        "balance" => "Facture de solde",
        "credit_note" => "Avoir",
        _ => "Facture",
    };
    let number = inv
        .number
        .clone()
        .unwrap_or_else(|| format!("BROUILLON-{}", inv.id));

    let mut meta = vec![
        ("Numéro de facture", number.clone()),
        ("Date d'émission", format_date_fr(&inv.issue_date)),
    ];
    if let Some(due) = &inv.due_date {
        meta.push(("Date d'échéance", format_date_fr(due)));
    }
    if let Some(po) = inv
        .purchase_order_number
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        meta.push(("Numéro de bon de commande", po.to_string()));
    }
    if let Some(qid) = inv.quote_id {
        if let Ok(q) = get_quote_header(conn, qid) {
            meta.push(("Numéro du devis associé", q.number));
        }
    }
    if let Some(parent) = inv.parent_invoice_id {
        meta.push(("Document lié", format!("#{parent}")));
    }

    let lines: Vec<PdfLineView<'_>> = inv
        .lines
        .iter()
        .map(|l| PdfLineView {
            label: &l.label,
            description: l.description.as_deref(),
            quantity_milli: l.quantity_milli,
            unit_price_cents: l.unit_price_cents,
            ht_cents: l.ht_cents,
            vat_rate_bp: l.vat_rate_bp,
        })
        .collect();

    let footer_left = commercial_footer_left(&org);
    let org_email = org.email.as_deref().map(str::trim).filter(|s| !s.is_empty());
    // Snapshot facture, sinon note permanente société (texte de base Bibby / conditions).
    let notes = invoice_notes_or_permanent(inv.notes.as_deref(), &org);

    let spec = CommercialPdf {
        title,
        number: &number,
        meta,
        org: &org,
        org_email,
        client: &client,
        lines,
        ht_cents: inv.ht_cents,
        vat_cents: inv.vat_cents,
        ttc_cents: inv.ttc_cents,
        notes,
        legal_mentions: inv.legal_mentions.as_deref(),
        footer_left,
    };
    render_commercial_pdf("SasCompta Facture", &spec, path)?;
    conn.execute(
        "UPDATE invoice SET pdf_path = ?1, updated_at = ?2 WHERE id = ?3",
        params![path.display().to_string(), now_iso(), invoice_id],
    )?;
    Ok(())
}

/// Conditions de facturation à afficher : snapshot facture, sinon permanente société.
fn invoice_notes_or_permanent<'a>(
    invoice_notes: Option<&'a str>,
    org: &'a Organization,
) -> Option<&'a str> {
    if let Some(n) = invoice_notes.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(n);
    }
    org.invoice_billing_notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn wrap_text(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if cur.is_empty() {
            cur = word.to_string();
        } else if cur.len() + 1 + word.len() <= width {
            cur.push(' ');
            cur.push_str(word);
        } else {
            out.push(cur);
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Comme CSS `white-space: pre-wrap` (aperçu live conditions de facturation) :
/// conserve les retours ligne / lignes vides / runs d’espaces, et coupe seulement
/// les lignes trop longues à `width` (longueur octet, alignée sur `wrap_text`).
fn wrap_text_pre(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for line in s.lines() {
        out.extend(wrap_line_pre(line, width));
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrap_line_pre(line: &str, width: usize) -> Vec<String> {
    if line.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        if rest.len() <= width {
            out.push(rest.to_string());
            break;
        }
        // `width` est une jauge en octets (comme `wrap_text`), mais le slice Rust
        // panique si l’index tombe au milieu d’un grapheme UTF-8 (accents FR, €, —).
        let mut cut = width.min(rest.len());
        while cut > 0 && !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            // Caractère initial plus large que `width` (ex. emoji) : avancer d’1 char.
            cut = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
        let window = &rest[..cut];
        // Coupe souple après le dernier espace (hors index 0), sinon coupe dure.
        if let Some(rel) = window.rfind(' ').filter(|&i| i > 0) {
            out.push(rest[..=rel].to_string());
            rest = &rest[rel + 1..];
        } else {
            out.push(window.to_string());
            rest = &rest[cut..];
        }
    }
    out
}

pub fn seed_demo_quotes(conn: &Connection) -> DbResult<()> {
    let client_id: i64 = conn.query_row(
        "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
        [],
        |r| r.get(0),
    )?;
    // Coordonnées émetteur pour PDF (e-mail + bandeau paiement facture).
    let _ = conn.execute(
        "UPDATE organization SET
            email = COALESCE(NULLIF(TRIM(email), ''), 'contact@demo-sas.fr'),
            iban = COALESCE(NULLIF(TRIM(iban), ''), 'FR7616958000014398156414622'),
            bic = COALESCE(NULLIF(TRIM(bic), ''), 'QNTOFRP1XXX')
         WHERE id = 1",
        [],
    );
    // Adresse émetteur pour pied de page / bloc parties (aperçu PDF)
    let _ = conn.execute(
        "UPDATE organization SET address = '12 rue de la Démo\n75001 Paris, FR',
         siret = COALESCE(siret, '12345678200012')
         WHERE id = 1",
        [],
    );
    // enrich demo client
    let _ = conn.execute(
        "UPDATE third_party SET siret = '12345678200045', email = 'contact@gamma.fr',
         address = '8 avenue du Marche\n69001 Lyon, FR'
         WHERE id = ?1",
        params![client_id],
    );
    let input = CreateQuoteInput {
        third_party_id: client_id,
        issue_date: "2026-03-01".into(),
        valid_until: Some("2026-03-31".into()),
        vat_mode: "normale".into(),
        notes: Some("Installation détection incendie — atelier".into()),
        legal_mentions: None,
        lines: vec![
            QuoteLineInput {
                label: "Centrale détection addressable".into(),
                description: Some(
                    "Fourniture centrale + boucles adressables\nMise en service incluse".into(),
                ),
                quantity_milli: 1000,
                unit: "u".into(),
                unit_price_cents: 250_000,
                ht_cents: 0,
                vat_rate_bp: 2000,
                vat_code: Some("T20C".into()),
                account_number: "707".into(),
            },
            QuoteLineInput {
                label: "Main d'oeuvre pose".into(),
                description: Some("Pose et câblage sur site".into()),
                quantity_milli: 8000,
                unit: "h".into(),
                unit_price_cents: 6_500,
                ht_cents: 0,
                vat_rate_bp: 2000,
                vat_code: Some("T20C".into()),
                account_number: "706".into(),
            },
        ],
    };
    let q = create_quote(conn, &input)?;
    set_quote_status(conn, q.id, "sent")?;

    // Facture brouillon standalone (démo UI Factures)
    let inv_input = CreateInvoiceInput {
        kind: "standard".into(),
        third_party_id: client_id,
        quote_id: None,
        parent_invoice_id: None,
        issue_date: "2026-04-01".into(),
        due_date: Some("2026-06-14".into()), // 30/04 + 45 j (45 j fin de mois)
        service_date: Some("2026-03-28".into()),
        vat_mode: "normale".into(),
        notes: Some("Maintenance annuelle détection".into()),
        legal_mentions: None,
        purchase_order_number: Some("BC-DEMO-2026".into()),
        lines: vec![InvoiceLineInput {
            label: "Contrat maintenance annuelle".into(),
            description: Some("Visites périodiques + rapport".into()),
            quantity_milli: 1000,
            unit: "u".into(),
            unit_price_cents: 120_000,
            ht_cents: 0,
            vat_rate_bp: 2000,
            vat_code: Some("T20C".into()),
            account_number: "706".into(),
            analytic_code: None,
        }],
    };
    let _ = create_invoice(conn, &inv_input)?;
    Ok(())
}


/* ——— Paiements + relances + lettrage soft ——— */

fn soft_lettre_for_invoice(inv: &Invoice) -> String {
    inv.number
        .as_ref()
        .map(|n| n.replace('-', ""))
        .unwrap_or_else(|| format!("FAC{}", inv.id))
}

fn apply_soft_lettre(conn: &Connection, entry_id: i64, lettre: &str, date: &str) -> DbResult<()> {
    // Lettrage soft mute des champs FEC (EcritureLettrage / DateLettrage) :
    // interdit sur exercice clôturé, comme toute autre mutation d'écriture.
    super::closing::assert_entry_fy_writable(conn, entry_id)?;
    conn.execute(
        "UPDATE entry SET ecriture_lettre = ?1, ecriture_date_lettre = ?2 WHERE id = ?3",
        params![lettre, date, entry_id],
    )?;
    Ok(())
}

fn refresh_invoice_payment_status(conn: &Connection, invoice_id: i64) -> DbResult<Invoice> {
    let inv = get_invoice(conn, invoice_id)?;
    let paid: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) FROM payment WHERE invoice_id = ?1",
        params![invoice_id],
        |r| r.get(0),
    )?;
    let status = if paid <= 0 {
        // conserver issued/sent si aucun paiement
        if matches!(inv.status.as_str(), "partially_paid" | "paid") {
            "issued".to_string()
        } else {
            inv.status.clone()
        }
    } else if paid >= inv.ttc_cents {
        "paid".to_string()
    } else {
        "partially_paid".to_string()
    };
    conn.execute(
        "UPDATE invoice SET paid_cents = ?1, status = ?2, updated_at = ?3 WHERE id = ?4",
        params![paid, status, now_iso(), invoice_id],
    )?;
    get_invoice(conn, invoice_id)
}

pub fn list_payments(conn: &Connection, invoice_id: Option<i64>) -> DbResult<Vec<Payment>> {
    let mut sql = String::from(
        "SELECT p.id, p.invoice_id, i.number, tp.code, tp.name, p.paid_on, p.amount_cents,
                p.method, p.bank_ref, p.entry_id,
                (SELECT e.ecriture_lettre FROM entry e WHERE e.id = p.entry_id),
                COALESCE(p.fee_cents, 0), p.fee_account, p.cession_entry_id
         FROM payment p
         JOIN invoice i ON i.id = p.invoice_id
         JOIN third_party tp ON tp.id = i.third_party_id",
    );
    if invoice_id.is_some() {
        sql.push_str(" WHERE p.invoice_id = ?1");
    }
    sql.push_str(" ORDER BY p.paid_on DESC, p.id DESC");
    let mut stmt = conn.prepare(&sql)?;
    let map = |r: &rusqlite::Row<'_>| {
        Ok(Payment {
            id: r.get(0)?,
            invoice_id: r.get(1)?,
            invoice_number: r.get(2)?,
            third_party_code: r.get(3)?,
            third_party_name: r.get(4)?,
            paid_on: r.get(5)?,
            amount_cents: r.get(6)?,
            method: r.get(7)?,
            bank_ref: r.get(8)?,
            entry_id: r.get(9)?,
            lettre: r.get(10)?,
            fee_cents: r.get(11)?,
            fee_account: r.get(12)?,
            cession_entry_id: r.get(13)?,
        })
    };
    let rows = if let Some(id) = invoice_id {
        stmt.query_map(params![id], map)?
    } else {
        stmt.query_map([], map)?
    };
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// Lie un paiement à une écriture BQ **déjà postée** (match relevé Phase E4).
///
/// Ne crée **pas** de nouvelle écriture — anti double-post 512/411.
pub fn link_bank_payment(
    conn: &Connection,
    invoice_id: i64,
    entry_id: i64,
    amount_cents: i64,
    paid_on: &str,
    bank_ref: Option<&str>,
) -> DbResult<Payment> {
    let inv = get_invoice(conn, invoice_id)?;
    if matches!(inv.status.as_str(), "draft" | "cancelled") {
        return Err("Paiement réservé aux factures émises".into());
    }
    if inv.kind == "credit_note" {
        return Err("Enregistrez plutôt un remboursement hors MVP paiement client".into());
    }
    if amount_cents <= 0 {
        return Err("Montant de paiement invalide".into());
    }
    let remaining = inv.ttc_cents - inv.paid_cents;
    if amount_cents > remaining {
        return Err(format!(
            "Montant trop élevé (reste dû {} centimes)",
            remaining
        )
        .into());
    }
    let status: String = conn.query_row(
        "SELECT status FROM entry WHERE id = ?1",
        params![entry_id],
        |r| r.get(0),
    )?;
    if status != "posted" {
        return Err("Écriture banque non postée — impossible de lier le paiement".into());
    }
    let bank_ref = bank_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let lettre = soft_lettre_for_invoice(&inv);
    apply_soft_lettre(conn, entry_id, &lettre, paid_on)?;
    if let Some(vte_id) = inv.entry_id {
        apply_soft_lettre(conn, vte_id, &lettre, paid_on)?;
    }
    conn.execute(
        "INSERT INTO payment(invoice_id, paid_on, amount_cents, method, bank_ref, entry_id,
                             fee_cents, fee_account, cession_entry_id)
         VALUES (?1, ?2, ?3, 'virement', ?4, ?5, 0, NULL, NULL)",
        params![invoice_id, paid_on, amount_cents, bank_ref, entry_id],
    )?;
    let payment_id = conn.last_insert_rowid();
    refresh_invoice_payment_status(conn, invoice_id)?;
    list_payments(conn, Some(invoice_id))?
        .into_iter()
        .find(|p| p.id == payment_id)
        .ok_or_else(|| "Paiement introuvable après lien banque".into())
}

/// Enregistre un encaissement : paiement + écriture BQ **postée** (512/411) + lettrage soft.
///
/// La BQ est validée immédiatement pour aligner le statut commercial `paid` /
/// `partially_paid` avec le Grand livre / FEC (pas d'écart « payé mais brouillon banque »).
pub fn record_payment(conn: &Connection, input: &CreatePaymentInput) -> DbResult<Payment> {
    let inv = get_invoice(conn, input.invoice_id)?;
    if matches!(inv.status.as_str(), "draft" | "cancelled") {
        return Err("Paiement réservé aux factures émises".into());
    }
    if inv.kind == "credit_note" {
        return Err("Enregistrez plutôt un remboursement hors MVP paiement client".into());
    }
    if input.amount_cents <= 0 {
        return Err("Montant de paiement invalide".into());
    }
    let remaining = inv.ttc_cents - inv.paid_cents;
    if input.amount_cents > remaining {
        return Err(format!(
            "Montant trop élevé (reste dû {} centimes)",
            remaining
        )
        .into());
    }
    let method = if input.method.trim().is_empty() {
        "virement".to_string()
    } else {
        input.method.trim().to_string()
    };
    // Numéro de facture (commercial ou externe import) — toujours connu.
    let invoice_piece = inv
        .number
        .clone()
        .unwrap_or_else(|| format!("FAC-{}", inv.id));
    // Numéro de virement / réf. banque : optionnel. S’il est fourni, il devient
    // la pièce BQ (comme VIR-01/VIR-02 du seed) pour apparaître au livre journal ;
    // sinon on retombe sur le n° de facture — Encaisser ne bloque jamais sans VIR.
    let bank_ref = input
        .bank_ref
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let piece = bank_ref
        .clone()
        .unwrap_or_else(|| invoice_piece.clone());
    let label = format!("Encaissement {invoice_piece}");
    let lines = vec![
        EntryLineInput {
            account_number: "512".into(),
            label: Some("Banque".into()),
            debit_cents: input.amount_cents,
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
            credit_cents: input.amount_cents,
            vat_code: None,
            third_party_id: Some(inv.third_party_id),
            comp_aux_type: Some("client".into()),
            comp_aux_num: Some(inv.third_party_code.clone()),
        },
    ];
    let entry_input = CreateEntryInput {
        journal_code: "BQ".into(),
        entry_date: input.paid_on.clone(),
        piece_ref: piece.clone(),
        label,
        lines,
    };

    let tx = conn.unchecked_transaction()?;
    let draft = ledger::create_draft(&tx, &entry_input)?;
    let entry = match ledger::post_entry(&tx, draft.id) {
        Ok(e) => e,
        Err(e) => {
            let _ = ledger::delete_draft(&tx, draft.id);
            return Err(e);
        }
    };
    let lettre = soft_lettre_for_invoice(&inv);
    apply_soft_lettre(&tx, entry.id, &lettre, &input.paid_on)?;
    // Lettrage soft sur l'écriture VTE liée si présente (même code) — erreur propagée.
    if let Some(vte_id) = inv.entry_id {
        apply_soft_lettre(&tx, vte_id, &lettre, &input.paid_on)?;
    }
    tx.execute(
        "INSERT INTO payment(invoice_id, paid_on, amount_cents, method, bank_ref, entry_id,
                             fee_cents, fee_account, cession_entry_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, NULL, NULL)",
        params![
            input.invoice_id,
            input.paid_on,
            input.amount_cents,
            method,
            bank_ref,
            entry.id,
        ],
    )?;
    let payment_id = tx.last_insert_rowid();
    refresh_invoice_payment_status(&tx, input.invoice_id)?;
    tx.commit()?;
    list_payments(conn, Some(input.invoice_id))?
        .into_iter()
        .find(|p| p.id == payment_id)
        .ok_or_else(|| "Paiement introuvable après création".into())
}

fn default_factoring_fee_account(raw: &Option<String>) -> String {
    raw.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "622".into())
}

fn post_balanced_entry(
    conn: &Connection,
    input: &CreateEntryInput,
) -> DbResult<crate::models::Entry> {
    let draft = ledger::create_draft(conn, input)?;
    match ledger::post_entry(conn, draft.id) {
        Ok(e) => Ok(e),
        Err(e) => {
            let _ = ledger::delete_draft(conn, draft.id);
            Err(e)
        }
    }
}

/// Affacturage : OD cession 467/411 + BQ règlement 512/frais/467 (postées) + lettrage soft.
///
/// `amount_cents` = part cédée (solde client) ; `fee_cents` = commission factor
/// (compte de charge, défaut 622). Net banque = amount − fee.
pub fn record_factoring(conn: &Connection, input: &CreateFactoringInput) -> DbResult<Payment> {
    let inv = get_invoice(conn, input.invoice_id)?;
    if matches!(inv.status.as_str(), "draft" | "cancelled") {
        return Err("Affacturage réservé aux factures émises".into());
    }
    if inv.kind == "credit_note" {
        return Err("Affacturage non applicable aux avoirs".into());
    }
    if input.amount_cents <= 0 {
        return Err("Montant cédé invalide".into());
    }
    if input.fee_cents < 0 {
        return Err("Commission invalide".into());
    }
    if input.fee_cents >= input.amount_cents {
        return Err("La commission doit être strictement inférieure au montant cédé".into());
    }
    let remaining = inv.ttc_cents - inv.paid_cents;
    if input.amount_cents > remaining {
        return Err(format!(
            "Montant cédé trop élevé (reste dû {} centimes)",
            remaining
        )
        .into());
    }
    let fee_account = default_factoring_fee_account(&input.fee_account);
    if !fee_account.chars().next().is_some_and(|c| c == '6') {
        return Err("Le compte de commission doit être un compte de charge (classe 6)".into());
    }
    let net_cents = input.amount_cents - input.fee_cents;
    let piece = inv
        .number
        .clone()
        .unwrap_or_else(|| format!("FAC-{}", inv.id));

    let cession_lines = vec![
        EntryLineInput {
            account_number: "467".into(),
            label: Some("Factor — créance cédée".into()),
            debit_cents: input.amount_cents,
            credit_cents: 0,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        },
        EntryLineInput {
            account_number: "411".into(),
            label: Some(format!("Client {} — cession affacturage", inv.third_party_code)),
            debit_cents: 0,
            credit_cents: input.amount_cents,
            vat_code: None,
            third_party_id: Some(inv.third_party_id),
            comp_aux_type: Some("client".into()),
            comp_aux_num: Some(inv.third_party_code.clone()),
        },
    ];
    let cession_input = CreateEntryInput {
        journal_code: "OD".into(),
        entry_date: input.paid_on.clone(),
        piece_ref: piece.clone(),
        label: format!("Cession affacturage {piece}"),
        lines: cession_lines,
    };

    let mut settlement_lines = vec![
        EntryLineInput {
            account_number: "512".into(),
            label: Some("Banque — net factor".into()),
            debit_cents: net_cents,
            credit_cents: 0,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        },
        EntryLineInput {
            account_number: fee_account.clone(),
            label: Some("Commission affacturage".into()),
            debit_cents: input.fee_cents,
            credit_cents: 0,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        },
        EntryLineInput {
            account_number: "467".into(),
            label: Some("Factor — règlement".into()),
            debit_cents: 0,
            credit_cents: input.amount_cents,
            vat_code: None,
            third_party_id: None,
            comp_aux_type: None,
            comp_aux_num: None,
        },
    ];
    // Si commission nulle : ne pas poster une ligne 622 à 0 (équilibre via 512/467 seuls).
    if input.fee_cents == 0 {
        settlement_lines.retain(|l| l.account_number != fee_account);
    }

    let settlement_input = CreateEntryInput {
        journal_code: "BQ".into(),
        entry_date: input.paid_on.clone(),
        piece_ref: piece.clone(),
        label: format!("Règlement factor {piece}"),
        lines: settlement_lines,
    };

    let tx = conn.unchecked_transaction()?;
    let cession = post_balanced_entry(&tx, &cession_input)?;
    let settlement = post_balanced_entry(&tx, &settlement_input)?;
    let lettre = soft_lettre_for_invoice(&inv);
    apply_soft_lettre(&tx, cession.id, &lettre, &input.paid_on)?;
    apply_soft_lettre(&tx, settlement.id, &lettre, &input.paid_on)?;
    if let Some(vte_id) = inv.entry_id {
        apply_soft_lettre(&tx, vte_id, &lettre, &input.paid_on)?;
    }
    tx.execute(
        "INSERT INTO payment(invoice_id, paid_on, amount_cents, method, bank_ref, entry_id,
                             fee_cents, fee_account, cession_entry_id)
         VALUES (?1, ?2, ?3, 'affacturage', ?4, ?5, ?6, ?7, ?8)",
        params![
            input.invoice_id,
            input.paid_on,
            input.amount_cents,
            input.bank_ref,
            settlement.id,
            input.fee_cents,
            fee_account,
            cession.id,
        ],
    )?;
    let payment_id = tx.last_insert_rowid();
    refresh_invoice_payment_status(&tx, input.invoice_id)?;
    tx.commit()?;
    list_payments(conn, Some(input.invoice_id))?
        .into_iter()
        .find(|p| p.id == payment_id)
        .ok_or_else(|| "Affacturage introuvable après création".into())
}

fn days_between(from: &str, to: &str) -> i32 {
    // Dates ISO AAAA-MM-JJ — écart calendaire simple via chrono
    let parse = |s: &str| {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
    };
    match (parse(from), parse(to)) {
        (Some(a), Some(b)) => (b - a).num_days() as i32,
        _ => 0,
    }
}

fn today_ymd() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

fn reminder_body(inv: &Invoice, level: i32, days_overdue: i32, due: &str) -> String {
    let num = inv
        .number
        .clone()
        .unwrap_or_else(|| format!("#{}", inv.id));
    let due_cents = (inv.ttc_cents - inv.paid_cents).max(0);
    format!(
        "Relance J+{level} — Facture {num}\n\
         Client : {} ({})\n\
         Échéance : {due} (retard {days_overdue} j)\n\
         Reste dû : {} €\n\
         Merci de régulariser votre paiement.\n\
         — SasCompta (relance manuelle / PDF)",
        inv.third_party_name,
        inv.third_party_code,
        crate::db::tax::format_cents_csv(due_cents),
    )
}

pub fn list_reminders(conn: &Connection) -> DbResult<Vec<Reminder>> {
    let today = today_ymd();
    let mut stmt = conn.prepare(
        "SELECT r.id, r.invoice_id, i.number, tp.code, tp.name, r.level, i.due_date,
                i.ttc_cents, i.paid_cents, r.sent_at, r.channel, r.body_snapshot
         FROM reminder r
         JOIN invoice i ON i.id = r.invoice_id
         JOIN third_party tp ON tp.id = i.third_party_id
         ORDER BY r.level DESC, i.due_date ASC, r.id DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let due: Option<String> = r.get(6)?;
        let ttc: i64 = r.get(7)?;
        let paid: i64 = r.get(8)?;
        let days = due
            .as_deref()
            .map(|d| days_between(d, &today).max(0))
            .unwrap_or(0);
        Ok(Reminder {
            id: r.get(0)?,
            invoice_id: r.get(1)?,
            invoice_number: r.get(2)?,
            third_party_code: r.get(3)?,
            third_party_name: r.get(4)?,
            level: r.get(5)?,
            due_date: due,
            days_overdue: days,
            amount_due_cents: (ttc - paid).max(0),
            sent_at: r.get(9)?,
            channel: r.get(10)?,
            body_snapshot: r.get(11)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// Crée les relances J+7 / J+15 / J+30 manquantes pour les factures échues non soldées.
pub fn generate_due_reminders(conn: &Connection) -> DbResult<Vec<Reminder>> {
    let today = today_ymd();
    let invoices = list_invoices(conn)?;
    let mut created_ids = Vec::new();
    for inv in invoices {
        if !matches!(
            inv.status.as_str(),
            "issued" | "sent" | "partially_paid"
        ) {
            continue;
        }
        if inv.paid_cents >= inv.ttc_cents {
            continue;
        }
        let Some(due) = inv.due_date.clone() else {
            continue;
        };
        let overdue = days_between(&due, &today);
        if overdue < 7 {
            continue;
        }
        for level in [7_i32, 15, 30] {
            if overdue < level {
                continue;
            }
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM reminder WHERE invoice_id = ?1 AND level = ?2",
                params![inv.id, level],
                |r| r.get(0),
            )?;
            if exists > 0 {
                continue;
            }
            let body = reminder_body(&inv, level, overdue, &due);
            conn.execute(
                "INSERT INTO reminder(invoice_id, level, sent_at, channel, body_snapshot)
                 VALUES (?1, ?2, NULL, 'pdf', ?3)",
                params![inv.id, level, body],
            )?;
            created_ids.push(conn.last_insert_rowid());
        }
    }
    let all = list_reminders(conn)?;
    Ok(all
        .into_iter()
        .filter(|r| created_ids.contains(&r.id))
        .collect())
}

pub fn mark_reminder_sent(conn: &Connection, id: i64) -> DbResult<Reminder> {
    let n = conn.execute(
        "UPDATE reminder SET sent_at = ?1 WHERE id = ?2 AND sent_at IS NULL",
        params![now_iso(), id],
    )?;
    if n == 0 {
        // déjà envoyée ou introuvable
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM reminder WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err("Relance introuvable".into());
        }
    }
    list_reminders(conn)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "Relance introuvable".into())
}

/// Export PDF local du corps de relance (`body_snapshot`) — pas d’email.
pub fn export_reminder_pdf(conn: &Connection, reminder_id: i64, path: &Path) -> DbResult<()> {
    let rem = list_reminders(conn)?
        .into_iter()
        .find(|r| r.id == reminder_id)
        .ok_or_else(|| "Relance introuvable".to_string())?;
    let org = crate::db::load_organization(conn)?;
    let body = rem
        .body_snapshot
        .clone()
        .unwrap_or_else(|| "(corps de relance vide)".into());
    let title = format!("Relance J+{}", rem.level);
    let inv_label = rem
        .invoice_number
        .clone()
        .unwrap_or_else(|| format!("#{}", rem.invoice_id));

    let (doc, page1, layer1) = PdfDocument::new("SasCompta Relance", Mm(210.0), Mm(PAGE_H_MM), "L1");
    let font = doc
        .add_builtin_font(BuiltinFont::Helvetica)
        .map_err(|e| format!("PDF font: {e}"))?;
    let font_bold = doc
        .add_builtin_font(BuiltinFont::HelveticaBold)
        .map_err(|e| format!("PDF font bold: {e}"))?;
    let layer = doc.get_page(page1).get_layer(layer1);

    let margin_l = 18.0_f32;
    let mut y = 270.0_f32;
    let leading = 5.2_f32;

    layer.set_fill_color(ink_color());
    layer.use_text(ascii_safe(&org.name), 12.0, Mm(margin_l), Mm(y), &font_bold);
    y -= 7.0;
    if let Some(addr) = &org.address {
        for line in addr.lines().take(3) {
            layer.use_text(ascii_safe(line), 8.0, Mm(margin_l), Mm(y), &font);
            y -= leading;
        }
    }
    y -= 6.0;
    layer.use_text(ascii_safe(&title), 16.0, Mm(margin_l), Mm(y), &font_bold);
    y -= 8.0;
    layer.use_text(
        ascii_safe(&format!(
            "Facture {inv_label} — {} ({})",
            rem.third_party_name, rem.third_party_code
        )),
        9.0,
        Mm(margin_l),
        Mm(y),
        &font,
    );
    y -= 10.0;

    for line in wrap_text_pre(&body, 92) {
        if y < 24.0 {
            break;
        }
        layer.use_text(ascii_safe(&line), 10.0, Mm(margin_l), Mm(y), &font);
        y -= leading + 0.6;
    }

    y = 18.0;
    layer.use_text(
        ascii_safe("Document généré par SasCompta — envoi manuel (pas d'email automatique)."),
        7.0,
        Mm(margin_l),
        Mm(y),
        &font,
    );

    doc.save(&mut BufWriter::new(
        File::create(path).map_err(|e| format!("PDF write: {e}"))?,
    ))
    .map_err(|e| format!("PDF save: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_demo_workspace, open_connection};
    use tempfile::tempdir;

    /// Adobe Reader « erreur 135 » = SoftMask / BBox Image XObject mal formés (printpdf).
    fn assert_commercial_pdf_adobe_safe(path: &Path) {
        let bytes = std::fs::read(path).expect("read pdf");
        assert!(
            !contains_bytes(&bytes, b"/SMask"),
            "PDF {} must not contain /SMask (Adobe error 135 / blank page)",
            path.display()
        );
        assert!(
            !contains_bytes(&bytes, b"/BBox["),
            "PDF {} must not put /BBox on Image XObject",
            path.display()
        );
        assert!(
            contains_bytes(&bytes, b"/ColorSpace/DeviceRGB"),
            "PDF {} should embed logo as DeviceRGB",
            path.display()
        );
        let logo = commercial_logo_image().expect("logo loads");
        assert!(
            logo.image.smask.is_none(),
            "commercial logo must be DeviceRGB without SoftMask"
        );
    }

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        find_bytes(haystack, needle).is_some()
    }

    #[test]
    fn line_ht_and_vat() {
        assert_eq!(compute_line_ht(1000, 2500), 2500);
        assert_eq!(compute_line_ht(2500, 1000), 2500); // 2.5 × 10 €
        assert_eq!(compute_vat_cents(10_000, 2000), 2000);
    }

    #[test]
    fn wrap_text_pre_keeps_paragraphs_and_blank_lines() {
        let notes = "Paiement à 45 jours fin de mois.\n\nPénalités : 3× taux légal.\nEscompte : néant.";
        assert_eq!(
            wrap_text_pre(notes, 92),
            vec![
                "Paiement à 45 jours fin de mois.".to_string(),
                String::new(),
                "Pénalités : 3× taux légal.".to_string(),
                "Escompte : néant.".to_string(),
            ]
        );
        // L’ancien wrap_text écrasait les retours ligne — ne plus régresser.
        assert_eq!(wrap_text(notes, 92).len(), 1);
    }

    #[test]
    fn wrap_text_pre_preserves_indent_and_soft_wraps() {
        let notes = "  • Clause A\n  • Clause B avec un libellé volontairement très long pour forcer une coupure souple sur la largeur PDF";
        let chunks = wrap_text_pre(notes, 40);
        assert_eq!(chunks[0], "  • Clause A");
        assert!(chunks[1].starts_with("  • Clause B"), "{chunks:?}");
        assert!(
            chunks.len() >= 3,
            "long line must soft-wrap: {chunks:?}"
        );
        // Espaces multiples conservés (pre-wrap).
        assert_eq!(
            wrap_text_pre("A    B", 92),
            vec!["A    B".to_string()]
        );
    }

    #[test]
    fn wrap_text_pre_does_not_panic_on_utf8_cut() {
        // Régression SC-131 : `&rest[..92]` paniquait si l’octet 92 était au milieu
        // d’un caractère multi-octets (é, €, —…) → crash Tauri à l’export PDF facture.
        let notes = "xxxéConditions permanentes paiement à 45 jours fin de mois pénalités de retard indemnité forfaitaire.";
        assert!(notes.len() > 92);
        assert!(!notes.is_char_boundary(92));
        let chunks = wrap_text_pre(notes, 92);
        assert!(chunks.len() >= 2, "{chunks:?}");
        assert_eq!(chunks.concat(), notes);
        // Soft-wrap avec accents FR typiques (ligne > 92 octets, espaces présents).
        let fr = "Paiement à 45 jours fin de mois. Pénalités de retard au taux légal. Indemnité forfaitaire de 40 € pour frais de recouvrement.";
        assert!(fr.len() > 92);
        let soft = wrap_text_pre(fr, 92);
        assert!(soft.len() >= 2, "{soft:?}");
        assert_eq!(soft.concat(), fr);
        assert!(soft.iter().all(|c| c.len() <= 92 || c.chars().count() == 1));
    }

    #[test]
    fn default_due_date_is_45j_fin_de_mois() {
        // 15/03 → fin mars (31/03) + 45 j → 15/05
        assert_eq!(
            default_due_date("2026-03-15").as_deref(),
            Some("2026-05-15")
        );
        // 01/04 → 30/04 + 45 → 14/06
        assert_eq!(
            default_due_date("2026-04-01").as_deref(),
            Some("2026-06-14")
        );
        // Décembre → fin d'année + 45 j
        assert_eq!(
            default_due_date("2026-12-20").as_deref(),
            Some("2027-02-14")
        );
        // Février non bissextile
        assert_eq!(
            default_due_date("2026-02-10").as_deref(),
            Some("2026-04-14")
        );
        assert_eq!(default_due_date("pas-une-date"), None);
    }

    #[test]
    fn quote_crud_pdf_and_convert_hooks() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bill.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let version: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, crate::db::SCHEMA_VERSION.to_string());

        let quotes = list_quotes(&conn).unwrap();
        assert!(!quotes.is_empty());
        let q = &quotes[0];
        assert_eq!(q.status, "sent");
        assert!(q.ttc_cents > q.ht_cents);

        let accepted = set_quote_status(&conn, q.id, "accepted").unwrap();
        assert_eq!(accepted.status, "accepted");

        // Devis validé : encore modifiable (lignes / client / notes).
        let mut accepted_input = CreateQuoteInput {
            third_party_id: accepted.third_party_id,
            issue_date: accepted.issue_date.clone(),
            valid_until: accepted.valid_until.clone(),
            vat_mode: accepted.vat_mode.clone(),
            notes: Some("Ajustement après validation".into()),
            legal_mentions: accepted.legal_mentions.clone(),
            lines: accepted
                .lines
                .iter()
                .map(|l| QuoteLineInput {
                    label: l.label.clone(),
                    description: l.description.clone(),
                    quantity_milli: l.quantity_milli,
                    unit: l.unit.clone(),
                    unit_price_cents: l.unit_price_cents,
                    ht_cents: l.ht_cents,
                    vat_rate_bp: l.vat_rate_bp,
                    vat_code: l.vat_code.clone(),
                    account_number: l.account_number.clone(),
                })
                .collect(),
        };
        let revised = update_quote(&conn, q.id, &accepted_input).unwrap();
        assert_eq!(revised.status, "accepted");
        assert_eq!(
            revised.notes.as_deref(),
            Some("Ajustement après validation")
        );
        // Toucher une quantité pour vérifier le recalcul.
        accepted_input.lines[0].quantity_milli = accepted_input.lines[0]
            .quantity_milli
            .saturating_mul(2);
        accepted_input.lines[0].ht_cents = 0;
        let revised2 = update_quote(&conn, q.id, &accepted_input).unwrap();
        assert!(revised2.ht_cents > revised.ht_cents);

        let inv = convert_quote_to_invoice(&conn, q.id).unwrap();
        assert_eq!(inv.status, "draft");
        assert!(inv.number.is_none()); // numéro à l'émission
        assert_eq!(inv.quote_id, Some(q.id));
        // Devis démo 2026-03-01 → 31/03 + 45 j = 2026-05-15
        assert_eq!(
            inv.due_date.as_deref(),
            Some("2026-05-15"),
            "conversion devis→facture : échéance 45 j fin de mois"
        );
        let again = convert_quote_to_invoice(&conn, q.id).unwrap();
        assert_eq!(again.id, inv.id); // idempotent

        // Après facturation : update_quote doit refuser.
        let invoiced_err = update_quote(&conn, q.id, &accepted_input).unwrap_err();
        assert!(
            invoiced_err.to_string().contains("non modifiable"),
            "expected lock after invoiced, got: {invoiced_err}"
        );

        let entry = build_invoice_entry_draft(&conn, inv.id).unwrap();
        assert_eq!(entry.status, "draft");
        assert_eq!(entry.journal_code, "VTE");
        let entry2 = build_invoice_entry_draft(&conn, inv.id).unwrap();
        assert_eq!(entry2.id, entry.id); // même draft, lignes remplacées
        let linked: i64 = conn
            .query_row(
                "SELECT entry_id FROM invoice WHERE id = ?1",
                params![inv.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked, entry.id);

        let pdf = dir.path().join("devis.pdf");
        export_quote_pdf(&conn, q.id, &pdf).unwrap();
        assert!(pdf.exists());
        assert!(pdf.metadata().unwrap().len() > 100);
        assert_commercial_pdf_adobe_safe(&pdf);
        // Helpers calés sur la référence 3PSI
        assert_eq!(money_fr(350_000), "3 500,00 €");
        assert_eq!(spaced_siren("933627960"), "933 627 960");
        assert_eq!(
            city_from_address(Some("60 rue François 1er\n75008 Paris, FR")).as_deref(),
            Some("Paris")
        );
        assert!(
            commercial_footer_left(&crate::db::load_organization(&conn).unwrap())
                .contains('·'),
            "pied de page avec point médian"
        );
    }

    #[test]
    fn cannot_delete_non_draft() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bill2.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let q = list_quotes(&conn).unwrap().into_iter().next().unwrap();
        assert!(delete_quote(&conn, q.id).is_err());
    }

    #[test]
    fn issue_autoliquidation_chantier_draft_has_no_44571() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("auto-vte.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-08-01".into(),
                due_date: None,
                service_date: None,
                vat_mode: "autoliquidation_chantier".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Travaux chantier".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 50_000,
                    ht_cents: 50_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20R".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        assert_eq!(draft.vat_cents, 0);
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let entry = ledger::get_entry(&conn, issued.entry_id.unwrap()).unwrap();
        assert_eq!(entry.status, "draft");
        assert!(!entry.lines.iter().any(|l| l.account_number.starts_with("44571")));
        assert!(!entry.lines.iter().any(|l| l.account_number.starts_with("4452")));
        let d: i64 = entry.lines.iter().map(|l| l.debit_cents).sum();
        let c: i64 = entry.lines.iter().map(|l| l.credit_cents).sum();
        assert_eq!(d, c);
        assert_eq!(d, 50_000);
    }

    #[test]
    fn invoice_pdf_notes_preserve_line_breaks_like_preview() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("notes-layout.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let notes = "Paiement a 45 jours fin de mois.\n\nPenalites de retard : taux legal.\nEscompte pour paiement anticipe : neant.";
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-06-01".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: Some(notes.into()),
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Prestation".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 10_000,
                    ht_cents: 10_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let pdf = dir.path().join("facture-notes.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Paiement a 45 jours fin de mois."),
            "missing first paragraph in {text}"
        );
        assert!(
            text.contains("Penalites de retard : taux legal."),
            "missing second paragraph in {text}"
        );
        assert!(
            text.contains("Escompte pour paiement anticipe : neant."),
            "missing third paragraph in {text}"
        );
        // Régression : l’ancien wrap_text fusionnait les CR en une seule ligne.
        let collapsed = "Paiement a 45 jours fin de mois. Penalites de retard";
        assert!(
            !text.contains(collapsed),
            "notes must keep line breaks (found collapsed run) in {text}"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn invoice_pdf_falls_back_to_permanent_billing_notes() {
        // SC-139 : facture sans snapshot notes → afficher le texte de base société.
        let dir = tempdir().unwrap();
        let path = dir.path().join("notes-permanent-fallback.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let bibby = "En votre reglement a Bibby Factor.\nIBAN FR7611111222223333444455556.\nPenalites de retard : taux legal.";
        crate::db::set_invoice_billing_notes(&conn, Some(bibby.into())).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // notes: None — crée quand même un snapshot depuis la permanente.
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-06-06".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Prestation".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 10_000,
                    ht_cents: 10_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        assert_eq!(draft.notes.as_deref(), Some(bibby));
        // Simule une ancienne facture émise sans snapshot (notes vidées).
        conn.execute(
            "UPDATE invoice SET notes = NULL WHERE id = ?1",
            params![draft.id],
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        assert!(issued.notes.is_none());
        let pdf = dir.path().join("facture-permanent-fallback.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Conditions de facturation"),
            "missing conditions title in {text}"
        );
        assert!(
            text.contains("En votre reglement a Bibby Factor."),
            "missing permanente body in {text}"
        );
        assert!(
            text.contains("IBAN FR7611111222223333444455556."),
            "missing permanente IBAN line in {text}"
        );
        assert_eq!(
            count_pdf_pages(&pdf),
            1,
            "permanent-notes fallback must stay on one A4 page"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn invoice_pdf_includes_line_detail_like_preview() {
        // SC-137 : titre + détail de ligne visibles dans l’aperçu live et le PDF.
        let dir = tempdir().unwrap();
        let path = dir.path().join("line-detail.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-06-03".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Contrat maintenance annuelle".into(),
                    description: Some(
                        "Visites periodiques\nRapport d'intervention\n\nPieces detachees exclues"
                            .into(),
                    ),
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 120_000,
                    ht_cents: 120_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let pdf = dir.path().join("facture-line-detail.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Contrat maintenance annuelle"),
            "missing line title in {text}"
        );
        assert!(
            text.contains("Visites periodiques"),
            "missing detail line 1 in {text}"
        );
        assert!(
            text.contains("Rapport d'intervention"),
            "missing detail line 2 in {text}"
        );
        assert!(
            text.contains("Pieces detachees exclues"),
            "missing detail line 3 in {text}"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn invoice_pdf_notes_still_drawn_when_page_is_crowded() {
        // SC-137 : ancien rendu omettait silencieusement le cadre
        // « Conditions de facturation » si box_bot < pied de page.
        let dir = tempdir().unwrap();
        let path = dir.path().join("notes-crowded.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let notes = "Paiement a 45 jours fin de mois.\n\nPenalites de retard : taux legal.\nEscompte pour paiement anticipe : neant.\nIndemnite forfaitaire de 40 euros.\nClause de reserve de propriete.";
        let mut lines = Vec::new();
        for i in 1..=12 {
            lines.push(InvoiceLineInput {
                label: format!("Poste technique titre {i}"),
                description: Some(format!(
                    "Detail intervention {i} ligne A\nDetail intervention {i} ligne B\nDetail intervention {i} ligne C"
                )),
                quantity_milli: 1000,
                unit: "u".into(),
                unit_price_cents: 10_000,
                ht_cents: 10_000,
                vat_rate_bp: 2000,
                vat_code: Some("T20C".into()),
                account_number: "706".into(),
                analytic_code: None,
            });
        }
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-06-04".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: Some(notes.into()),
                legal_mentions: None,
                purchase_order_number: None,
                lines,
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let pdf = dir.path().join("facture-notes-crowded.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Conditions de facturation"),
            "missing conditions title in {text}"
        );
        assert!(
            text.contains("Paiement a 45 jours fin de mois."),
            "missing notes body in {text}"
        );
        assert!(
            text.contains("Clause de reserve de propriete."),
            "missing notes tail in {text}"
        );
        assert!(
            text.contains("Detail intervention 12 ligne C"),
            "missing crowded line detail in {text}"
        );
        // SC-143 : densification — 12 postes + notes doivent tenir sur 1 page A4.
        assert_eq!(
            count_pdf_pages(&pdf),
            1,
            "crowded standard invoice must fit on one A4 page"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn invoice_pdf_standard_with_bibby_notes_fits_one_a4_page() {
        // SC-143 : facture type (quelques lignes + conditions Bibby) → 1 page A4.
        let dir = tempdir().unwrap();
        let path = dir.path().join("one-page-bibby.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let bibby = "En votre reglement a Bibby Factor France.\nIBAN FR76 3000 4000 5000 6000 7000 189\nBIC : BNPAFRPP\n\nPaiement a 45 jours fin de mois.\nPenalites de retard : taux legal.\nIndemnite forfaitaire de 40 euros pour frais de recouvrement.\nEscompte pour paiement anticipe : neant.";
        crate::db::set_invoice_billing_notes(&conn, Some(bibby.into())).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-12-04".into(),
                due_date: Some("2027-02-18".into()),
                service_date: None,
                vat_mode: "normale".into(),
                notes: None, // snapshot depuis permanente
                legal_mentions: None,
                purchase_order_number: Some("BC-1234".into()),
                lines: vec![
                    InvoiceLineInput {
                        label: "Prestation ingenierie incendie".into(),
                        description: Some(
                            "Etude de dimensionnement\nRapport de conformite".into(),
                        ),
                        quantity_milli: 1000,
                        unit: "u".into(),
                        unit_price_cents: 350_000,
                        ht_cents: 350_000,
                        vat_rate_bp: 2000,
                        vat_code: Some("T20C".into()),
                        account_number: "706".into(),
                        analytic_code: None,
                    },
                    InvoiceLineInput {
                        label: "Frais de deplacement".into(),
                        description: None,
                        quantity_milli: 2000,
                        unit: "u".into(),
                        unit_price_cents: 45_000,
                        ht_cents: 90_000,
                        vat_rate_bp: 2000,
                        vat_code: Some("T20C".into()),
                        account_number: "706".into(),
                        analytic_code: None,
                    },
                ],
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let num = issued.number.as_deref().unwrap_or("");
        assert!(
            num.starts_with("F2026-12"),
            "expected F2026-12NN style number, got {num}"
        );
        let pdf = dir.path().join("facture-bibby-one-page.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Conditions de facturation"),
            "missing conditions in {text}"
        );
        assert!(
            text.contains("En votre reglement a Bibby Factor France."),
            "missing Bibby notes in {text}"
        );
        assert!(
            text.contains("Prestation ingenierie incendie"),
            "missing line in {text}"
        );
        assert_eq!(
            count_pdf_pages(&pdf),
            1,
            "standard Bibby invoice must be exactly one A4 page"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn invoice_pdf_extreme_line_count_may_paginate_after_min_density() {
        // SC-143 : cas extrême — dens. plancher atteinte → overflow contrôlé (pages 2+).
        let dir = tempdir().unwrap();
        let path = dir.path().join("extreme-lines.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let notes = "Conditions permanentes Bibby Factor.\nPaiement a 45 jours fin de mois.\nPenalites de retard : taux legal.";
        let mut lines = Vec::new();
        for i in 1..=40 {
            lines.push(InvoiceLineInput {
                label: format!("Poste extreme titre detaille numero {i}"),
                description: Some(format!(
                    "Description longue poste {i} ligne A avec precisions techniques\nDescription longue poste {i} ligne B suite intervention\nDescription longue poste {i} ligne C pieces et main d'oeuvre"
                )),
                quantity_milli: 1000,
                unit: "u".into(),
                unit_price_cents: 10_000,
                ht_cents: 10_000,
                vat_rate_bp: 2000,
                vat_code: Some("T20C".into()),
                account_number: "706".into(),
                analytic_code: None,
            });
        }
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-06-05".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: Some(notes.into()),
                legal_mentions: None,
                purchase_order_number: None,
                lines,
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let pdf = dir.path().join("facture-extreme.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Conditions de facturation"),
            "notes must remain visible even when paginated: {text}"
        );
        assert!(
            text.contains("Poste extreme titre detaille numero 40"),
            "last extreme line must remain visible: {text}"
        );
        let pages = count_pdf_pages(&pdf);
        assert!(
            pages >= 2,
            "extreme line count must overflow after min density, got {pages} page(s)"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn invoice_pdf_notes_utf8_long_line_does_not_panic() {
        // SC-131 : conditions FR longues (>92 octets) avec accents — l’ancien
        // wrap_line_pre paniquait (`byte index is not a char boundary`) et
        // faisait crasher le process Tauri à l’export / impression PDF.
        let dir = tempdir().unwrap();
        let path = dir.path().join("notes-utf8.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let notes = "Paiement à 45 jours fin de mois. Pénalités de retard au taux légal. Indemnité forfaitaire de 40 € pour frais de recouvrement. Escompte pour paiement anticipé : néant.";
        assert!(notes.len() > 92);
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-06-02".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: Some(notes.into()),
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Prestation".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 10_000,
                    ht_cents: 10_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let pdf = dir.path().join("facture-notes-utf8.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        let text = pdf_extract::extract_text(&pdf).expect("extract pdf text");
        assert!(
            text.contains("Paiement à 45 jours fin de mois."),
            "missing notes start in {text}"
        );
        assert!(
            text.contains("40 €") || text.contains("40"),
            "missing forfait in {text}"
        );
        assert_commercial_pdf_adobe_safe(&pdf);
    }

    #[test]
    fn issue_numbering_credit_note_and_deposit() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bill3.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo invoice");
        assert!(draft.number.is_none());

        let issued = issue_invoice(&conn, draft.id).unwrap();
        assert_eq!(issued.status, "issued");
        let num = issued.number.as_deref().unwrap();
        // Date démo facture = 2026-04-01 → F2026-04NN
        assert!(num.starts_with("F2026-04"), "{num}");
        assert!(issued.entry_id.is_some()); // VTE draft auto

        let entry = get_invoice(&conn, issued.id).unwrap();
        let entry_id = entry.entry_id.unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM entry WHERE id = ?1",
                params![entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "draft");

        // Regenerate VTE = same draft id
        let rebuilt = build_invoice_entry_draft(&conn, issued.id).unwrap();
        assert_eq!(rebuilt.id, entry_id);

        let credit = create_credit_note(&conn, issued.id).unwrap();
        assert_eq!(credit.kind, "credit_note");
        assert_eq!(credit.status, "draft");
        assert_eq!(credit.parent_invoice_id, Some(issued.id));
        let credit_issued = issue_invoice(&conn, credit.id).unwrap();
        let credit_num = credit_issued.number.as_deref().unwrap();
        assert!(
            credit_num.starts_with("F2026-"),
            "avoir annuel FAAAA-MMNN, got {credit_num}"
        );
        assert_ne!(credit_num, num, "avoir ≠ facture d’origine");

        let deposit = create_deposit_invoice(
            &conn,
            issued.id,
            50_000,
            2000,
            Some("T20C".into()),
        )
        .unwrap();
        assert_eq!(deposit.kind, "deposit");
        assert_eq!(deposit.lines[0].account_number, "4191");
        let dep_issued = issue_invoice(&conn, deposit.id).unwrap();
        let dep_num = dep_issued.number.as_deref().unwrap();
        assert!(
            dep_num.starts_with("F2026-"),
            "acompte annuel FAAAA-MMNN, got {dep_num}"
        );
        assert_ne!(dep_num, num);
        assert_ne!(dep_num, credit_num);

        let pdf = dir.path().join("facture.pdf");
        export_invoice_pdf(&conn, issued.id, &pdf).unwrap();
        assert!(pdf.exists());
        assert_commercial_pdf_adobe_safe(&pdf);

        // Pas de double post silencieux
        ledger::post_entry(&conn, entry_id).unwrap();
        assert!(build_invoice_entry_draft(&conn, issued.id).is_err());
    }

    #[test]
    fn update_invoice_issue_date_syncs_linked_entry() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("invoice-date-only.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo draft");
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let entry_id = issued.entry_id.expect("VTE draft");
        ledger::post_entry(&conn, entry_id).unwrap();

        let updated = update_invoice_issue_date(&conn, issued.id, "2026-02-10").unwrap();
        assert_eq!(updated.issue_date, "2026-02-10");
        assert_eq!(updated.ht_cents, issued.ht_cents);
        assert_eq!(updated.third_party_id, issued.third_party_id);
        assert_eq!(updated.lines.len(), issued.lines.len());

        let entry_date: String = conn
            .query_row(
                "SELECT entry_date FROM entry WHERE id = ?1",
                params![entry_id],
                |r| r.get(0),
            )
            .unwrap();
        let piece_date: String = conn
            .query_row(
                "SELECT piece_date FROM entry WHERE id = ?1",
                params![entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(entry_date, "2026-02-10");
        assert_eq!(piece_date, "2026-02-10");

        let empty = update_invoice_issue_date(&conn, issued.id, "  ").unwrap_err();
        assert!(
            empty.to_string().contains("Date facture")
                || empty.to_string().contains("pièce"),
            "got: {empty}"
        );
    }

    fn mark_invoice_imported(conn: &Connection, id: i64) {
        conn.execute(
            "UPDATE invoice SET source = 'import', document_import_id = 42 WHERE id = ?1",
            params![id],
        )
        .unwrap();
    }

    fn invoice_input_from(inv: &Invoice, ht_cents: i64, vat_rate_bp: i32) -> CreateInvoiceInput {
        let line = inv.lines.first().expect("line");
        CreateInvoiceInput {
            kind: inv.kind.clone(),
            third_party_id: inv.third_party_id,
            quote_id: inv.quote_id,
            parent_invoice_id: inv.parent_invoice_id,
            issue_date: inv.issue_date.clone(),
            due_date: inv.due_date.clone(),
            service_date: inv.service_date.clone(),
            vat_mode: inv.vat_mode.clone(),
            notes: inv.notes.clone(),
            legal_mentions: inv.legal_mentions.clone(),
            purchase_order_number: inv.purchase_order_number.clone(),
            lines: vec![InvoiceLineInput {
                label: line.label.clone(),
                description: line.description.clone(),
                quantity_milli: 1000,
                unit: "u".into(),
                unit_price_cents: ht_cents,
                ht_cents,
                vat_rate_bp,
                vat_code: line.vat_code.clone(),
                account_number: line.account_number.clone(),
                analytic_code: None,
            }],
        }
    }

    #[test]
    fn update_imported_paid_invoice_hitl_resync_vte() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("import-paid-resync.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo draft");
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let old_entry = issued.entry_id.expect("VTE");
        ledger::post_entry(&conn, old_entry).unwrap();
        mark_invoice_imported(&conn, issued.id);
        conn.execute(
            "UPDATE invoice SET status = 'paid', paid_cents = ttc_cents WHERE id = ?1",
            params![issued.id],
        )
        .unwrap();
        let paid = get_invoice(&conn, issued.id).unwrap();
        assert_eq!(paid.status, "paid");
        assert_eq!(paid.source, "import");

        // Changement de tiers (classification client) sans toucher aux montants → reste payée.
        let other_customer: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE kind = 'customer' AND id != ?1 LIMIT 1",
                params![paid.third_party_id],
                |r| r.get(0),
            )
            .unwrap();
        let mut input = invoice_input_from(&paid, paid.ht_cents, 2000);
        input.third_party_id = other_customer;
        input.notes = Some("Correction import payé".into());
        input.lines[0].label = "Prestation corrigée (import)".into();

        let refused = update_imported_invoice(&conn, paid.id, &input, false).unwrap_err();
        assert!(
            refused.to_string().contains(IMPORTED_INVOICE_HITL_RESYNC),
            "got: {refused}"
        );

        let updated = update_imported_invoice(&conn, paid.id, &input, true).unwrap();
        assert_eq!(updated.status, "paid");
        assert_eq!(updated.ht_cents, paid.ht_cents);
        assert_eq!(updated.ttc_cents, paid.ttc_cents);
        assert_eq!(updated.paid_cents, paid.paid_cents);
        assert_eq!(updated.third_party_id, other_customer);
        let new_entry = updated.entry_id.expect("new VTE");
        assert_ne!(new_entry, old_entry);
        let new_status: String = conn
            .query_row(
                "SELECT status FROM entry WHERE id = ?1",
                params![new_entry],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(new_status, "posted");
        let rev: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry WHERE reversal_of_id = ?1 AND status = 'posted'",
                params![old_entry],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rev, 1, "ancienne VTE contrepassée");

        // Native non-importée : refus.
        let other = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.id != paid.id && i.source != "import")
            .expect("native");
        let native_err =
            update_imported_invoice(&conn, other.id, &invoice_input_from(&other, 1000, 2000), true)
                .unwrap_err();
        assert!(
            native_err.to_string().contains("importées"),
            "got: {native_err}"
        );
    }

    #[test]
    fn update_imported_invoice_refuses_ttc_below_paid() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("import-paid-ttc-guard.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo draft");
        let issued = issue_invoice(&conn, draft.id).unwrap();
        if let Some(eid) = issued.entry_id {
            ledger::post_entry(&conn, eid).unwrap();
        }
        mark_invoice_imported(&conn, issued.id);
        conn.execute(
            "UPDATE invoice SET status = 'paid', paid_cents = ttc_cents WHERE id = ?1",
            params![issued.id],
        )
        .unwrap();
        let paid = get_invoice(&conn, issued.id).unwrap();
        let input = invoice_input_from(&paid, (paid.ht_cents / 2).max(100), 2000);
        let err = update_imported_invoice(&conn, paid.id, &input, true).unwrap_err();
        assert!(
            err.to_string().contains("encaissements") || err.to_string().contains("TTC"),
            "got: {err}"
        );
    }

    #[test]
    fn unvalidate_draft_vte_then_reissue_keeps_number() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("unvalidate-draft.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo invoice");
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let num = issued.number.clone().expect("number");
        let vte = issued.entry_id.expect("vte draft");

        let back = unvalidate_invoice(&conn, issued.id).unwrap();
        assert_eq!(back.status, "draft");
        assert_eq!(back.number.as_deref(), Some(num.as_str()));
        assert!(back.entry_id.is_none());
        let gone: Option<i64> = conn
            .query_row(
                "SELECT id FROM entry WHERE id = ?1",
                params![vte],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert!(gone.is_none(), "brouillon VTE doit être supprimé");

        // Numérotée → suppression interdite
        let del_err = delete_invoice(&conn, back.id).unwrap_err();
        assert!(
            del_err.to_string().contains("numérotée"),
            "got: {del_err}"
        );

        let reissued = issue_invoice(&conn, back.id).unwrap();
        assert_eq!(reissued.status, "issued");
        assert_eq!(reissued.number.as_deref(), Some(num.as_str()));
        assert!(reissued.entry_id.is_some());
    }

    #[test]
    fn unvalidate_posted_vte_reverses_and_blocks_if_paid_or_children() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("unvalidate-posted.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let num = issued.number.clone().unwrap();
        let vte = issued.entry_id.unwrap();
        ledger::post_entry(&conn, vte).unwrap();

        let credit = create_credit_note(&conn, issued.id).unwrap();
        let child_err = unvalidate_invoice(&conn, issued.id).unwrap_err();
        assert!(
            child_err.to_string().contains("Acompte")
                || child_err.to_string().contains("avoir"),
            "got: {child_err}"
        );
        delete_invoice(&conn, credit.id).unwrap();

        let back = unvalidate_invoice(&conn, issued.id).unwrap();
        assert_eq!(back.status, "draft");
        assert_eq!(back.number.as_deref(), Some(num.as_str()));
        assert!(back.entry_id.is_none());

        let vte_status: String = conn
            .query_row(
                "SELECT status FROM entry WHERE id = ?1",
                params![vte],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vte_status, "posted");
        let rev_id: i64 = conn
            .query_row(
                "SELECT id FROM entry WHERE reversal_of_id = ?1",
                params![vte],
                |r| r.get(0),
            )
            .unwrap();
        let rev_status: String = conn
            .query_row(
                "SELECT status FROM entry WHERE id = ?1",
                params![rev_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rev_status, "posted");

        // Réémission après contrepassation
        let reissued = issue_invoice(&conn, back.id).unwrap();
        assert_eq!(reissued.number.as_deref(), Some(num.as_str()));
        let new_vte = reissued.entry_id.unwrap();
        assert_ne!(new_vte, vte);
        ledger::post_entry(&conn, new_vte).unwrap();

        let _pay = record_payment(
            &conn,
            &CreatePaymentInput {
                invoice_id: reissued.id,
                paid_on: "2026-04-10".into(),
                amount_cents: reissued.ttc_cents / 2,
                method: "virement".into(),
                bank_ref: Some("VIR-UV".into()),
            },
        )
        .unwrap();
        let paid_err = unvalidate_invoice(&conn, reissued.id).unwrap_err();
        assert!(
            paid_err.to_string().contains("encaissement")
                || paid_err.to_string().contains("Paiement")
                || paid_err.to_string().contains("payé"),
            "got: {paid_err}"
        );
    }

    #[test]
    fn payment_bq_soft_lettre_and_reminders() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("pay.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .unwrap();
        // échéance passée pour relances
        conn.execute(
            "UPDATE invoice SET due_date = '2026-01-01' WHERE id = ?1",
            params![draft.id],
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let vte = issued.entry_id.unwrap();
        ledger::post_entry(&conn, vte).unwrap();

        let pay = record_payment(
            &conn,
            &CreatePaymentInput {
                invoice_id: issued.id,
                paid_on: "2026-04-10".into(),
                amount_cents: issued.ttc_cents / 2,
                method: "virement".into(),
                bank_ref: Some("VIR-1".into()),
            },
        )
        .unwrap();
        assert!(pay.entry_id.is_some());
        let expected_lettre = issued.number.as_ref().unwrap().replace('-', "");
        assert_eq!(pay.lettre.as_deref(), Some(expected_lettre.as_str()));
        let partial = get_invoice(&conn, issued.id).unwrap();
        assert_eq!(partial.status, "partially_paid");

        // même lettre soft sur VTE
        let vte_lettre: String = conn
            .query_row(
                "SELECT ecriture_lettre FROM entry WHERE id = ?1",
                params![vte],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vte_lettre, pay.lettre.unwrap());

        let bq_id = pay.entry_id.unwrap();
        let bq = ledger::get_entry(&conn, bq_id).unwrap();
        assert_eq!(bq.journal_code, "BQ");
        assert_eq!(
            bq.status, "posted",
            "encaissement doit poster la BQ pour aligner paid et Grand livre"
        );
        assert!(bq.ecriture_num.as_deref().unwrap_or("").starts_with("BQ-"));
        // N° de virement fourni → pièce BQ visible au livre journal.
        assert_eq!(bq.piece_ref, "VIR-1");
        assert_eq!(pay.bank_ref.as_deref(), Some("VIR-1"));

        let rest = get_invoice(&conn, issued.id).unwrap();
        let pay2 = record_payment(
            &conn,
            &CreatePaymentInput {
                invoice_id: issued.id,
                paid_on: "2026-04-15".into(),
                amount_cents: rest.ttc_cents - rest.paid_cents,
                method: "cheque".into(),
                bank_ref: None,
            },
        )
        .unwrap();
        assert!(pay2.bank_ref.is_none());
        // Sans n° de virement : pièce BQ = n° facture (pas de blocage).
        let bq2 = ledger::get_entry(&conn, pay2.entry_id.unwrap()).unwrap();
        assert_eq!(bq2.piece_ref, issued.number.as_ref().unwrap().as_str());
        assert_eq!(get_invoice(&conn, issued.id).unwrap().status, "paid");

        // Relances : facture soldée → pas de nouvelle ; créer une autre échue
        // (dates dans l'exercice ouvert 2026 — la VTE refuse une date hors exercice)
        let other = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: issued.third_party_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-01-05".into(),
                due_date: Some("2026-01-10".into()),
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Prestation".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 10_000,
                    ht_cents: 10_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let other = issue_invoice(&conn, other.id).unwrap();
        let created = generate_due_reminders(&conn).unwrap();
        assert!(!created.is_empty());
        assert!(created.iter().any(|r| r.invoice_id == other.id && r.level == 7));
        assert!(created.iter().any(|r| r.level == 30));
        let again = generate_due_reminders(&conn).unwrap();
        assert!(again.is_empty()); // idempotent
        let first = list_reminders(&conn)
            .unwrap()
            .into_iter()
            .find(|r| r.invoice_id == other.id && r.level == 7)
            .unwrap();
        let marked = mark_reminder_sent(&conn, first.id).unwrap();
        assert!(marked.sent_at.is_some());

        let pdf = dir.path().join("relance.pdf");
        export_reminder_pdf(&conn, first.id, &pdf).unwrap();
        assert!(pdf.exists());
        assert!(pdf.metadata().unwrap().len() > 100);
        let bytes = std::fs::read(&pdf).unwrap();
        assert!(
            !contains_bytes(&bytes, b"/SMask"),
            "relance PDF must stay Adobe-safe (no SoftMask)"
        );
    }

    #[test]
    fn factoring_cession_467_411_and_settlement_fees() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("factor.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        let vte = issued.entry_id.unwrap();
        ledger::post_entry(&conn, vte).unwrap();

        let share = issued.ttc_cents;
        let fee = (share / 50).max(1); // ~2 %
        let net = share - fee;
        let pay = record_factoring(
            &conn,
            &CreateFactoringInput {
                invoice_id: issued.id,
                paid_on: "2026-04-12".into(),
                amount_cents: share,
                fee_cents: fee,
                fee_account: Some("622".into()),
                bank_ref: Some("FACTOR-1".into()),
            },
        )
        .unwrap();
        assert_eq!(pay.method, "affacturage");
        assert_eq!(pay.amount_cents, share);
        assert_eq!(pay.fee_cents, fee);
        assert_eq!(pay.fee_account.as_deref(), Some("622"));
        let expected_lettre = issued.number.as_ref().unwrap().replace('-', "");
        assert_eq!(pay.lettre.as_deref(), Some(expected_lettre.as_str()));

        let paid = get_invoice(&conn, issued.id).unwrap();
        assert_eq!(paid.status, "paid");
        assert_eq!(paid.paid_cents, share);

        let cession_id = pay.cession_entry_id.expect("OD cession");
        let cession = ledger::get_entry(&conn, cession_id).unwrap();
        assert_eq!(cession.journal_code, "OD");
        assert_eq!(cession.status, "posted");
        let d467: i64 = cession
            .lines
            .iter()
            .filter(|l| l.account_number == "467")
            .map(|l| l.debit_cents)
            .sum();
        let c411: i64 = cession
            .lines
            .iter()
            .filter(|l| l.account_number == "411")
            .map(|l| l.credit_cents)
            .sum();
        assert_eq!(d467, share);
        assert_eq!(c411, share);

        let bq_id = pay.entry_id.expect("BQ règlement");
        let bq = ledger::get_entry(&conn, bq_id).unwrap();
        assert_eq!(bq.journal_code, "BQ");
        assert_eq!(bq.status, "posted");
        let d512: i64 = bq
            .lines
            .iter()
            .filter(|l| l.account_number == "512")
            .map(|l| l.debit_cents)
            .sum();
        let d622: i64 = bq
            .lines
            .iter()
            .filter(|l| l.account_number == "622")
            .map(|l| l.debit_cents)
            .sum();
        let c467: i64 = bq
            .lines
            .iter()
            .filter(|l| l.account_number == "467")
            .map(|l| l.credit_cents)
            .sum();
        assert_eq!(d512, net);
        assert_eq!(d622, fee);
        assert_eq!(c467, share);

        // rejet si commission ≥ montant cédé
        let other = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: issued.third_party_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-04-01".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Prestation".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 5_000,
                    ht_cents: 5_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let other = issue_invoice(&conn, other.id).unwrap();
        assert!(record_factoring(
            &conn,
            &CreateFactoringInput {
                invoice_id: other.id,
                paid_on: "2026-04-12".into(),
                amount_cents: other.ttc_cents,
                fee_cents: other.ttc_cents,
                fee_account: None,
                bank_ref: None,
            },
        )
        .is_err());
    }

    #[test]
    fn configure_next_invoice_numbers_and_allocate() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("seq.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let listed = list_document_sequences(&conn).unwrap();
        assert_eq!(listed.len(), DOCUMENT_SEQUENCE_KINDS.len());
        let fact = listed.iter().find(|s| s.kind == "FACT").unwrap();
        assert_eq!(fact.next_num, 1);
        assert!(
            fact.preview.starts_with("F2026-") && fact.preview.ends_with("01"),
            "{}",
            fact.preview
        );

        // Continuer une série externe : prochain = 42 → F2026-MM42
        let updated = set_document_sequences(
            &conn,
            &[
                SetDocumentSequenceInput {
                    kind: "FACT".into(),
                    next_num: 42,
                },
                SetDocumentSequenceInput {
                    kind: "DEV".into(),
                    next_num: 7,
                },
            ],
        )
        .unwrap();
        let fact_preview = &updated.iter().find(|s| s.kind == "FACT").unwrap().preview;
        assert!(fact_preview.ends_with("42"), "{fact_preview}");
        assert!(fact_preview.starts_with("F2026-"), "{fact_preview}");
        let dev_preview = &updated.iter().find(|s| s.kind == "DEV").unwrap().preview;
        assert!(dev_preview.starts_with("D2026-"), "{dev_preview}");
        assert!(dev_preview.ends_with("07"), "{dev_preview}");

        let draft = list_invoices(&conn)
            .unwrap()
            .into_iter()
            .find(|i| i.status == "draft")
            .expect("demo invoice");
        let issued = issue_invoice(&conn, draft.id).unwrap();
        // issue_date démo = 2026-04-01
        assert_eq!(issued.number.as_deref(), Some("F2026-0442"));

        let after = list_document_sequences(&conn).unwrap();
        let fact_after = after.iter().find(|s| s.kind == "FACT").unwrap();
        assert_eq!(fact_after.next_num, 43);
        assert_eq!(fact_after.min_next_num, 43);

        // Impossible de redescendre sous un numéro déjà émis
        let err = set_document_sequences(
            &conn,
            &[SetDocumentSequenceInput {
                kind: "FACT".into(),
                next_num: 42,
            }],
        )
        .unwrap_err();
        assert!(err.to_string().contains("≥ 43"), "{err}");

        let deposit = create_deposit_invoice(&conn, issued.id, 10_000, 2000, None).unwrap();
        let dep_issued = issue_invoice(&conn, deposit.id).unwrap();
        assert_eq!(dep_issued.number.as_deref(), Some("F2026-0443"));

        let credit = create_credit_note(&conn, issued.id).unwrap();
        let credit_issued = issue_invoice(&conn, credit.id).unwrap();
        assert_eq!(credit_issued.number.as_deref(), Some("F2026-0444"));
    }

    #[test]
    fn annual_sequence_format_and_year_rollover() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rollover.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let line = InvoiceLineInput {
            label: "Prestation".into(),
            description: None,
            quantity_milli: 1000,
            unit: "u".into(),
            unit_price_cents: 10_000,
            ht_cents: 10_000,
            vat_rate_bp: 2000,
            vat_code: Some("T20C".into()),
            account_number: "706".into(),
            analytic_code: None,
        };

        let nov = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-11-15".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![line.clone()],
            },
        )
        .unwrap();
        let nov_issued = issue_invoice(&conn, nov.id).unwrap();
        assert_eq!(nov_issued.number.as_deref(), Some("F2026-1101"));

        let dec = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-12-20".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![line.clone()],
            },
        )
        .unwrap();
        let dec_issued = issue_invoice(&conn, dec.id).unwrap();
        // Même année civile → compteur continue, mois = décembre
        assert_eq!(dec_issued.number.as_deref(), Some("F2026-1202"));

        // Rollover calendaire 2027 : allocation seule (l'émission complète
        // exige un exercice ouvert couvrant la date — testé ailleurs).
        let n27 = allocate_document_number(&conn, "FACT", "2027-01-05").unwrap();
        assert_eq!(n27, "F2027-0101");

        // Devis : série séparée, préfixe D, même format annuel
        let q = create_quote(
            &conn,
            &CreateQuoteInput {
                third_party_id: client_id,
                issue_date: "2026-11-01".into(),
                valid_until: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                lines: vec![QuoteLineInput {
                    label: "Étude".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 5_000,
                    ht_cents: 0,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                }],
            },
        )
        .unwrap();
        // Seed démo a déjà un devis D2026-0301 → prochain = 02
        assert_eq!(q.number, "D2026-1102");

        let q27 = create_quote(
            &conn,
            &CreateQuoteInput {
                third_party_id: client_id,
                issue_date: "2027-02-10".into(),
                valid_until: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                lines: vec![QuoteLineInput {
                    label: "Étude 2027".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 5_000,
                    ht_cents: 0,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                }],
            },
        )
        .unwrap();
        assert_eq!(q27.number, "D2027-0201");
    }

    #[test]
    fn preserves_legacy_prefixed_numbers_when_continuing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("legacy-seq.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // Simule une facture déjà émise hors nouveau format
        conn.execute(
            "UPDATE invoice SET number = 'FACT-2026-0041', status = 'issued'
             WHERE id = (SELECT id FROM invoice WHERE status = 'draft' LIMIT 1)",
            [],
        )
        .unwrap();

        let listed = list_document_sequences(&conn).unwrap();
        let fact = listed.iter().find(|s| s.kind == "FACT").unwrap();
        assert_eq!(fact.min_next_num, 42);

        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-11-01".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Suite".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 1_000,
                    ht_cents: 1_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        assert_eq!(issued.number.as_deref(), Some("F2026-1142"));
    }

    #[test]
    fn preserves_dashed_aaaa_mm_nnnn_when_continuing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("dashed-seq.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // Simule une facture déjà émise au format 0.6.8
        conn.execute(
            "UPDATE invoice SET number = '2026-10-0041', status = 'issued'
             WHERE id = (SELECT id FROM invoice WHERE status = 'draft' LIMIT 1)",
            [],
        )
        .unwrap();

        let listed = list_document_sequences(&conn).unwrap();
        let fact = listed.iter().find(|s| s.kind == "FACT").unwrap();
        assert_eq!(fact.min_next_num, 42);

        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let draft = create_invoice(
            &conn,
            &CreateInvoiceInput {
                kind: "standard".into(),
                third_party_id: client_id,
                quote_id: None,
                parent_invoice_id: None,
                issue_date: "2026-11-01".into(),
                due_date: None,
                service_date: None,
                vat_mode: "normale".into(),
                notes: None,
                legal_mentions: None,
                purchase_order_number: None,
                lines: vec![InvoiceLineInput {
                    label: "Suite".into(),
                    description: None,
                    quantity_milli: 1000,
                    unit: "u".into(),
                    unit_price_cents: 1_000,
                    ht_cents: 1_000,
                    vat_rate_bp: 2000,
                    vat_code: Some("T20C".into()),
                    account_number: "706".into(),
                    analytic_code: None,
                }],
            },
        )
        .unwrap();
        let issued = issue_invoice(&conn, draft.id).unwrap();
        assert_eq!(issued.number.as_deref(), Some("F2026-1142"));
        // L’ancien numéro reste tel quel
        let old: String = conn
            .query_row(
                "SELECT number FROM invoice WHERE number = '2026-10-0041'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old, "2026-10-0041");
    }

    #[test]
    fn list_invoices_for_exercice_scopes_paid_by_issue_date() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fy-list.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // Depuis `mod tests`, `super` = billing (pas db) — utiliser le chemin crate.
        crate::db::closing::ensure_open_fiscal_years_for_import(&conn, "2024-06-15").unwrap();
        let fy2026 = crate::db::closing::current_fiscal_year(&conn).unwrap();
        assert_eq!(fy2026.label, "2026");
        let fy2024 = crate::db::closing::open_fy_covering_date(&conn, "2024-06-15")
            .unwrap()
            .expect("exercice 2024");

        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let mk = |issue: &str, piece: &str| {
            create_invoice(
                &conn,
                &CreateInvoiceInput {
                    kind: "standard".into(),
                    third_party_id: client_id,
                    quote_id: None,
                    parent_invoice_id: None,
                    issue_date: issue.into(),
                    due_date: None,
                    service_date: None,
                    vat_mode: "normale".into(),
                    notes: Some(piece.into()),
                    legal_mentions: None,
                    purchase_order_number: None,
                    lines: vec![InvoiceLineInput {
                        label: piece.into(),
                        description: None,
                        quantity_milli: 1000,
                        unit: "u".into(),
                        unit_price_cents: 1_000,
                        ht_cents: 1_000,
                        vat_rate_bp: 2000,
                        vat_code: Some("T20C".into()),
                        account_number: "706".into(),
                        analytic_code: None,
                    }],
                },
            )
            .unwrap()
        };

        let paid_2024 = mk("2024-06-15", "PAID-2024");
        let unpaid_2024 = mk("2024-07-01", "OPEN-2024");
        let paid_2026 = mk("2026-03-10", "PAID-2026");

        for id in [paid_2024.id, unpaid_2024.id, paid_2026.id] {
            conn.execute(
                "UPDATE invoice SET status = 'issued', number = printf('T-%d', id) WHERE id = ?1",
                params![id],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE invoice SET status = 'paid', paid_cents = ttc_cents WHERE id IN (?1, ?2)",
            params![paid_2024.id, paid_2026.id],
        )
        .unwrap();
        conn.execute(
            "UPDATE invoice SET status = 'issued', paid_cents = 0 WHERE id = ?1",
            params![unpaid_2024.id],
        )
        .unwrap();

        let for_2026 = list_invoices_for_exercice(&conn, fy2026.id).unwrap();
        let ids_2026: Vec<i64> = for_2026.iter().map(|i| i.id).collect();
        assert!(
            ids_2026.contains(&paid_2026.id),
            "payée 2026 visible sur exercice courant"
        );
        assert!(
            ids_2026.contains(&unpaid_2024.id),
            "impayée 2024 toujours visible"
        );
        assert!(
            !ids_2026.contains(&paid_2024.id),
            "payée 2024 masquée sur exercice 2026"
        );

        let for_2024 = list_invoices_for_exercice(&conn, fy2024.id).unwrap();
        let ids_2024: Vec<i64> = for_2024.iter().map(|i| i.id).collect();
        assert!(
            ids_2024.contains(&paid_2024.id),
            "payée 2024 visible via exercice précédent"
        );
        assert!(
            ids_2024.contains(&unpaid_2024.id),
            "impayée reste visible sur 2024"
        );
        assert!(
            !ids_2024.contains(&paid_2026.id),
            "payée 2026 masquée hors de son exercice"
        );
    }

    #[test]
    fn list_invoices_orders_newest_created_first() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("order-created.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let client_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C001' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let mk = |issue: &str, piece: &str| {
            create_invoice(
                &conn,
                &CreateInvoiceInput {
                    kind: "standard".into(),
                    third_party_id: client_id,
                    quote_id: None,
                    parent_invoice_id: None,
                    issue_date: issue.into(),
                    due_date: None,
                    service_date: None,
                    vat_mode: "normale".into(),
                    notes: Some(piece.into()),
                    legal_mentions: None,
                    purchase_order_number: None,
                    lines: vec![InvoiceLineInput {
                        label: piece.into(),
                        description: None,
                        quantity_milli: 1000,
                        unit: "u".into(),
                        unit_price_cents: 1_000,
                        ht_cents: 1_000,
                        vat_rate_bp: 2000,
                        vat_code: Some("T20C".into()),
                        account_number: "706".into(),
                        analytic_code: None,
                    }],
                },
            )
            .unwrap()
        };

        // Création récente d’une pièce ancienne : doit rester en tête (pas issue_date).
        let older_issue = mk("2026-12-01", "RECENT-ISSUE");
        let newer_created = mk("2024-01-15", "OLD-ISSUE-NEW-CREATE");
        conn.execute(
            "UPDATE invoice SET created_at = '2026-01-01T10:00:00Z' WHERE id = ?1",
            params![older_issue.id],
        )
        .unwrap();
        conn.execute(
            "UPDATE invoice SET created_at = '2026-06-01T10:00:00Z' WHERE id = ?1",
            params![newer_created.id],
        )
        .unwrap();

        let listed = list_invoices(&conn).unwrap();
        let pos = |id: i64| {
            listed
                .iter()
                .position(|i| i.id == id)
                .expect("facture listée")
        };
        assert!(
            pos(newer_created.id) < pos(older_issue.id),
            "dernière créée (issue 2024) avant facture issue récente mais créée avant"
        );

        let fy2026 = crate::db::closing::current_fiscal_year(&conn).unwrap();
        let scoped = list_invoices_for_exercice(&conn, fy2026.id).unwrap();
        let pos_s = |id: i64| {
            scoped
                .iter()
                .position(|i| i.id == id)
                .expect("facture listée (exercice)")
        };
        assert!(
            pos_s(newer_created.id) < pos_s(older_issue.id),
            "même ordre created_at sur list_invoices_for_exercice"
        );
    }

    #[test]
    fn order_convert_to_invoice_copies_lines_idempotent() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("order-convert.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let customer = crate::db::tax::list_third_parties(&conn)
            .unwrap()
            .into_iter()
            .find(|t| t.kind == "customer")
            .expect("client démo");
        let input = CreateCustomerOrderInput {
            third_party_id: customer.id,
            issue_date: "2026-03-01".into(),
            vat_mode: "normale".into(),
            notes: Some("BC chantier".into()),
            legal_mentions: None,
            lines: vec![CustomerOrderLineInput {
                label: "Pose détecteurs".into(),
                description: Some("Selon BC".into()),
                quantity_milli: 2000,
                unit: "u".into(),
                unit_price_cents: 15_000,
                ht_cents: 0,
                vat_rate_bp: 2000,
                vat_code: Some("T20C".into()),
                account_number: "706".into(),
            }],
        };
        let order = create_customer_order(&conn, &input).unwrap();
        assert_eq!(order.status, "draft");
        let draft_err = convert_order_to_invoice(&conn, order.id).unwrap_err();
        assert!(
            draft_err.to_string().contains("confirmées"),
            "expected confirmed-only, got: {draft_err}"
        );

        let confirmed = set_customer_order_status(&conn, order.id, "confirmed").unwrap();
        assert_eq!(confirmed.status, "confirmed");
        let inv = convert_order_to_invoice(&conn, confirmed.id).unwrap();
        assert_eq!(inv.status, "draft");
        assert!(inv.number.is_none());
        assert_eq!(inv.customer_order_id, Some(confirmed.id));
        assert_eq!(inv.ht_cents, confirmed.ht_cents);
        assert_eq!(inv.ttc_cents, confirmed.ttc_cents);
        assert_eq!(inv.lines.len(), confirmed.lines.len());
        assert_eq!(inv.lines[0].label, "Pose détecteurs");
        assert_eq!(
            inv.purchase_order_number.as_deref(),
            Some(confirmed.number.as_str())
        );
        assert_eq!(
            inv.due_date.as_deref(),
            Some("2026-05-15"),
            "échéance 45 j fin de mois comme devis→facture"
        );

        let linked = get_customer_order(&conn, confirmed.id).unwrap();
        assert_eq!(linked.invoice_id, Some(inv.id));

        let again = convert_order_to_invoice(&conn, confirmed.id).unwrap();
        assert_eq!(again.id, inv.id);

        let lock_err = set_customer_order_status(&conn, confirmed.id, "cancelled").unwrap_err();
        assert!(
            lock_err.to_string().contains("déjà facturée"),
            "expected lock after convert, got: {lock_err}"
        );
    }
}
