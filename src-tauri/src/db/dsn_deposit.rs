//! Phase D4 — Connecteur DSN / dépôt social (partner outbox).
//!
//! Modes `local_stub` (ack simulé) et `partner_outbox` (paquet JSON+CSV local).
//! Aucun HTTP vers net-entreprises. Dépôt = confirmation HITL + journal.

use super::declarations;
use super::einvoice;
use super::hr;
use super::DbResult;
use crate::models::*;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::path::PathBuf;

fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

pub fn migrate_dsn_deposit(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS dsn_deposit_profile (
            organization_id INTEGER PRIMARY KEY CHECK (organization_id = 1),
            provider TEXT,
            connector_mode TEXT NOT NULL DEFAULT 'local_stub',
            outbox_dir TEXT,
            tech_id TEXT,
            partner_ref TEXT
        );

        CREATE TABLE IF NOT EXISTS dsn_deposit_run (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            dossier_id INTEGER NOT NULL REFERENCES declaration_dossier(id),
            period_key TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft','sent','accepted','refused','error')),
            mode TEXT NOT NULL,
            payload_path TEXT,
            export_run_id INTEGER REFERENCES dsn_export_run(id),
            summary TEXT,
            hitl_confirmed INTEGER NOT NULL DEFAULT 1 CHECK (hitl_confirmed IN (0, 1)),
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_dsn_deposit_run_dossier
            ON dsn_deposit_run(dossier_id, id DESC);
        "#,
    )?;
    Ok(())
}

fn normalize_mode(raw: Option<&str>) -> String {
    match raw.map(str::trim).unwrap_or("") {
        "partner_outbox" => "partner_outbox".into(),
        _ => "local_stub".into(),
    }
}

fn map_profile(r: &rusqlite::Row<'_>) -> rusqlite::Result<DsnDepositProfile> {
    Ok(DsnDepositProfile {
        organization_id: r.get(0)?,
        provider: r.get(1)?,
        connector_mode: normalize_mode(r.get::<_, Option<String>>(2)?.as_deref()),
        outbox_dir: r.get(3)?,
        tech_id: r.get(4)?,
        partner_ref: r.get(5)?,
    })
}

fn ensure_default_profile(conn: &Connection) -> DbResult<()> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM dsn_deposit_profile WHERE organization_id = 1",
        [],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO dsn_deposit_profile(organization_id, connector_mode)
         VALUES (1, 'local_stub')",
        [],
    )?;
    Ok(())
}

pub fn get_dsn_deposit_profile(conn: &Connection) -> DbResult<DsnDepositProfile> {
    migrate_dsn_deposit(conn)?;
    ensure_default_profile(conn)?;
    conn.query_row(
        "SELECT organization_id, provider, connector_mode, outbox_dir, tech_id, partner_ref
         FROM dsn_deposit_profile WHERE organization_id = 1",
        [],
        map_profile,
    )
    .map_err(|e| e.into())
}

pub fn upsert_dsn_deposit_profile(
    conn: &Connection,
    input: &UpdateDsnDepositProfileInput,
) -> DbResult<DsnDepositProfile> {
    migrate_dsn_deposit(conn)?;
    let mode = normalize_mode(input.connector_mode.as_deref());
    if mode == "partner_outbox" {
        let outbox = input.outbox_dir.as_deref().unwrap_or("").trim();
        if outbox.is_empty() {
            return Err(
                "Mode partner_outbox : indiquez un dossier outbox local (aucun envoi réseau)"
                    .into(),
            );
        }
    }
    conn.execute(
        "INSERT INTO dsn_deposit_profile(
            organization_id, provider, connector_mode, outbox_dir, tech_id, partner_ref
         ) VALUES (1, ?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(organization_id) DO UPDATE SET
            provider = excluded.provider,
            connector_mode = excluded.connector_mode,
            outbox_dir = excluded.outbox_dir,
            tech_id = excluded.tech_id,
            partner_ref = excluded.partner_ref",
        params![
            input.provider,
            mode,
            input.outbox_dir,
            input.tech_id,
            input.partner_ref,
        ],
    )?;
    get_dsn_deposit_profile(conn)
}

