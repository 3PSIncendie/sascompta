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

/// Client par défaut quand la facture ne permet pas de reconnaître le tiers.
pub const DEFAULT_CUSTOMER_NAME: &str = "Atlantique Automatisme Incendie";
/// Code réservé (évite de voler C001/C002 démo au seed).
pub const DEFAULT_CUSTOMER_CODE: &str = "CAAI";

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

fn load_third_party_by_id(conn: &Connection, id: i64) -> DbResult<ThirdParty> {
    conn.query_row(
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE id = ?1",
        params![id],
        map_third_party_row,
    )
    .map_err(|_| "Tiers introuvable".into())
}

fn list_customers_raw(conn: &Connection, active_only: bool) -> DbResult<Vec<ThirdParty>> {
    let sql = if active_only {
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE kind = 'customer' AND active = 1 ORDER BY id"
    } else {
        "SELECT id, code, name, kind, account_number, active, siret, email, address, routing_id, iban, bic
         FROM third_party WHERE kind = 'customer' ORDER BY id"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], map_third_party_row)?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// Clé d’identité client : SIREN (9) si SIRET connu, sinon nom normalisé.
pub fn customer_identity_key(name: &str, siret: Option<&str>) -> Option<String> {
    if let Some(s) = siret {
        let digits = digits_only(s);
        if digits.len() >= 9 {
            return Some(format!("siret:{}", &digits[..9]));
        }
    }
    let norm = normalize_party_name(name);
    if norm.len() >= 2 {
        Some(format!("name:{norm}"))
    } else {
        None
    }
}

fn customer_identity_of(tp: &ThirdParty) -> Option<String> {
    customer_identity_key(&tp.name, tp.siret.as_deref())
}

/// True si nom/SIRET correspondent au même client (SIRET prioritaire, sinon nom).
pub fn party_matches_customer(
    tp: &ThirdParty,
    name: Option<&str>,
    siret: Option<&str>,
) -> bool {
    if tp.kind != "customer" {
        return false;
    }
    if let Some(s) = siret {
        let party = digits_only(s);
        if let Some(ref tp_siret) = tp.siret {
            let known = digits_only(tp_siret);
            if party.len() >= 9 && known.len() >= 9 && party[..9] == known[..9] {
                return true;
            }
        }
    }
    if let Some(n) = name {
        let a = normalize_party_name(n);
        let b = normalize_party_name(&tp.name);
        if a.len() >= 2 && a == b {
            return true;
        }
    }
    false
}

/// Cherche un client actif déjà connu (SIRET puis nom normalisé).
pub fn find_matching_customer(
    conn: &Connection,
    name: Option<&str>,
    siret: Option<&str>,
) -> DbResult<Option<ThirdParty>> {
    let customers = list_customers_raw(conn, true)?;
    if let Some(s) = siret {
        let digits = digits_only(s);
        if digits.len() >= 9 {
            if let Some(hit) = customers.iter().find(|t| {
                t.siret
                    .as_deref()
                    .map(|x| {
                        let d = digits_only(x);
                        d.len() >= 9 && d[..9] == digits[..9]
                    })
                    .unwrap_or(false)
            }) {
                return Ok(Some(hit.clone()));
            }
        }
    }
    if let Some(n) = name {
        let needle = normalize_party_name(n);
        if needle.len() >= 2 {
            if let Some(hit) = customers
                .into_iter()
                .find(|t| normalize_party_name(&t.name) == needle)
            {
                return Ok(Some(hit));
            }
        }
    }
    Ok(None)
}

fn next_customer_code(conn: &Connection) -> DbResult<String> {
    let mut stmt = conn.prepare(
        "SELECT code FROM third_party WHERE kind = 'customer'",
    )?;
    let codes = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut max = 0i64;
    for code in codes.filter_map(|r| r.ok()) {
        let trimmed = code.trim();
        if let Some(rest) = trimmed
            .strip_prefix('C')
            .or_else(|| trimmed.strip_prefix('c'))
        {
            if let Ok(n) = rest.parse::<i64>() {
                max = max.max(n);
            }
        }
    }
    Ok(format!("C{:03}", max + 1))
}

/// Crée ou réactive « Atlantique Automatisme Incendie » (un seul code).
pub fn ensure_default_customer(conn: &Connection) -> DbResult<ThirdParty> {
    if let Some(existing) =
        find_matching_customer(conn, Some(DEFAULT_CUSTOMER_NAME), None)?
    {
        if !existing.active {
            conn.execute(
                "UPDATE third_party SET active = 1, name = ?1 WHERE id = ?2",
                params![DEFAULT_CUSTOMER_NAME, existing.id],
            )?;
            return load_third_party_by_id(conn, existing.id);
        }
        // Harmonise le libellé canonique sans toucher au code.
        if existing.name != DEFAULT_CUSTOMER_NAME {
            conn.execute(
                "UPDATE third_party SET name = ?1 WHERE id = ?2",
                params![DEFAULT_CUSTOMER_NAME, existing.id],
            )?;
            return load_third_party_by_id(conn, existing.id);
        }
        return Ok(existing);
    }
    // Client inactif hors filtre active_only ?
    let all = list_customers_raw(conn, false)?;
    if let Some(inactive) = all.into_iter().find(|t| {
        normalize_party_name(&t.name) == normalize_party_name(DEFAULT_CUSTOMER_NAME)
    }) {
        conn.execute(
            "UPDATE third_party SET active = 1, name = ?1 WHERE id = ?2",
            params![DEFAULT_CUSTOMER_NAME, inactive.id],
        )?;
        return load_third_party_by_id(conn, inactive.id);
    }
    // Préfère le code réservé CAAI s’il est libre, sinon prochain C###.
    let code_taken: i64 = conn.query_row(
        "SELECT COUNT(*) FROM third_party WHERE code = ?1",
        params![DEFAULT_CUSTOMER_CODE],
        |r| r.get(0),
    )?;
    let code = if code_taken == 0 {
        DEFAULT_CUSTOMER_CODE.to_string()
    } else {
        next_customer_code(conn)?
    };
    create_third_party(
        conn,
        &CreateThirdPartyInput {
            code,
            name: DEFAULT_CUSTOMER_NAME.into(),
            kind: "customer".into(),
            siret: None,
            email: None,
            address: None,
            routing_id: None,
            iban: None,
            bic: None,
        },
    )
}

/// Client reconnu, sinon défaut Atlantique (crée si besoin).
pub fn resolve_customer_or_default(
    conn: &Connection,
    name: Option<&str>,
    siret: Option<&str>,
) -> DbResult<ThirdParty> {
    if let Some(hit) = find_matching_customer(conn, name, siret)? {
        return Ok(hit);
    }
    // Nom vide / non reconnu → défaut.
    ensure_default_customer(conn)
}

fn count_customer_refs(conn: &Connection, id: i64) -> DbResult<i64> {
    let inv: i64 = conn.query_row(
        "SELECT COUNT(*) FROM invoice WHERE third_party_id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    let quotes: i64 = conn.query_row(
        "SELECT COUNT(*) FROM quote WHERE third_party_id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    let orders: i64 = conn.query_row(
        "SELECT COUNT(*) FROM customer_order WHERE third_party_id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    let lines: i64 = conn.query_row(
        "SELECT COUNT(*) FROM entry_line WHERE third_party_id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    Ok(inv + quotes + orders + lines)
}

/// Réaffecte toutes les FK métier d’un tiers vers un autre (intégrité comptable).
pub fn reassign_third_party_refs(
    conn: &Connection,
    from_id: i64,
    to_id: i64,
    to_code: &str,
) -> DbResult<()> {
    if from_id == to_id {
        return Ok(());
    }
    conn.execute(
        "UPDATE invoice SET third_party_id = ?1 WHERE third_party_id = ?2",
        params![to_id, from_id],
    )?;
    conn.execute(
        "UPDATE quote SET third_party_id = ?1 WHERE third_party_id = ?2",
        params![to_id, from_id],
    )?;
    conn.execute(
        "UPDATE customer_order SET third_party_id = ?1 WHERE third_party_id = ?2",
        params![to_id, from_id],
    )?;
    conn.execute(
        "UPDATE entry_line SET third_party_id = ?1, comp_aux_num = ?2
         WHERE third_party_id = ?3",
        params![to_id, to_code, from_id],
    )?;
    Ok(())
}

fn prefer_customer_keeper(a: &ThirdParty, b: &ThirdParty, refs_a: i64, refs_b: i64) -> bool {
    let a_default = normalize_party_name(&a.name) == normalize_party_name(DEFAULT_CUSTOMER_NAME);
    let b_default = normalize_party_name(&b.name) == normalize_party_name(DEFAULT_CUSTOMER_NAME);
    if a_default != b_default {
        return a_default;
    }
    if a.active != b.active {
        return a.active;
    }
    if refs_a != refs_b {
        return refs_a > refs_b;
    }
    // Préfère un code C### « propre », puis le plus petit id.
    let score = |tp: &ThirdParty| -> (i32, i64, i64) {
        let c = tp.code.trim();
        let is_c = c
            .strip_prefix('C')
            .or_else(|| c.strip_prefix('c'))
            .and_then(|r| r.parse::<i64>().ok())
            .map(|n| (0, n))
            .unwrap_or((1, i64::MAX));
        (is_c.0, is_c.1, tp.id)
    };
    score(a) <= score(b)
}

/// Fusionne les doublons clients (même SIREN / même nom) → un seul code actif.
pub fn merge_duplicate_customers(conn: &Connection) -> DbResult<usize> {
    let customers = list_customers_raw(conn, false)?;
    use std::collections::HashMap;
    let mut groups: HashMap<String, Vec<ThirdParty>> = HashMap::new();
    for tp in customers {
        if let Some(key) = customer_identity_of(&tp) {
            groups.entry(key).or_default().push(tp);
        }
    }
    let mut merged = 0usize;
    for (_key, mut group) in groups {
        if group.len() < 2 {
            continue;
        }
        // Choisit le keeper.
        let mut keeper = group.remove(0);
        let mut keeper_refs = count_customer_refs(conn, keeper.id)?;
        let mut losers = Vec::new();
        for cand in group {
            let cand_refs = count_customer_refs(conn, cand.id)?;
            if prefer_customer_keeper(&cand, &keeper, cand_refs, keeper_refs) {
                losers.push(keeper);
                keeper = cand;
                keeper_refs = cand_refs;
            } else {
                losers.push(cand);
            }
        }
        if !keeper.active {
            conn.execute(
                "UPDATE third_party SET active = 1 WHERE id = ?1",
                params![keeper.id],
            )?;
            keeper.active = true;
        }
        for loser in losers {
            reassign_third_party_refs(conn, loser.id, keeper.id, &keeper.code)?;
            conn.execute(
                "UPDATE third_party SET active = 0 WHERE id = ?1",
                params![loser.id],
            )?;
            merged += 1;
        }
    }
    Ok(merged)
}

/// Factures / devis / commandes encore pointées sur « moi » → client défaut.
pub fn remap_self_customer_documents_to_default(conn: &Connection) -> DbResult<usize> {
    let org = match crate::db::load_organization(conn) {
        Ok(o) => o,
        Err(_) => return Ok(0),
    };
    let default_tp = ensure_default_customer(conn)?;
    let all = list_customers_raw(conn, false)?;
    let mut n = 0usize;
    for tp in all {
        if !is_workspace_self_customer(&org, &tp) {
            continue;
        }
        if tp.id == default_tp.id {
            continue;
        }
        let before_inv: i64 = conn.query_row(
            "SELECT COUNT(*) FROM invoice WHERE third_party_id = ?1",
            params![tp.id],
            |r| r.get(0),
        )?;
        let before_q: i64 = conn.query_row(
            "SELECT COUNT(*) FROM quote WHERE third_party_id = ?1",
            params![tp.id],
            |r| r.get(0),
        )?;
        let before_o: i64 = conn.query_row(
            "SELECT COUNT(*) FROM customer_order WHERE third_party_id = ?1",
            params![tp.id],
            |r| r.get(0),
        )?;
        let before_el: i64 = conn.query_row(
            "SELECT COUNT(*) FROM entry_line WHERE third_party_id = ?1",
            params![tp.id],
            |r| r.get(0),
        )?;
        reassign_third_party_refs(conn, tp.id, default_tp.id, &default_tp.code)?;
        n += (before_inv + before_q + before_o + before_el) as usize;
    }
    Ok(n)
}

/// Nettoyage idempotent à l’ouverture : un code par client + défaut Atlantique.
pub fn cleanup_customer_codes(conn: &Connection) -> DbResult<CleanupCustomerCodesReport> {
    let purged_self = purge_workspace_self_customers(conn)?;
    let default_tp = ensure_default_customer(conn)?;
    let remapped_self_docs = remap_self_customer_documents_to_default(conn)?;
    let merged_duplicates = merge_duplicate_customers(conn)?;
    // Re-ensure après merge (si Atlantique était un doublon absorbé ailleurs).
    let default_tp = ensure_default_customer(conn).unwrap_or(default_tp);
    Ok(CleanupCustomerCodesReport {
        purged_self,
        remapped_self_docs,
        merged_duplicates,
        default_customer_id: default_tp.id,
        default_customer_code: default_tp.code,
    })
}

#[derive(Debug, Clone)]
pub struct CleanupCustomerCodesReport {
    pub purged_self: usize,
    pub remapped_self_docs: usize,
    pub merged_duplicates: usize,
    pub default_customer_id: i64,
    pub default_customer_code: String,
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
        // Un code par client : refuse un doublon actif (SIRET / raison sociale).
        if let Some(existing) =
            find_matching_customer(conn, Some(&input.name), input.siret.as_deref())?
        {
            return Err(format!(
                "Ce client existe déjà sous le code {} — un seul code par client.",
                existing.code
            )
            .into());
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
        let supplier_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'F001'",
                [],
                |r| r.get(0),
            )
            .unwrap();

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
                    third_party_id: Some(supplier_id),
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
    fn cleanup_ensures_atlantique_merges_duplicates_and_defaults() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("clients-clean.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();

        // Doublons même client (nom normalisé).
        create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "C910".into(),
                name: "Beta Client SAS".into(),
                kind: "customer".into(),
                siret: Some("11122233300012".into()),
                email: None,
                address: None,
                routing_id: None,
                iban: None,
                bic: None,
            },
        )
        .unwrap();
        // Bypass create guard pour simuler un doublon legacy.
        conn.execute(
            "INSERT INTO third_party(code, name, kind, account_number, active, siret)
             VALUES ('C911', 'Beta Client', 'customer', '411', 1, '11122233300099')",
            [],
        )
        .unwrap();
        let dup_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C911'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        // Facture pointée sur le doublon.
        conn.execute(
            "INSERT INTO invoice(
                number, kind, third_party_id, status, issue_date, due_date,
                ht_cents, vat_cents, ttc_cents, paid_cents, vat_mode, vat_code,
                created_at, updated_at, source
             ) VALUES (
                'TEST-DUP-1', 'standard', ?1, 'issued', '2026-06-01', '2026-07-01',
                1000, 200, 1200, 0, 'normale', 'T20C',
                '2026-06-01T00:00:00Z', '2026-06-01T00:00:00Z', 'native'
             )",
            params![dup_id],
        )
        .unwrap();

        let report = cleanup_customer_codes(&conn).unwrap();
        assert_eq!(report.default_customer_code, DEFAULT_CUSTOMER_CODE);
        assert!(report.merged_duplicates >= 1);

        let active_beta: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM third_party
                 WHERE kind = 'customer' AND active = 1
                   AND replace(coalesce(siret,''), ' ', '') LIKE '111222333%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(active_beta, 1, "un seul code actif pour Beta");

        let inv_tp: i64 = conn
            .query_row(
                "SELECT third_party_id FROM invoice WHERE number = 'TEST-DUP-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let keeper_active: i64 = conn
            .query_row(
                "SELECT active FROM third_party WHERE id = ?1",
                params![inv_tp],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(keeper_active, 1);

        // Non reconnu → Atlantique.
        let fallback = resolve_customer_or_default(&conn, Some("Inconnu XYZ"), None).unwrap();
        assert_eq!(fallback.name, DEFAULT_CUSTOMER_NAME);
        assert_eq!(fallback.code, report.default_customer_code);

        // Doublon refusé à la création.
        let dup_create = create_third_party(
            &conn,
            &CreateThirdPartyInput {
                code: "C999".into(),
                name: "Atlantique Automatisme Incendie".into(),
                kind: "customer".into(),
                siret: None,
                email: None,
                address: None,
                routing_id: None,
                iban: None,
                bic: None,
            },
        );
        assert!(dup_create.is_err());
    }

    #[test]
    fn cleanup_remaps_self_customer_invoices_to_atlantique() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("self-remap.sascompta");
        create_demo_workspace(&path).unwrap();
        let conn = open_connection(&path).unwrap();
        conn.execute(
            "UPDATE organization SET name = '3PSI', siren = '933627960', siret = '93362796000018'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO third_party(code, name, kind, account_number, active, siret)
             VALUES ('C902', '3PSI SAS', 'customer', '411', 1, '93362796000018')",
            [],
        )
        .unwrap();
        let self_id: i64 = conn
            .query_row(
                "SELECT id FROM third_party WHERE code = 'C902'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO invoice(
                number, kind, third_party_id, status, issue_date, due_date,
                ht_cents, vat_cents, ttc_cents, paid_cents, vat_mode, vat_code,
                created_at, updated_at, source
             ) VALUES (
                'SELF-1', 'standard', ?1, 'issued', '2026-06-01', '2026-07-01',
                1000, 0, 1000, 0, 'sans', 'TEX',
                '2026-06-01T00:00:00Z', '2026-06-01T00:00:00Z', 'native'
             )",
            params![self_id],
        )
        .unwrap();

        let report = cleanup_customer_codes(&conn).unwrap();
        assert!(report.purged_self >= 1 || report.remapped_self_docs >= 1);
        let inv_name: String = conn
            .query_row(
                "SELECT tp.name FROM invoice i
                 JOIN third_party tp ON tp.id = i.third_party_id
                 WHERE i.number = 'SELF-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(inv_name, DEFAULT_CUSTOMER_NAME);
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
