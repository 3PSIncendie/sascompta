//! Phase D3 — Connecteur TVA EDI / partenaire (CA3).
//!
//! Modes `local_stub` (ack simulé) et `partner_outbox` (paquet JSON+CSV local).
//! Aucun HTTP vers impôts.gouv / EDI live. Envoi = confirmation HITL + journal.

use super::declarations;
use super::einvoice;
use super::tax;
use super::DbResult;
use crate::models::*;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::path::PathBuf;

fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

pub fn migrate_tva_edi(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS tva_edi_profile (
            organization_id INTEGER PRIMARY KEY CHECK (organization_id = 1),
            provider TEXT,
            connector_mode TEXT NOT NULL DEFAULT 'local_stub',
            outbox_dir TEXT,
            tech_id TEXT,
            partner_ref TEXT
        );

        CREATE TABLE IF NOT EXISTS tva_edi_run (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            dossier_id INTEGER NOT NULL REFERENCES declaration_dossier(id),
            period_key TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft','sent','accepted','refused','error')),
            mode TEXT NOT NULL,
            payload_path TEXT,
            summary TEXT,
            hitl_confirmed INTEGER NOT NULL DEFAULT 1 CHECK (hitl_confirmed IN (0, 1)),
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_tva_edi_run_dossier
            ON tva_edi_run(dossier_id, id DESC);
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

fn map_profile(r: &rusqlite::Row<'_>) -> rusqlite::Result<TvaEdiProfile> {
    Ok(TvaEdiProfile {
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
        "SELECT COUNT(*) FROM tva_edi_profile WHERE organization_id = 1",
        [],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO tva_edi_profile(organization_id, connector_mode)
         VALUES (1, 'local_stub')",
        [],
    )?;
    Ok(())
}

pub fn get_tva_edi_profile(conn: &Connection) -> DbResult<TvaEdiProfile> {
    migrate_tva_edi(conn)?;
    ensure_default_profile(conn)?;
    conn.query_row(
        "SELECT organization_id, provider, connector_mode, outbox_dir, tech_id, partner_ref
         FROM tva_edi_profile WHERE organization_id = 1",
        [],
        map_profile,
    )
    .map_err(|e| e.into())
}

pub fn upsert_tva_edi_profile(
    conn: &Connection,
    input: &UpdateTvaEdiProfileInput,
) -> DbResult<TvaEdiProfile> {
    migrate_tva_edi(conn)?;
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
        "INSERT INTO tva_edi_profile(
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
    get_tva_edi_profile(conn)
}

fn map_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<TvaEdiRun> {
    Ok(TvaEdiRun {
        id: r.get(0)?,
        dossier_id: r.get(1)?,
        period_key: r.get(2)?,
        status: r.get(3)?,
        mode: r.get(4)?,
        payload_path: r.get(5)?,
        summary: r.get(6)?,
        hitl_confirmed: r.get::<_, i64>(7)? != 0,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

pub fn list_tva_edi_runs(conn: &Connection) -> DbResult<Vec<TvaEdiRun>> {
    migrate_tva_edi(conn)?;
    let mut stmt = conn.prepare(
        "SELECT id, dossier_id, period_key, status, mode, payload_path, summary,
                hitl_confirmed, created_at, updated_at
         FROM tva_edi_run
         ORDER BY id DESC
         LIMIT 100",
    )?;
    let rows = stmt
        .query_map([], map_run)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn get_run(conn: &Connection, id: i64) -> DbResult<TvaEdiRun> {
    conn.query_row(
        "SELECT id, dossier_id, period_key, status, mode, payload_path, summary,
                hitl_confirmed, created_at, updated_at
         FROM tva_edi_run WHERE id = ?1",
        params![id],
        map_run,
    )
    .map_err(|_| format!("Envoi TVA EDI #{id} introuvable").into())
}

fn write_partner_packet(
    profile: &TvaEdiProfile,
    dossier: &DeclarationDossier,
    report: &VatReport,
    org: &Organization,
    now: &str,
) -> DbResult<PathBuf> {
    let outbox = profile
        .outbox_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "Mode partner_outbox : dossier outbox manquant (Ma SAS → TVA EDI)".to_string()
        })?;
    let dir = PathBuf::from(outbox);
    fs::create_dir_all(&dir)?;
    let stem = format!("tva-ca3-{}", dossier.period_key.replace('/', "-"));
    let json_path = dir.join(format!("{stem}.json"));
    let csv_path = dir.join(format!("{stem}.csv"));
    let csv = tax::export_vat_csv(report);
    fs::write(&csv_path, csv.as_bytes())?;
    let packet = serde_json::json!({
        "schema": "sascompta.tva.partner_outbox.v1",
        "kind": "ca3",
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
            "vatRegime": org.vat_regime,
        },
        "totals": {
            "collectedCents": report.collected_cents,
            "deductibleCents": report.deductible_cents,
            "netCents": report.net_cents,
        },
        "lines": report.lines.iter().map(|l| serde_json::json!({
            "code": l.code,
            "label": l.label,
            "direction": l.direction,
            "rateBp": l.rate_bp,
            "baseCents": l.base_cents,
            "vatCents": l.vat_cents,
        })).collect::<Vec<_>>(),
        "csvPath": csv_path.display().to_string(),
        "note": "Paquet local pour partenaire EDI-TVA — SasCompta n’appelle aucun endpoint réseau.",
        "submittedAt": now,
    });
    fs::write(
        &json_path,
        serde_json::to_string_pretty(&packet).map_err(|e| e.to_string())?,
    )?;
    Ok(json_path)
}

/// Soumission CA3 — HITL explicite ou délégation L4 (Phase F2).
#[derive(Debug, Clone)]
pub enum TvaEdiSubmitKind {
    /// Confirmation humaine à chaque envoi (Phase D).
    Hitl,
    /// Renouvellement délégué : opt-in L4 déjà HITL ; journal `l4_delegated_submit`.
    L4Delegated {
        delegation_id: i64,
        validating_journal_id: Option<i64>,
    },
}

/// Soumission CA3 HITL via connecteur TVA EDI (stub ou outbox partenaire).
pub fn tva_edi_submit(conn: &Connection, input: &TvaEdiSubmitInput) -> DbResult<TvaEdiRun> {
    if !input.hitl_confirmed {
        return Err(
            "Confirmation HITL requise — aucun dépôt TVA / EDI automatique (Phase D)".into(),
        );
    }
    tva_edi_submit_core(conn, input.dossier_id, TvaEdiSubmitKind::Hitl)
}

/// Cœur partagé HITL / L4 — L4 n’accepte que `partner_outbox` et journalise `l4_delegated_submit`.
pub fn tva_edi_submit_core(
    conn: &Connection,
    dossier_id: i64,
    kind: TvaEdiSubmitKind,
) -> DbResult<TvaEdiRun> {
    migrate_tva_edi(conn)?;
    let profile = get_tva_edi_profile(conn)?;
    if profile.provider.as_deref().unwrap_or("").trim().is_empty() {
        return Err(
            "Configurez un opérateur / partenaire TVA EDI dans Ma SAS avant envoi".into(),
        );
    }
    let dossier = declarations::get_dossier(conn, dossier_id)?;
    if dossier.kind != "ca3" {
        return Err("Seul un dossier CA3 peut être soumis au connecteur TVA EDI".into());
    }
    if dossier.status != "prepared" {
        return Err(format!(
            "Dossier CA3 doit être préparé (statut actuel : {})",
            dossier.status
        )
        .into());
    }
    // Empêche double envoi actif
    let open: Option<i64> = conn
        .query_row(
            "SELECT id FROM tva_edi_run
             WHERE dossier_id = ?1 AND status IN ('sent','accepted')
             ORDER BY id DESC LIMIT 1",
            params![dossier.id],
            |r| r.get(0),
        )
        .optional()?;
    if open.is_some() {
        return Err(
            "Un envoi TVA EDI est déjà en cours ou accepté pour ce dossier CA3".into(),
        );
    }

    let mode = normalize_mode(Some(&profile.connector_mode));
    let is_l4 = matches!(kind, TvaEdiSubmitKind::L4Delegated { .. });
    if is_l4 && mode != "partner_outbox" {
        return Err(
            "Délégation L4 : seul partner_outbox est autorisé (pas local_stub)".into(),
        );
    }

    let org = crate::db::load_organization(conn)?;
    let report = tax::vat_report(conn, &dossier.period_from, &dossier.period_to)?;
    let now = now_iso();
    let provider = profile.provider.clone();

    let (status, summary, payload_path) = if mode == "partner_outbox" {
        let path = write_partner_packet(&profile, &dossier, &report, &org, &now)?;
        let tag = if is_l4 { "L4 délégué" } else { "HITL" };
        (
            "sent".to_string(),
            format!(
                "TVA partner_outbox « {} » — paquet CA3 {} ({tag}, pas de réseau)",
                provider.as_deref().unwrap_or("?"),
                path.display()
            ),
            Some(path.display().to_string()),
        )
    } else {
        (
            "accepted".to_string(),
            format!(
                "TVA local_stub « {} » — ack simulé CA3 {} (aucune transmission réelle)",
                provider.as_deref().unwrap_or("?"),
                dossier.period_key
            ),
            None,
        )
    };

    // hitl_confirmed=1 : HITL explicite ou opt-in L4 antérieur (jamais silent)
    conn.execute(
        "INSERT INTO tva_edi_run(
            dossier_id, period_key, status, mode, payload_path, summary,
            hitl_confirmed, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
        params![
            dossier.id,
            dossier.period_key,
            status,
            mode,
            payload_path,
            summary,
            now
        ],
    )?;
    let run_id = conn.last_insert_rowid();

    let (journal_action, mut detail) = match &kind {
        TvaEdiSubmitKind::Hitl => (
            "submit",
            serde_json::json!({
                "mode": mode,
                "dossierId": dossier.id,
                "periodKey": dossier.period_key,
                "netCents": report.net_cents,
                "payloadPath": payload_path,
                "techId": profile.tech_id,
            }),
        ),
        TvaEdiSubmitKind::L4Delegated {
            delegation_id,
            validating_journal_id,
        } => (
            "l4_delegated_submit",
            serde_json::json!({
                "mode": mode,
                "dossierId": dossier.id,
                "periodKey": dossier.period_key,
                "netCents": report.net_cents,
                "payloadPath": payload_path,
                "techId": profile.tech_id,
                "delegated": true,
                "l4DelegationId": delegation_id,
                "validatingJournalId": validating_journal_id,
            }),
        ),
    };
    if let serde_json::Value::Object(ref mut map) = detail {
        map.insert("submitKind".into(), serde_json::json!(journal_action));
    }
    einvoice::insert_organism_journal(
        conn,
        "tva",
        journal_action,
        "tva_edi_run",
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
            "tva",
            "ack_simulated",
            "tva_edi_run",
            run_id,
            "accepted",
            true,
            provider.as_deref(),
            &serde_json::json!({
                "mode": "local_stub",
                "note": "Ack local immédiat — pas un dépôt DGFiP / EDI réel"
            }),
        )?;
    }

    get_run(conn, run_id)
}

pub fn tva_edi_record_result(
    conn: &Connection,
    input: &TvaEdiRecordResultInput,
) -> DbResult<TvaEdiRun> {
    if !input.hitl_confirmed {
        return Err("Confirmation HITL requise pour enregistrer le résultat TVA EDI".into());
    }
    migrate_tva_edi(conn)?;
    let outcome = input.outcome.trim();
    let (status, journal_status, action) = match outcome {
        "accepted" | "acked" => ("accepted", "accepted", "partner_ack"),
        "refused" | "rejected" => ("refused", "refused", "partner_refuse"),
        _ => {
            return Err(
                "Résultat TVA EDI invalide — utilisez accepted ou refused".into(),
            )
        }
    };
    let run = get_run(conn, input.run_id)?;
    if run.status != "sent" && run.status != "error" {
        return Err(format!(
            "Résultat TVA EDI seulement depuis statut sent (actuel : {})",
            run.status
        )
        .into());
    }
    let profile = get_tva_edi_profile(conn)?;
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
        "TVA EDI « {} » — {note} (HITL, hors réseau)",
        profile.provider.as_deref().unwrap_or("?")
    );
    conn.execute(
        "UPDATE tva_edi_run SET status = ?1, summary = ?2, updated_at = ?3 WHERE id = ?4",
        params![status, summary, now, input.run_id],
    )?;
    einvoice::insert_organism_journal(
        conn,
        "tva",
        action,
        "tva_edi_run",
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
    fn tva_edi_local_stub_and_partner_outbox() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("tva-edi.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        migrate_tva_edi(&conn).unwrap();
        crate::db::declarations::migrate_declarations(&conn).unwrap();

        let ensured =
            crate::db::declarations::ensure_ca3_dossiers(&conn, "2026-05-01").unwrap();
        assert!(!ensured.is_empty());
        let prepared =
            crate::db::declarations::prepare_ca3_dossier(&conn, &ensured[0].period_key)
                .unwrap();
        assert_eq!(prepared.status, "prepared");

        upsert_tva_edi_profile(
            &conn,
            &UpdateTvaEdiProfileInput {
                provider: Some("StubEDI".into()),
                connector_mode: Some("local_stub".into()),
                outbox_dir: None,
                tech_id: Some("EDI-DEMO".into()),
                partner_ref: None,
            },
        )
        .unwrap();

        let denied = tva_edi_submit(
            &conn,
            &TvaEdiSubmitInput {
                dossier_id: prepared.id,
                hitl_confirmed: false,
            },
        );
        assert!(denied.is_err());

        let accepted = tva_edi_submit(
            &conn,
            &TvaEdiSubmitInput {
                dossier_id: prepared.id,
                hitl_confirmed: true,
            },
        )
        .unwrap();
        assert_eq!(accepted.status, "accepted");
        assert_eq!(accepted.mode, "local_stub");
        let journal = einvoice::list_organism_send_journal(&conn, Some("tva")).unwrap();
        assert!(journal.iter().any(|j| j.action == "submit"));

        // Nouveau workspace period for partner path — use another due month
        let ensured2 =
            crate::db::declarations::ensure_ca3_dossiers(&conn, "2026-06-01").unwrap();
        let prepared2 =
            crate::db::declarations::prepare_ca3_dossier(&conn, &ensured2[0].period_key)
                .unwrap();
        let outbox = dir.path().join("tva-outbox");
        upsert_tva_edi_profile(
            &conn,
            &UpdateTvaEdiProfileInput {
                provider: Some("PartnerEDI".into()),
                connector_mode: Some("partner_outbox".into()),
                outbox_dir: Some(outbox.to_string_lossy().to_string()),
                tech_id: Some("EDI-OUT".into()),
                partner_ref: Some("PART-1".into()),
            },
        )
        .unwrap();
        let sent = tva_edi_submit(
            &conn,
            &TvaEdiSubmitInput {
                dossier_id: prepared2.id,
                hitl_confirmed: true,
            },
        )
        .unwrap();
        assert_eq!(sent.status, "sent");
        assert!(sent.payload_path.as_ref().unwrap().ends_with(".json"));
        assert!(PathBuf::from(sent.payload_path.as_ref().unwrap()).exists());

        let refused = tva_edi_record_result(
            &conn,
            &TvaEdiRecordResultInput {
                run_id: sent.id,
                outcome: "refused".into(),
                hitl_confirmed: true,
                note: Some("Anomalie SIRET".into()),
            },
        )
        .unwrap();
        assert_eq!(refused.status, "refused");
    }
}