fn map_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<DsnDepositRun> {
    Ok(DsnDepositRun {
        id: r.get(0)?,
        dossier_id: r.get(1)?,
        period_key: r.get(2)?,
        status: r.get(3)?,
        mode: r.get(4)?,
        payload_path: r.get(5)?,
        export_run_id: r.get(6)?,
        summary: r.get(7)?,
        hitl_confirmed: r.get::<_, i64>(8)? != 0,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

pub fn list_dsn_deposit_runs(conn: &Connection) -> DbResult<Vec<DsnDepositRun>> {
    migrate_dsn_deposit(conn)?;
    let mut stmt = conn.prepare(
        "SELECT id, dossier_id, period_key, status, mode, payload_path, export_run_id,
                summary, hitl_confirmed, created_at, updated_at
         FROM dsn_deposit_run
         ORDER BY id DESC
         LIMIT 100",
    )?;
    let rows = stmt
        .query_map([], map_run)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn get_run(conn: &Connection, id: i64) -> DbResult<DsnDepositRun> {
    conn.query_row(
        "SELECT id, dossier_id, period_key, status, mode, payload_path, export_run_id,
                summary, hitl_confirmed, created_at, updated_at
         FROM dsn_deposit_run WHERE id = ?1",
        params![id],
        map_run,
    )
    .map_err(|_| format!("Dépôt DSN #{id} introuvable").into())
}

fn write_partner_packet(
    profile: &DsnDepositProfile,
    dossier: &DeclarationDossier,
    export: &DsnExportRun,
    org: &Organization,
    now: &str,
) -> DbResult<PathBuf> {
    let outbox = profile
        .outbox_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "Mode partner_outbox : dossier outbox manquant (Ma SAS → DSN dépôt)".to_string()
        })?;
    let dir = PathBuf::from(outbox);
    fs::create_dir_all(&dir)?;
    let stem = format!("dsn-{}", dossier.period_key.replace('/', "-"));
    let json_path = dir.join(format!("{stem}.json"));
    let export_path = export.path.clone().unwrap_or_default();
    let assisted_json = if export_path.ends_with(".json") {
        Some(export_path.clone())
    } else if !export_path.is_empty() {
        let p = std::path::Path::new(&export_path);
        p.parent().map(|parent| {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("dsn-oriented");
            parent.join(format!("{stem}.json")).display().to_string()
        })
    } else {
        None
    };
    let packet = serde_json::json!({
        "schema": "sascompta.dsn.partner_outbox.v2",
        "kind": "dsn",
        "dossierId": dossier.id,
        "periodKey": dossier.period_key,
        "periodFrom": dossier.period_from,
        "periodTo": dossier.period_to,
        "dueDate": dossier.due_date,
        "provider": profile.provider,
        "techId": profile.tech_id,
        "partnerRef": profile.partner_ref,
        "organization": {
            "name": org.name,
            "siren": org.siren,
            "siret": org.siret,
        },
        "exportRunId": export.id,
        "exportPath": export.path,
        "assistedJsonPath": assisted_json,
        "assistedSchema": hr::DSN_ASSISTED_SCHEMA,
        "checklistJson": export.checklist_json,
        "note": "Paquet local pour partenaire dépôt DSN (export M10 enrichi) — SasCompta n’appelle aucun endpoint réseau.",
        "submittedAt": now,
    });
    fs::write(
        &json_path,
        serde_json::to_string_pretty(&packet).map_err(|e| e.to_string())?,
    )?;
    Ok(json_path)
}

/// Dépôt DSN HITL depuis dossier social préparé.
pub fn dsn_deposit_submit(
    conn: &Connection,
    input: &DsnDepositSubmitInput,
) -> DbResult<DsnDepositRun> {
    if !input.hitl_confirmed {
        return Err(
            "Confirmation HITL requise — aucun dépôt DSN / net-entreprises automatique (Phase D)"
                .into(),
        );
    }
    migrate_dsn_deposit(conn)?;
    let profile = get_dsn_deposit_profile(conn)?;
    if profile.provider.as_deref().unwrap_or("").trim().is_empty() {
        return Err(
            "Configurez un opérateur / partenaire dépôt DSN dans Ma SAS avant envoi".into(),
        );
    }
    let dossier = declarations::get_dossier(conn, input.dossier_id)?;
    if dossier.kind != "social" {
        return Err("Seul un dossier social peut être soumis au connecteur DSN".into());
    }
    if dossier.status != "prepared" {
        return Err(format!(
            "Dossier social doit être préparé (statut actuel : {})",
            dossier.status
        )
        .into());
    }
    let open: Option<i64> = conn
        .query_row(
            "SELECT id FROM dsn_deposit_run
             WHERE dossier_id = ?1 AND status IN ('sent','accepted')
             ORDER BY id DESC LIMIT 1",
            params![dossier.id],
            |r| r.get(0),
        )
        .optional()?;
    if open.is_some() {
        return Err(
            "Un dépôt DSN est déjà en cours ou accepté pour ce dossier social".into(),
        );
    }

    let mode = normalize_mode(Some(&profile.connector_mode));
    let org = crate::db::load_organization(conn)?;
    let now = now_iso();
    let provider = profile.provider.clone();

    // Génère un export DSN enrichi assisté M10 (JSON + CSV locaux).
    let export_dir = if mode == "partner_outbox" {
        PathBuf::from(
            profile
                .outbox_dir
                .as_deref()
                .unwrap_or("")
                .trim(),
        )
    } else {
        std::env::temp_dir().join("sascompta-dsn-stub")
    };
    fs::create_dir_all(&export_dir)?;
    let export_path = export_dir.join(format!(
        "dsn-assisted-{}",
        dossier.period_key.replace('/', "-")
    ));
    // Stem sans extension → export écrit .json + .csv enrichis (M10).
    let export = hr::export_dsn_oriented(conn, &dossier.period_key, &export_path)?;

    let (status, summary, payload_path) = if mode == "partner_outbox" {
        let path = write_partner_packet(&profile, &dossier, &export, &org, &now)?;
        (
            "sent".to_string(),
            format!(
                "DSN partner_outbox « {} » — paquet {} (HITL, pas de réseau)",
                provider.as_deref().unwrap_or("?"),
                path.display()
            ),
            Some(path.display().to_string()),
        )
    } else {
        (
            "accepted".to_string(),
            format!(
                "DSN local_stub « {} » — ack simulé période {} (aucune transmission réelle)",
                provider.as_deref().unwrap_or("?"),
                dossier.period_key
            ),
            export.path.clone(),
        )
    };

    conn.execute(
        "INSERT INTO dsn_deposit_run(
            dossier_id, period_key, status, mode, payload_path, export_run_id, summary,
            hitl_confirmed, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?8)",
        params![
            dossier.id,
            dossier.period_key,
            status,
            mode,
            payload_path,
            export.id,
            summary,
            now
        ],
    )?;
    let run_id = conn.last_insert_rowid();

    let detail = serde_json::json!({
        "mode": mode,
        "dossierId": dossier.id,
        "periodKey": dossier.period_key,
        "exportRunId": export.id,
        "payloadPath": payload_path,
        "techId": profile.tech_id,
    });
    einvoice::insert_organism_journal(
        conn,
        "dsn",
        "submit",
        "dsn_deposit_run",
        run_id,
        if mode == "partner_outbox" {
            "sent"
        } else {
            "accepted"
        },
        true,
        provider.as_deref(),
        &detail,
    )?;
    if mode == "local_stub" {
        einvoice::insert_organism_journal(
            conn,
            "dsn",
            "ack_simulated",
            "dsn_deposit_run",
            run_id,
            "accepted",
            true,
            provider.as_deref(),
            &serde_json::json!({
                "mode": "local_stub",
                "note": "Ack local immédiat — pas un dépôt net-entreprises réel"
            }),
        )?;
    }

    get_run(conn, run_id)
}

pub fn dsn_deposit_record_result(
    conn: &Connection,
    input: &DsnDepositRecordResultInput,
) -> DbResult<DsnDepositRun> {
    if !input.hitl_confirmed {
        return Err("Confirmation HITL requise pour enregistrer le résultat dépôt DSN".into());
    }
    migrate_dsn_deposit(conn)?;
    let outcome = input.outcome.trim();
    let (status, journal_status, action) = match outcome {
        "accepted" | "acked" => ("accepted", "accepted", "partner_ack"),
        "refused" | "rejected" => ("refused", "refused", "partner_refuse"),
        _ => {
            return Err(
                "Résultat dépôt DSN invalide — utilisez accepted ou refused".into(),
            )
        }
    };
    let run = get_run(conn, input.run_id)?;
    if run.status != "sent" && run.status != "error" {
        return Err(format!(
            "Résultat DSN seulement depuis statut sent (actuel : {})",
            run.status
        )
        .into());
    }
    let profile = get_dsn_deposit_profile(conn)?;
    let now = now_iso();
    let note = input
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(if status == "accepted" {
            "Résultat partenaire : accepté"
        } else {
            "Résultat partenaire : refusé"
        });
    let summary = format!(
        "DSN dépôt « {} » — {note} (HITL, hors réseau)",
        profile.provider.as_deref().unwrap_or("?")
    );
    conn.execute(
        "UPDATE dsn_deposit_run SET status = ?1, summary = ?2, updated_at = ?3 WHERE id = ?4",
        params![status, summary, now, input.run_id],
    )?;
    einvoice::insert_organism_journal(
        conn,
        "dsn",
        action,
        "dsn_deposit_run",
        input.run_id,
        journal_status,
        true,
        profile.provider.as_deref(),
        &serde_json::json!({
            "outcome": outcome,
            "note": note,
            "mode": profile.connector_mode,
            "periodKey": run.period_key,
        }),
    )?;
    get_run(conn, input.run_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_demo_workspace, open_connection};
    use tempfile::tempdir;

    #[test]
    fn dsn_deposit_local_stub_and_partner_outbox() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("dsn-dep.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        migrate_dsn_deposit(&conn).unwrap();
        crate::db::declarations::migrate_declarations(&conn).unwrap();
        hr::migrate_hr(&conn).unwrap();

        // Échéance ~5 avril → période bulletins 2026-03 (présente en démo).
        let ensured =
            crate::db::declarations::ensure_social_dossiers(&conn, "2026-04-01").unwrap();
        assert!(!ensured.is_empty());
        assert_eq!(ensured[0].period_key, "2026-03");
        let prepared =
            crate::db::declarations::prepare_social_dossier(&conn, &ensured[0].period_key)
                .unwrap();
        assert_eq!(prepared.status, "prepared");

        upsert_dsn_deposit_profile(
            &conn,
            &UpdateDsnDepositProfileInput {
                provider: Some("StubDSN".into()),
                connector_mode: Some("local_stub".into()),
                outbox_dir: None,
                tech_id: Some("DSN-DEMO".into()),
                partner_ref: None,
            },
        )
        .unwrap();

        let denied = dsn_deposit_submit(
            &conn,
            &DsnDepositSubmitInput {
                dossier_id: prepared.id,
                hitl_confirmed: false,
            },
        );
        assert!(denied.is_err());

        let accepted = dsn_deposit_submit(
            &conn,
            &DsnDepositSubmitInput {
                dossier_id: prepared.id,
                hitl_confirmed: true,
            },
        )
        .unwrap();
        assert_eq!(accepted.status, "accepted");
        assert_eq!(accepted.mode, "local_stub");
        let journal = einvoice::list_organism_send_journal(&conn, Some("dsn")).unwrap();
        assert!(journal.iter().any(|j| j.action == "submit"));

        // Second passage : refuse via outbox — génère un autre dossier après refuse
        // en réutilisant le même period après reset statut (nouveau run sur refuse OK).
        // Pour le chemin outbox, on force un second dossier en créant une période
        // avec bulletins 2026-04.
        let emp = hr::list_employees(&conn).unwrap()[0].clone();
        let _ = hr::compute_payslip(&conn, emp.id, "2026-04", None).unwrap();
        let ensured2 =
            crate::db::declarations::ensure_social_dossiers(&conn, "2026-05-01").unwrap();
        let prepared2 =
            crate::db::declarations::prepare_social_dossier(&conn, &ensured2[0].period_key)
                .unwrap();
        assert_eq!(prepared2.period_key, "2026-04");
        let outbox = dir.path().join("dsn-outbox");
        upsert_dsn_deposit_profile(
            &conn,
            &UpdateDsnDepositProfileInput {
                provider: Some("PartnerDSN".into()),
                connector_mode: Some("partner_outbox".into()),
                outbox_dir: Some(outbox.to_string_lossy().to_string()),
                tech_id: Some("DSN-OUT".into()),
                partner_ref: Some("NE-1".into()),
            },
        )
        .unwrap();
        let sent = dsn_deposit_submit(
            &conn,
            &DsnDepositSubmitInput {
                dossier_id: prepared2.id,
                hitl_confirmed: true,
            },
        )
        .unwrap();
        assert_eq!(sent.status, "sent");
        assert!(PathBuf::from(sent.payload_path.as_ref().unwrap()).exists());

        let refused = dsn_deposit_record_result(
            &conn,
            &DsnDepositRecordResultInput {
                run_id: sent.id,
                outcome: "refused".into(),
                hitl_confirmed: true,
                note: Some("NIR incohérent".into()),
            },
        )
        .unwrap();
        assert_eq!(refused.status, "refused");
    }
}
