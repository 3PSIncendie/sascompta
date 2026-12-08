use super::DbResult;
use crate::models::*;
use rusqlite::{params, Connection};

pub fn seed_vat_codes(conn: &Connection) -> DbResult<()> {
    let codes: &[(&str, &str, i32, &str)] = &[
        ("T20C", "TVA 20% collectée", 2000, "collected"),
        ("T20D", "TVA 20% déductible", 2000, "deductible"),
        ("T10C", "TVA 10% collectée", 1000, "collected"),
        ("T10D", "TVA 10% déductible", 1000, "deductible"),
        ("T55C", "TVA 5,5% collectée", 550, "collected"),
        ("T55D", "TVA 5,5% déductible", 550, "deductible"),
        (
            "T20R",
            "Autoliquidation 20% (art. 283 BTP)",
            2000,
            "reverse",
        ),
        (
            "T10R",
            "Autoliquidation 10% (art. 283 BTP)",
            1000,
            "reverse",
        ),
        (
            "T55R",
            "Autoliquidation 5,5% (art. 283 BTP)",
            550,
            "reverse",
        ),
        ("TEX", "Exonéré / hors champ", 0, "exempt"),
    ];
    for (code, label, rate, dir) in codes {
        conn.execute(
            "INSERT OR IGNORE INTO vat_code(code, label, rate_bp, direction, active)
             VALUES (?1, ?2, ?3, ?4, 1)",
            params![code, label, rate, dir],
        )?;
    }
    Ok(())
}

pub fn ensure_vat_code(conn: &Connection, code: &str) -> DbResult<()> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM vat_code WHERE code = ?1",
        params![code],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Err(format!("Code TVA inconnu: {code}").into());
    }
    Ok(())
}

pub fn list_vat_codes(conn: &Connection) -> DbResult<Vec<VatCode>> {
    let mut stmt = conn.prepare(
        "SELECT code, label, rate_bp, direction, active FROM vat_code ORDER BY code",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(VatCode {
            code: r.get(0)?,
            label: r.get(1)?,
            rate_bp: r.get(2)?,
            direction: r.get(3)?,
            active: r.get::<_, i32>(4)? != 0,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn seed_demo_third_parties(conn: &Connection) -> DbResult<()> {
    let tiers = [
        ("F001", "Fournisseur Alpha", "supplier", "401"),
        ("F002", "Fournisseur Beta", "supplier", "401"),
        ("C001", "Client Gamma", "customer", "411"),
        ("C002", "Client Delta", "customer", "411"),
    ];
    for (code, name, kind, account) in tiers {
        conn.execute(
            "INSERT OR IGNORE INTO third_party(code, name, kind, account_number, active)
             VALUES (?1, ?2, ?3, ?4, 1)",
            params![code, name, kind, account],
        )?;
    }
    Ok(())
}

/// Chiffres seuls (SIREN/SIRET).
pub fn digits_only(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Raison sociale normalisée pour comparer « moi » (Ma SAS) vs un tiers.
pub fn normalize_party_name(s: &str) -> String {
    let collapsed = s
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let suffixes = [" sasu", " sas", " sarl", " eurl", " sci", " sa"];
    let mut out = collapsed;
    for suf in suffixes {
        if out.ends_with(suf) && out.len() > suf.len() + 1 {
            out = out[..out.len() - suf.len()].trim_end().to_string();
            break;
        }
    }
    out
}

/// Match SIRET/SIREN ou raison sociale contre la société du workspace.
pub fn party_matches_organization(
    org: &Organization,
    name: Option<&str>,
    siret: Option<&str>,
) -> bool {
    if let Some(s) = siret {
        let party = digits_only(s);
        let siren = digits_only(&org.siren);
        if party.len() >= 9 && siren.len() == 9 && party.starts_with(&siren) {
            return true;
        }
        if let Some(ref org_siret) = org.siret {
            let org_digits = digits_only(org_siret);
            if !party.is_empty() && !org_digits.is_empty() {
                if party == org_digits {
                    return true;
                }
                if party.len() >= 9
                    && org_digits.len() >= 9
                    && party[..9] == org_digits[..9]
                {
                    return true;
                }
            }
        }
    }
    if let Some(n) = name {
        let a = normalize_party_name(n);
        let b = normalize_party_name(&org.name);
        if a.len() >= 2 && a == b {
            return true;
        }
    }
    false
}

pub fn is_workspace_self_customer(org: &Organization, tp: &ThirdParty) -> bool {
    tp.kind == "customer" && party_matches_organization(org, Some(&tp.name), tp.siret.as_deref())
}

const SELF_AS_CUSTOMER_ERR: &str =
    "La société du workspace (Ma SAS) ne peut pas être un client — c’est vous.";

fn map_third_party_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ThirdParty> {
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
}

fn normalize_party_iban(raw: Option<&str>) -> Option<String> {
    let cleaned = raw?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect::<String>();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn normalize_party_bic(raw: Option<&str>) -> Option<String> {
    let cleaned = raw?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect::<String>();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Désactive les clients qui sont en réalité la société du workspace (idempotent).
pub fn purge_workspace_self_customers(conn: &Connection) -> DbResult<usize> {
    let org = match crate::db::load_organization(conn) {
        Ok(o) => o,
        Err(_) => return Ok(0),
    };
    let mut stmt = conn.prepare(
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE kind = 'customer' AND active = 1",
    )?;
    let rows = stmt.query_map([], map_third_party_row)?;
    let mut n = 0usize;
    for tp in rows.filter_map(|r| r.ok()) {
        if is_workspace_self_customer(&org, &tp) {
            conn.execute(
                "UPDATE third_party SET active = 0 WHERE id = ?1",
                params![tp.id],
            )?;
            n += 1;
        }
    }
    Ok(n)
}

pub fn list_third_parties(conn: &Connection) -> DbResult<Vec<ThirdParty>> {
    let org = crate::db::load_organization(conn).ok();
    let mut stmt = conn.prepare(
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party ORDER BY code",
    )?;
    let rows = stmt.query_map([], map_third_party_row)?;
    Ok(rows
        .filter_map(|r| r.ok())
        .filter(|t| {
            org.as_ref()
                .map(|o| !is_workspace_self_customer(o, t))
                .unwrap_or(true)
        })
        .collect())
}

pub fn create_third_party(conn: &Connection, input: &CreateThirdPartyInput) -> DbResult<ThirdParty> {
    let account = match input.kind.as_str() {
        "supplier" => "401",
        "customer" => "411",
        _ => return Err("Type de tiers invalide (supplier|customer)".into()),
    };
    if input.kind == "customer" {
        if let Ok(org) = crate::db::load_organization(conn) {
            if party_matches_organization(&org, Some(&input.name), input.siret.as_deref()) {
                return Err(SELF_AS_CUSTOMER_ERR.into());
            }
        }
    }
    let iban = normalize_party_iban(input.iban.as_deref());
    let bic = normalize_party_bic(input.bic.as_deref());
    conn.execute(
        "INSERT INTO third_party(code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic)
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            input.code,
            input.name,
            input.kind,
            account,
            input.siret,
            input.email,
            input.address,
            input.routing_id,
            iban,
            bic
        ],
    )?;
    let id = conn.last_insert_rowid();
    Ok(ThirdParty {
        id,
        code: input.code.clone(),
        name: input.name.clone(),
        kind: input.kind.clone(),
        account_number: account.to_string(),
        active: true,
        siret: input.siret.clone(),
        email: input.email.clone(),
        address: input.address.clone(),
        routing_id: input.routing_id.clone(),
        iban,
        bic,
    })
}

pub fn update_third_party(
    conn: &Connection,
    id: i64,
    input: &UpdateThirdPartyInput,
) -> DbResult<ThirdParty> {
    let name = input.name.trim();
    if name.len() < 2 {
        return Err("Indiquez la raison sociale ou le nom (au moins 2 caractères)".into());
    }
    let existing = conn.query_row(
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE id = ?1",
        params![id],
        map_third_party_row,
    )
    .map_err(|_| "Tiers introuvable".to_string())?;
    if existing.kind == "customer" {
        if let Ok(org) = crate::db::load_organization(conn) {
            if party_matches_organization(&org, Some(name), input.siret.as_deref()) {
                return Err(SELF_AS_CUSTOMER_ERR.into());
            }
        }
    }
    let iban = normalize_party_iban(input.iban.as_deref());
    let bic = normalize_party_bic(input.bic.as_deref());
    let n = conn.execute(
        "UPDATE third_party SET name = ?1, active = ?2, siret = ?3, email = ?4,
         address = ?5, routing_id = ?6, iban = ?7, bic = ?8 WHERE id = ?9",
        params![
            name,
            input.active as i32,
            input.siret,
            input.email,
            input.address,
            input.routing_id,
            iban,
            bic,
            id
        ],
    )?;
    if n == 0 {
        return Err("Tiers introuvable".into());
    }
    if let Some(tp) = list_third_parties(conn)?.into_iter().find(|t| t.id == id) {
        return Ok(tp);
    }
    // Peut être filtré (self-customer) : recharger directement.
    conn.query_row(
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE id = ?1",
        params![id],
        map_third_party_row,
    )
    .map_err(|_| "Tiers introuvable".into())
}

/// CA3 draft: base HT from charge/product lines tagged with VAT;
/// TVA from 44566 (deductible) / 44571 (collected) / 4452 (due reverse) lines.
///
/// `collected_cents` = **44571 only** (TVA collectée sur ventes).
/// Autoliquidation due (4452) entre dans le net mais **n’infle pas** Collectée.
pub fn vat_report(
    conn: &Connection,
    from_date: &str,
    to_date: &str,
) -> DbResult<VatReport> {
    let codes = list_vat_codes(conn)?;
    let mut lines = Vec::new();
    let mut collected = 0i64;
    let mut reverse_due = 0i64;
    let mut deductible = 0i64;

    for vc in &codes {
        if vc.direction == "exempt" {
            continue;
        }
        // Base HT: classes 6 (charges) / 7 (produits) only — not 401/411/445
        let base: i64 = conn.query_row(
            "SELECT COALESCE(SUM(
                CASE
                  WHEN v.direction = 'collected' THEN el.credit_cents - el.debit_cents
                  WHEN v.direction = 'deductible' THEN el.debit_cents - el.credit_cents
                  WHEN v.direction = 'reverse' AND a.class = 6
                    THEN el.debit_cents - el.credit_cents
                  WHEN v.direction = 'reverse' AND a.class = 7
                    THEN el.credit_cents - el.debit_cents
                  ELSE 0
                END
             ), 0)
             FROM entry_line el
             JOIN entry e ON e.id = el.entry_id
             JOIN account a ON a.id = el.account_id
             JOIN vat_code v ON v.code = el.vat_code
             WHERE e.status = 'posted'
               AND e.entry_date >= ?1 AND e.entry_date <= ?2
               AND el.vat_code = ?3
               AND a.class IN (6, 7)",
            params![from_date, to_date, vc.code],
            |r| r.get(0),
        )?;

        let vat_deductible: i64 = conn.query_row(
            "SELECT COALESCE(SUM(el.debit_cents - el.credit_cents), 0)
             FROM entry_line el
             JOIN entry e ON e.id = el.entry_id
             JOIN account a ON a.id = el.account_id
             WHERE e.status = 'posted'
               AND e.entry_date >= ?1 AND e.entry_date <= ?2
               AND el.vat_code = ?3
               AND a.number LIKE '44566%'",
            params![from_date, to_date, vc.code],
            |r| r.get(0),
        )?;

        let vat_44571: i64 = conn.query_row(
            "SELECT COALESCE(SUM(el.credit_cents - el.debit_cents), 0)
             FROM entry_line el
             JOIN entry e ON e.id = el.entry_id
             JOIN account a ON a.id = el.account_id
             WHERE e.status = 'posted'
               AND e.entry_date >= ?1 AND e.entry_date <= ?2
               AND el.vat_code = ?3
               AND a.number LIKE '44571%'",
            params![from_date, to_date, vc.code],
            |r| r.get(0),
        )?;

        let vat_4452: i64 = conn.query_row(
            "SELECT COALESCE(SUM(el.credit_cents - el.debit_cents), 0)
             FROM entry_line el
             JOIN entry e ON e.id = el.entry_id
             JOIN account a ON a.id = el.account_id
             WHERE e.status = 'posted'
               AND e.entry_date >= ?1 AND e.entry_date <= ?2
               AND el.vat_code = ?3
               AND a.number LIKE '4452%'",
            params![from_date, to_date, vc.code],
            |r| r.get(0),
        )?;

        let vat = match vc.direction.as_str() {
            "collected" => vat_44571,
            "deductible" => vat_deductible,
            // Autoliquidation : même montant des deux côtés (achat) ; vente chantier = 0 TVA
            "reverse" => vat_4452.max(vat_deductible),
            _ => 0,
        };

        if base == 0 && vat == 0 {
            continue;
        }

        match vc.direction.as_str() {
            "collected" => collected += vat_44571,
            "deductible" => deductible += vat_deductible,
            "reverse" => {
                // Due 4452 + déductible 44566 → net neutre ; Collectée (44571) inchangée.
                reverse_due += vat_4452;
                deductible += vat_deductible;
            }
            _ => {}
        }

        lines.push(VatReportLine {
            code: vc.code.clone(),
            label: vc.label.clone(),
            direction: vc.direction.clone(),
            rate_bp: vc.rate_bp,
            base_cents: base,
            vat_cents: vat,
        });
    }

    Ok(VatReport {
        lines,
        collected_cents: collected,
        deductible_cents: deductible,
        net_cents: collected + reverse_due - deductible,
        from_date: from_date.to_string(),
        to_date: to_date.to_string(),
    })
}

pub fn auxiliary_balance(
    conn: &Connection,
    from_date: Option<&str>,
    to_date: Option<&str>,
) -> DbResult<AuxBalanceReport> {
    let from = from_date.unwrap_or("0000-01-01");
    let to = to_date.unwrap_or("9999-12-31");
    let mut stmt = conn.prepare(
        "SELECT a.number, a.label,
                COALESCE(el.comp_aux_num, tp.code) AS aux_code,
                COALESCE(tp.name, el.comp_aux_num, '') AS aux_label,
                COALESCE(SUM(el.debit_cents), 0),
                COALESCE(SUM(el.credit_cents), 0)
         FROM entry_line el
         JOIN entry e ON e.id = el.entry_id
         JOIN account a ON a.id = el.account_id
         LEFT JOIN third_party tp ON tp.id = el.third_party_id
         WHERE e.status = 'posted'
           AND a.number IN ('401', '411')
           AND e.entry_date >= ?1 AND e.entry_date <= ?2
           AND COALESCE(el.comp_aux_num, tp.code) IS NOT NULL
         GROUP BY a.number, a.label, aux_code, aux_label
         ORDER BY a.number, aux_code",
    )?;
    let rows: Vec<AuxBalanceRow> = stmt
        .query_map(params![from, to], |r| {
            let debit: i64 = r.get(4)?;
            let credit: i64 = r.get(5)?;
            let net = debit - credit;
            Ok(AuxBalanceRow {
                account_number: r.get(0)?,
                account_label: r.get(1)?,
                aux_code: r.get(2)?,
                aux_label: r.get(3)?,
                debit_cents: debit,
                credit_cents: credit,
                solde_debit_cents: if net > 0 { net } else { 0 },
                solde_credit_cents: if net < 0 { -net } else { 0 },
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(AuxBalanceReport { rows })
}

pub fn export_vat_csv(report: &VatReport) -> String {
    let mut out = String::from("Code;Libellé;Sens;Taux %;Base HT;TVA\n");
    for l in &report.lines {
        let sens = match l.direction.as_str() {
            "collected" => "collected",
            "deductible" => "deductible",
            "reverse" => "autoliquidation",
            other => other,
        };
        out.push_str(&format!(
            "{};{};{};{};{};{}\n",
            l.code,
            l.label,
            sens,
            format_rate_bp(l.rate_bp),
            format_cents_csv(l.base_cents),
            format_cents_csv(l.vat_cents),
        ));
    }
    out.push_str(&format!(
        ";;;;Collectée;{}\n;;;;Déductible;{}\n;;;;Net à payer;{}\n",
        format_cents_csv(report.collected_cents),
        format_cents_csv(report.deductible_cents),
        format_cents_csv(report.net_cents),
    ));
    out
}

pub fn export_aux_csv(report: &AuxBalanceReport) -> String {
    let mut out = String::from(
        "Compte;Libellé compte;Auxiliaire;Libellé auxiliaire;Débit;Crédit;Solde D;Solde C\n",
    );
    for r in &report.rows {
        out.push_str(&format!(
            "{};{};{};{};{};{};{};{}\n",
            r.account_number,
            r.account_label,
            r.aux_code,
            r.aux_label,
            format_cents_csv(r.debit_cents),
            format_cents_csv(r.credit_cents),
            format_cents_csv(r.solde_debit_cents),
            format_cents_csv(r.solde_credit_cents),
        ));
    }
    out
}

pub fn format_cents_csv(cents: i64) -> String {
    let neg = cents < 0;
    let abs = cents.abs();
    let euros = abs / 100;
    let rem = abs % 100;
    let s = format!("{euros},{rem:02}");
    if neg {
        format!("-{s}")
    } else {
        s
    }
}

fn format_rate_bp(bp: i32) -> String {
    let whole = bp / 100;
    let frac = bp % 100;
    format!("{whole},{frac:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_demo_workspace, open_connection};
    use tempfile::tempdir;

    #[test]
    fn vat_report_matches_demo_lines() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("vat.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let report = vat_report(&conn, "2026-01-01", "2026-12-31").unwrap();
        assert_eq!(report.collected_cents, 260_000, "collectée");
        assert_eq!(report.deductible_cents, 136_000, "déductible");
        assert_eq!(report.net_cents, 124_000, "net");
        let t20c = report.lines.iter().find(|l| l.code == "T20C").unwrap();
        assert_eq!(t20c.base_cents, 1_300_000);
        assert_eq!(t20c.vat_cents, 260_000);
        let t20d = report.lines.iter().find(|l| l.code == "T20D").unwrap();
        assert_eq!(t20d.base_cents, 680_000);
        assert_eq!(t20d.vat_cents, 136_000);
    }

    #[test]
    fn reverse_charge_subcontract_is_neutral_on_net() {
        use crate::db::ledger;
        use crate::models::CreateEntryInput;
        use crate::models::EntryLineInput;

        let dir = tempdir().unwrap();
        let path = dir.path().join("reverse.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let before = vat_report(&conn, "2026-01-01", "2026-12-31").unwrap();

        let input = CreateEntryInput {
            journal_code: "ACH".into(),
            entry_date: "2026-06-15".into(),
            piece_ref: "ST-001".into(),
            label: "Sous-traitance chantier autoliquidation".into(),
            lines: vec![
                EntryLineInput {
                    account_number: "604".into(),
                    label: None,
                    debit_cents: 10_000,
                    credit_cents: 0,
                    vat_code: Some("T20R".into()),
                    third_party_id: None,
                    comp_aux_type: None,
                    comp_aux_num: None,
                },
                EntryLineInput {
                    account_number: "44566".into(),
                    label: None,
                    debit_cents: 2_000,
                    credit_cents: 0,
                    vat_code: Some("T20R".into()),
                    third_party_id: None,
                    comp_aux_type: None,
                    comp_aux_num: None,
                },
                EntryLineInput {
                    account_number: "4452".into(),
                    label: None,
                    debit_cents: 0,
                    credit_cents: 2_000,
                    vat_code: Some("T20R".into()),
                    third_party_id: None,
                    comp_aux_type: None,
                    comp_aux_num: None,
                },
                EntryLineInput {
                    account_number: "401".into(),
                    label: None,
                    debit_cents: 0,
                    credit_cents: 10_000,
                    vat_code: None,
                    third_party_id: Some(1),
                    comp_aux_type: None,
                    comp_aux_num: None,
                },
            ],
        };
        let entry = ledger::create_draft(&conn, &input).unwrap();
        ledger::post_entry(&conn, entry.id).unwrap();

        let after = vat_report(&conn, "2026-01-01", "2026-12-31").unwrap();
        assert_eq!(
            after.net_cents, before.net_cents,
            "autoliquidation achat neutre sur le net"
        );
        // 4452 due ≠ TVA collectée (44571) — Collectée ne doit pas enfler.
        assert_eq!(after.collected_cents, before.collected_cents);
        assert_eq!(after.deductible_cents, before.deductible_cents + 2_000);
        let t20r = after.lines.iter().find(|l| l.code == "T20R").unwrap();
        assert_eq!(t20r.base_cents, 10_000);
        assert_eq!(t20r.vat_cents, 2_000);
        assert_eq!(t20r.direction, "reverse");
    }

    #[test]
    fn rejects_and_purges_workspace_self_as_customer() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("self-client.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        conn.execute(
            "UPDATE organization SET name = '3PSI', siren = '933627960', siret = '93362796000018'",
            [],
        )
        .unwrap();

        let by_name = create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "C900".into(),
                name: "3PSI".into(),
                kind: "customer".into(),
                siret: None,
                email: None,
                address: None,
                routing_id: None,
                iban: None,
                bic: None,
            },
        );
        assert!(by_name.is_err(), "name match must refuse");

        let by_siret = create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "C901".into(),
                name: "Autre Libellé".into(),
                kind: "customer".into(),
                siret: Some("93362796000018".into()),
                email: None,
                address: None,
                routing_id: None,
                iban: None,
                bic: None,
            },
        );
        assert!(by_siret.is_err(), "SIRET match must refuse");

        // Bypass guard to simulate legacy row, then purge + list filter.
        conn.execute(
            "INSERT INTO third_party(code, name, kind, account_number, active, siret)
             VALUES ('C902', '3PSI SAS', 'customer', '411', 1, '93362796000018')",
            [],
        )
        .unwrap();
        let purged = purge_workspace_self_customers(&conn).unwrap();
        assert!(purged >= 1);
        let listed = list_third_parties(&conn).unwrap();
        assert!(
            listed
                .iter()
                .filter(|t| t.kind == "customer")
                .all(|t| !is_workspace_self_customer(
                    &crate::db::load_organization(&conn).unwrap(),
                    t
                )),
            "self must not appear in client list"
        );
        assert!(!listed.iter().any(|t| t.code == "C902"));

        // Supplier with same SIRET still allowed (preference = clients only).
        let supplier = create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "F900".into(),
                name: "3PSI".into(),
                kind: "supplier".into(),
                siret: Some("93362796000018".into()),
                email: None,
                address: None,
                routing_id: None,
                iban: None,
                bic: None,
            },
        );
        assert!(supplier.is_ok());
    }

    #[test]
    fn third_party_iban_bic_persist_and_update() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("iban-tp.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        let created = create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "F880".into(),
                name: "Fournisseur IBAN".into(),
                kind: "supplier".into(),
                siret: None,
                email: None,
                address: None,
                routing_id: None,
                iban: Some("FR76 3000 6000 0112 3456 7890 189".into()),
                bic: Some("agrifrpp".into()),
            },
        )
        .unwrap();
        assert_eq!(
            created.iban.as_deref(),
            Some("FR7630006000011234567890189")
        );
        assert_eq!(created.bic.as_deref(), Some("AGRIFRPP"));

        let listed = list_third_parties(&conn).unwrap();
        let found = listed.iter().find(|t| t.id == created.id).unwrap();
        assert_eq!(found.iban, created.iban);
        assert_eq!(found.bic, created.bic);

        let updated = update_third_party(
            &conn,
            created.id,
            &UpdateThirdPartyInput {
                name: "Fournisseur IBAN MAJ".into(),
                active: true,
                siret: None,
                email: None,
                address: None,
                routing_id: None,
                iban: Some("FR7616958000014398156414622".into()),
                bic: Some("QNTOFRP1XXX".into()),
            },
        )
        .unwrap();
        assert_eq!(updated.name, "Fournisseur IBAN MAJ");
        assert_eq!(
            updated.iban.as_deref(),
            Some("FR7616958000014398156414622")
        );
        assert_eq!(updated.bic.as_deref(), Some("QNTOFRP1XXX"));
    }

    #[test]
    fn party_name_normalize_strips_legal_form() {
        assert_eq!(normalize_party_name("  3PSI  SAS "), "3psi");
        assert!(party_matches_organization(
            &Organization {
                id: 1,
                name: "3PSI".into(),
                siren: "933627960".into(),
                siret: Some("93362796000018".into()),
                legal_form: "SAS".into(),
                vat_regime: "reel_normal".into(),
                address: None,
                capital_cents: 0,
                email: None,
                iban: None,
                bic: None,
                invoice_billing_notes: None,
                cfe_enabled: false,
                cvae_enabled: false,
            },
            Some("3PSI SAS"),
            None,
        ));
    }

    #[test]
    fn auxiliary_balance_ok() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("aux.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        let report = auxiliary_balance(&conn, Some("2026-01-01"), Some("2026-12-31")).unwrap();
        let find = |code: &str| report.rows.iter().find(|r| r.aux_code == code).unwrap();
        let f001 = find("F001");
        assert_eq!(f001.solde_credit_cents, 96_000);
        assert_eq!(f001.solde_debit_cents, 0);
        let f002 = find("F002");
        assert_eq!(f002.solde_credit_cents, 600_000);
        let c001 = find("C001");
        assert_eq!(c001.solde_debit_cents, 0);
        assert_eq!(c001.solde_credit_cents, 0);
        let c002 = find("C002");
        assert_eq!(c002.solde_debit_cents, 1_200_000);
    }
}
