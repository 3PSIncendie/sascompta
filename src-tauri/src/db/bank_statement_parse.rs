//! Parse relevés bancaires multi-lignes (OFX/QFX + CSV) → mouvements unitaires.
//!
//! HITL : le parse ne poste jamais au ledger ; il enrichit seulement `extraction_json`
//! (`bankMovements`) pour les propositions `match_bank` / l’écran Banque.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

/// Mouvement unitaire extrait d’un relevé (montant toujours positif + sens).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BankStatementMovement {
    /// Index 0-based stable dans le relevé.
    pub index: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fitid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub amount_cents: i64,
    /// `credit` = entrée (débit 512) ; `debit` = sortie (crédit 512).
    pub direction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `pending` | `matched` | `ignored`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_invoice_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<i64>,
    /// Motif HITL si `ignored` (jamais un post).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ParsedBankStatement {
    pub format: String,
    pub movements: Vec<BankStatementMovement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Solde de clôture relevé (OFX LEDGERBAL / CSV Solde) — convention banque :
    /// positif = avoir (équivalent solde débit 512).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing_balance_cents: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing_balance_date: Option<String>,
}

pub fn looks_like_ofx(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    upper.contains("OFXHEADER")
        || upper.contains("<OFX")
        || upper.contains("<STMTTRN")
        || upper.contains("<BANKTRANLIST")
}

pub fn looks_like_bank_csv(text: &str) -> bool {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return false;
    }
    let lower = first.to_lowercase();
    let has_date = lower.contains("date");
    let has_amount = lower.contains("montant")
        || lower.contains("amount")
        || lower.contains("débit")
        || lower.contains("debit")
        || lower.contains("crédit")
        || lower.contains("credit");
    (first.contains(';') || first.contains(',')) && has_date && has_amount
}

pub fn is_bank_statement_file(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "ofx" | "qfx" | "csv"
    )
}

/// Lit un fichier texte (UTF-8, fallback Latin-1 lossy).
pub fn read_text_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Lecture relevé : {e}"))?;
    Ok(decode_bytes(&bytes))
}

fn decode_bytes(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // Latin-1 lossy (banques FR / Windows)
    bytes.iter().map(|&b| b as char).collect()
}

/// Parse OFX/QFX ou CSV selon extension + contenu.
pub fn parse_bank_statement_file(path: &Path) -> Result<ParsedBankStatement, String> {
    let text = read_text_file(path)?;
    parse_bank_statement_text(&text, path)
}

pub fn parse_bank_statement_text(text: &str, path_hint: &Path) -> Result<ParsedBankStatement, String> {
    let ext = path_hint
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "ofx" | "qfx") || looks_like_ofx(text) {
        return parse_ofx(text);
    }
    if ext == "csv" || looks_like_bank_csv(text) {
        return parse_csv(text);
    }
    Err("Format relevé non reconnu (OFX/QFX/CSV attendu)".into())
}

/// Enrichit un payload d’extraction avec les mouvements parsés (sans poster).
pub fn enrich_extraction_with_movements(payload: &mut Value, parsed: &ParsedBankStatement) {
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    obj.insert("docType".into(), json!("bank_statement"));
    obj.insert("bankStatementFormat".into(), json!(parsed.format));
    obj.insert("bankMovements".into(), json!(parsed.movements));
    obj.insert(
        "bankMovementsCount".into(),
        json!(parsed.movements.len() as i64),
    );
    if let Some(ref acc) = parsed.account_id {
        obj.insert("bankAccountId".into(), json!(acc));
    }
    if let Some(ref cur) = parsed.currency {
        obj.insert("bankCurrency".into(), json!(cur));
    }
    if let Some(cents) = parsed.closing_balance_cents {
        obj.insert("bankClosingBalanceCents".into(), json!(cents));
    }
    if let Some(ref d) = parsed.closing_balance_date {
        obj.insert("bankClosingBalanceDate".into(), json!(d));
    }
    // Compat mono-ligne : premier mouvement pending comme montant / sens par défaut.
    if let Some(first) = parsed.movements.first() {
        obj.insert("htCents".into(), json!(first.amount_cents));
        obj.insert("ttcCents".into(), json!(first.amount_cents));
        obj.insert("bankDirection".into(), json!(first.direction));
        if let Some(ref d) = first.date {
            obj.insert("issueDate".into(), json!(d));
        }
        if let Some(ref l) = first.label {
            obj.insert("invoiceNumber".into(), json!(l.chars().take(40).collect::<String>()));
        }
    }
    obj.insert("vatMode".into(), json!("sans"));
    obj.insert("vatCode".into(), json!("TEX"));
    obj.insert("htAccount".into(), json!("471"));
    obj.insert("counterpartAccount".into(), json!("512"));
    obj.insert("journalCode".into(), json!("BQ"));
    obj.insert(
        "notes".into(),
        json!(format!(
            "Relevé {} : {} mouvement(s) — lettrage unitaire HITL (jamais auto).",
            parsed.format,
            parsed.movements.len()
        )),
    );
    obj.insert("postingSupported".into(), json!(true));
}

/// Lit `bankMovements` depuis extraction ; vide si absent / invalide.
pub fn movements_from_extraction(extraction: &Value) -> Vec<BankStatementMovement> {
    let Some(arr) = extraction.get("bankMovements").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| serde_json::from_value::<BankStatementMovement>(v.clone()).ok())
        .collect()
}

pub fn write_movements_to_extraction(
    extraction: &mut Value,
    movements: &[BankStatementMovement],
) {
    if let Some(obj) = extraction.as_object_mut() {
        obj.insert("bankMovements".into(), json!(movements));
        obj.insert(
            "bankMovementsCount".into(),
            json!(movements.len() as i64),
        );
        let pending = movements.iter().filter(|m| m.status == "pending").count();
        obj.insert("bankMovementsPending".into(), json!(pending as i64));
    }
}

/// Solde de clôture extrait (OFX/CSV) depuis `extraction_json`.
pub fn closing_balance_from_extraction(extraction: &Value) -> (Option<i64>, Option<String>) {
    let cents = extraction
        .get("bankClosingBalanceCents")
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_f64().map(|f| f as i64))
                .or_else(|| v.as_str().and_then(|s| parse_signed_amount_to_cents(s)))
        });
    let date = extraction
        .get("bankClosingBalanceDate")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    (cents, date)
}

/// Compte banque configuré sur le relevé (défaut 512).
pub fn bank_account_from_extraction(extraction: &Value) -> String {
    for key in ["bankAccount", "counterpartAccount", "confirmedCounterpartAccount"] {
        if let Some(acc) = extraction
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            // Contrepartie 471 n’est pas le compte banque — ne garder que 512*.
            if acc.starts_with("512") {
                return acc.to_string();
            }
        }
    }
    "512".into()
}

// —— OFX ————————————————————————————————————————————————————————————————

fn parse_ofx(text: &str) -> Result<ParsedBankStatement, String> {
    let account_id = ofx_tag_value(text, "ACCTID");
    let currency = ofx_tag_value(text, "CURDEF").or_else(|| ofx_tag_value(text, "CURRENCY"));
    let (closing_balance_cents, closing_balance_date) = parse_ofx_ledger_balance(text);

    let mut movements = Vec::new();
    let upper = text.to_ascii_uppercase();
    let mut search_from = 0usize;
    let mut index: i64 = 0;
    while let Some(rel) = upper[search_from..].find("<STMTTRN") {
        let start = search_from + rel;
        let after_open = upper[start..]
            .find('>')
            .map(|i| start + i + 1)
            .unwrap_or(start);
        let end = upper[after_open..]
            .find("</STMTTRN")
            .map(|i| after_open + i)
            .or_else(|| {
                // SGML : prochaine balise STMTTRN ou BANKTRANLIST
                let next_trn = upper[after_open + 1..]
                    .find("<STMTTRN")
                    .map(|i| after_open + 1 + i);
                let next_end_list = upper[after_open..]
                    .find("</BANKTRANLIST")
                    .map(|i| after_open + i);
                match (next_trn, next_end_list) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }
            })
            .unwrap_or(text.len());
        let block = &text[after_open..end.min(text.len())];
        if let Some(mov) = parse_ofx_stmttrn(block, index) {
            movements.push(mov);
            index += 1;
        }
        search_from = end.max(start + 1);
        if search_from >= text.len() {
            break;
        }
    }

    if movements.is_empty() {
        return Err("Aucun mouvement <STMTTRN> trouvé dans l’OFX".into());
    }
    Ok(ParsedBankStatement {
        format: "ofx".into(),
        movements,
        account_id,
        currency,
        closing_balance_cents,
        closing_balance_date,
    })
}

/// OFX `<LEDGERBAL>` (prioritaire) ou `<AVAILBAL>` → solde + date.
fn parse_ofx_ledger_balance(text: &str) -> (Option<i64>, Option<String>) {
    let upper = text.to_ascii_uppercase();
    for tag in ["LEDGERBAL", "AVAILBAL"] {
        let needle = format!("<{tag}");
        let Some(pos) = upper.find(&needle) else {
            continue;
        };
        let end = upper[pos..]
            .find(&format!("</{tag}"))
            .map(|i| pos + i)
            .or_else(|| {
                // SGML : prochaine balise de même niveau
                let after = pos + needle.len();
                upper[after..]
                    .find("<LEDGERBAL")
                    .or_else(|| upper[after..].find("<AVAILBAL"))
                    .or_else(|| upper[after..].find("<BANKTRANLIST"))
                    .or_else(|| upper[after..].find("</STMTRS"))
                    .map(|i| after + i)
            })
            .unwrap_or(text.len().min(pos + 400));
        let block = &text[pos..end.min(text.len())];
        let amount = ofx_tag_value(block, "BALAMT")
            .and_then(|s| parse_signed_amount_to_cents(&s));
        let date = ofx_tag_value(block, "DTASOF").and_then(|d| normalize_ofx_date(&d));
        if amount.is_some() {
            return (amount, date);
        }
    }
    // Fallback : BALAMT hors bloc (certains exports)
    let amount = ofx_tag_value(text, "BALAMT").and_then(|s| parse_signed_amount_to_cents(&s));
    let date = ofx_tag_value(text, "DTASOF").and_then(|d| normalize_ofx_date(&d));
    (amount, date)
}

fn parse_ofx_stmttrn(block: &str, index: i64) -> Option<BankStatementMovement> {
    let amount_raw = ofx_tag_value(block, "TRNAMT")?;
    let amount_signed = parse_signed_amount_to_cents(&amount_raw)?;
    if amount_signed == 0 {
        return None;
    }
    let direction = if amount_signed > 0 {
        "credit".to_string()
    } else {
        "debit".to_string()
    };
    let trntype = ofx_tag_value(block, "TRNTYPE").map(|s| s.to_ascii_uppercase());
    let direction = match trntype.as_deref() {
        Some("CREDIT") | Some("DEP") | Some("DIRECTDEP") => "credit".to_string(),
        Some("DEBIT") | Some("XFER") | Some("PAYMENT") | Some("CHECK") | Some("ATM")
            if amount_signed < 0 =>
        {
            "debit".to_string()
        }
        Some("DEBIT") | Some("PAYMENT") | Some("CHECK") | Some("ATM") if amount_signed > 0 => {
            // Certaines banques mettent TRNAMT positif + TRNTYPE DEBIT
            "debit".to_string()
        }
        _ => direction,
    };
    let date = ofx_tag_value(block, "DTPOSTED")
        .or_else(|| ofx_tag_value(block, "DTUSER"))
        .and_then(|d| normalize_ofx_date(&d));
    let fitid = ofx_tag_value(block, "FITID");
    let name = ofx_tag_value(block, "NAME");
    let memo = ofx_tag_value(block, "MEMO");
    let label = match (name.clone(), memo) {
        (Some(n), Some(m)) if !m.is_empty() && m != n => Some(format!("{n} — {m}")),
        (Some(n), _) => Some(n),
        (None, Some(m)) => Some(m),
        _ => None,
    };
    Some(BankStatementMovement {
        index,
        fitid,
        date,
        amount_cents: amount_signed.abs(),
        direction,
        label,
        name,
        status: "pending".into(),
        matched_invoice_id: None,
        entry_id: None,
        ignore_reason: None,
    })
}

fn ofx_tag_value(text: &str, tag: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let needle = format!("<{tag}");
    let needle_u = needle.to_ascii_uppercase();
    let pos = upper.find(&needle_u)?;
    let after = &text[pos + needle.len()..];
    // <TAG>value ou <TAG>value</TAG>
    let after = after.trim_start_matches(|c: char| c != '>' && c != '\n' && c != '\r');
    let after = after.strip_prefix('>').unwrap_or(after);
    let end_close = after
        .find("</")
        .or_else(|| after.find('<'))
        .unwrap_or_else(|| {
            after
                .find('\n')
                .or_else(|| after.find('\r'))
                .unwrap_or(after.len())
        });
    let val = after[..end_close].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn normalize_ofx_date(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let y = &digits[0..4];
    let m = &digits[4..6];
    let d = &digits[6..8];
    Some(format!("{y}-{m}-{d}"))
}

// —— CSV ————————————————————————————————————————————————————————————————

#[derive(Debug, Clone, Copy)]
struct CsvCols {
    date: usize,
    label: Option<usize>,
    amount: Option<usize>,
    debit: Option<usize>,
    credit: Option<usize>,
    direction: Option<usize>,
    /// Colonne solde courant — dernière valeur non vide = clôture.
    solde: Option<usize>,
}

fn parse_csv(text: &str) -> Result<ParsedBankStatement, String> {
    let mut lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return Err("CSV relevé vide".into());
    }
    let delim = detect_delim(lines[0]);
    let header_cells = split_csv_line(lines[0], delim);
    let cols = map_csv_headers(&header_cells).ok_or_else(|| {
        "En-têtes CSV non reconnus (attendu date + montant/débit/crédit)".to_string()
    })?;
    lines.remove(0);

    let mut movements = Vec::new();
    let mut index: i64 = 0;
    let mut last_solde: Option<i64> = None;
    let mut last_date: Option<String> = None;
    for line in lines {
        let cells = split_csv_line(line, delim);
        if cells.is_empty() {
            continue;
        }
        let date = cells.get(cols.date).map(|s| s.trim()).filter(|s| !s.is_empty());
        let date = date.and_then(normalize_csv_date);
        let label = cols
            .label
            .and_then(|i| cells.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(s_i) = cols.solde {
            if let Some(raw) = cells.get(s_i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if let Some(v) = parse_signed_amount_to_cents(raw) {
                    last_solde = Some(v);
                    if date.is_some() {
                        last_date = date.clone();
                    }
                }
            }
        }

        let (amount_cents, direction) = if let (Some(d_i), Some(c_i)) = (cols.debit, cols.credit) {
            let deb = cells
                .get(d_i)
                .and_then(|s| parse_signed_amount_to_cents(s.trim()))
                .unwrap_or(0)
                .abs();
            let cred = cells
                .get(c_i)
                .and_then(|s| parse_signed_amount_to_cents(s.trim()))
                .unwrap_or(0)
                .abs();
            if deb == 0 && cred == 0 {
                continue;
            }
            if cred > 0 && deb == 0 {
                (cred, "credit".to_string())
            } else if deb > 0 && cred == 0 {
                (deb, "debit".to_string())
            } else if cred >= deb {
                (cred, "credit".to_string())
            } else {
                (deb, "debit".to_string())
            }
        } else if let Some(a_i) = cols.amount {
            let raw = cells.get(a_i).map(|s| s.trim()).unwrap_or("");
            let signed = parse_signed_amount_to_cents(raw).unwrap_or(0);
            if signed == 0 {
                continue;
            }
            let mut direction = if signed > 0 {
                "credit".to_string()
            } else {
                "debit".to_string()
            };
            if let Some(dir_i) = cols.direction {
                if let Some(d) = cells.get(dir_i).map(|s| s.trim().to_lowercase()) {
                    if d.starts_with('c')
                        || d.contains("credit")
                        || d.contains("crédit")
                        || d == "+"
                        || d == "entrée"
                        || d == "entree"
                    {
                        direction = "credit".into();
                    } else if d.starts_with('d')
                        || d.contains("debit")
                        || d.contains("débit")
                        || d == "-"
                        || d == "sortie"
                    {
                        direction = "debit".into();
                    }
                }
            }
            (signed.abs(), direction)
        } else {
            continue;
        };

        if date.is_some() {
            last_date = date.clone().or(last_date);
        }

        movements.push(BankStatementMovement {
            index,
            fitid: None,
            date,
            amount_cents,
            direction,
            label: label.clone(),
            name: label,
            status: "pending".into(),
            matched_invoice_id: None,
            entry_id: None,
            ignore_reason: None,
        });
        index += 1;
    }

    if movements.is_empty() {
        return Err("Aucun mouvement exploitable dans le CSV".into());
    }
    let closing_balance_date = last_date.or_else(|| {
        movements
            .iter()
            .rev()
            .find_map(|m| m.date.clone())
    });
    Ok(ParsedBankStatement {
        format: "csv".into(),
        movements,
        account_id: None,
        currency: None,
        closing_balance_cents: last_solde,
        closing_balance_date,
    })
}

fn detect_delim(header: &str) -> char {
    let semi = header.matches(';').count();
    let comma = header.matches(',').count();
    let tab = header.matches('\t').count();
    if tab >= semi && tab >= comma && tab > 0 {
        '\t'
    } else if semi >= comma {
        ';'
    } else {
        ','
    }
}

fn split_csv_line(line: &str, delim: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            out.push(cur);
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

fn map_csv_headers(headers: &[String]) -> Option<CsvCols> {
    let norm: Vec<String> = headers
        .iter()
        .map(|h| {
            h.trim()
                .to_lowercase()
                .replace(['é', 'è', 'ê'], "e")
                .replace('à', "a")
                .replace('ù', "u")
                .replace('ô', "o")
        })
        .collect();
    let find = |preds: &[&str]| -> Option<usize> {
        norm.iter().position(|h| preds.iter().any(|p| h.contains(p)))
    };
    let date = find(&["date", "dtposted", "operation"])?;
    let label = find(&[
        "libelle",
        "libell",
        "label",
        "memo",
        "description",
        "intitule",
        "detail",
        "name",
    ]);
    let debit = find(&["debit", "sortie", "withdrawal"]);
    let credit = find(&["credit", "entree", "deposit"]);
    let amount = find(&["montant", "amount", "trnamt", "somme", "valeur"]);
    let direction = find(&["sens", "direction", "type", "flux"]);
    // « solde » / balance — pas « solde initial » seul si autre colonne solde ; simple contains ok.
    let solde = find(&["solde", "balance", "balamt", "closing"]);
    if amount.is_none() && debit.is_none() && credit.is_none() {
        return None;
    }
    Some(CsvCols {
        date,
        label,
        amount,
        debit,
        credit,
        direction,
        solde,
    })
}

fn normalize_csv_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() >= 10 && s.as_bytes().get(4) == Some(&b'-') {
        return Some(s[..10].to_string());
    }
    // JJ/MM/AAAA ou JJ-MM-AAAA
    let parts: Vec<&str> = s
        .split(|c| c == '/' || c == '-' || c == '.')
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() >= 3 {
        let d = parts[0];
        let m = parts[1];
        let y = parts[2];
        if y.len() == 4 && d.len() <= 2 && m.len() <= 2 {
            return Some(format!(
                "{y}-{:02}-{:02}",
                m.parse::<u32>().ok()?,
                d.parse::<u32>().ok()?
            ));
        }
        if d.len() == 4 && m.len() <= 2 && y.len() <= 2 {
            // AAAA-MM-JJ already-ish
            return Some(format!(
                "{d}-{:02}-{:02}",
                m.parse::<u32>().ok()?,
                y.parse::<u32>().ok()?
            ));
        }
    }
    None
}

fn parse_signed_amount_to_cents(raw: &str) -> Option<i64> {
    let cleaned: String = raw
        .chars()
        .filter(|c| {
            c.is_ascii_digit() || *c == ',' || *c == '.' || *c == '-' || *c == '+' || *c == ' '
        })
        .collect::<String>()
        .replace(' ', "");
    if cleaned.is_empty() || cleaned == "-" || cleaned == "+" || cleaned == "." || cleaned == "," {
        return None;
    }
    let neg = cleaned.starts_with('-');
    let cleaned = cleaned.trim_start_matches(['-', '+']);
    // 1.234,56 ou 1234,56 ou 1234.56
    let normalized = if cleaned.contains(',') && cleaned.contains('.') {
        // millier . et décimale ,
        cleaned.replace('.', "").replace(',', ".")
    } else if cleaned.contains(',') {
        cleaned.replace(',', ".")
    } else {
        cleaned.to_string()
    };
    let parts: Vec<&str> = normalized.split('.').collect();
    let (euros, cents_part) = match parts.as_slice() {
        [e] => (*e, "00"),
        [e, c] => (*e, *c),
        _ => return None,
    };
    let euros: i64 = euros.parse().ok()?;
    let cents_digits: String = cents_part.chars().filter(|c| c.is_ascii_digit()).collect();
    let cents: i64 = match cents_digits.len() {
        0 => 0,
        1 => cents_digits.parse::<i64>().ok()? * 10,
        _ => cents_digits[..2].parse().ok()?,
    };
    let abs = euros.saturating_mul(100).saturating_add(cents);
    Some(if neg { -abs } else { abs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn parse_ofx_multi_stmttrn() {
        let ofx = r#"OFXHEADER:100
DATA:OFXSGML
<OFX>
<BANKMSGSRSV1>
<STMTTRNRS>
<STMTRS>
<CURDEF>EUR
<BANKACCTFROM>
<ACCTID>FR761234
</BANKACCTFROM>
<BANKTRANLIST>
<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260415120000
<TRNAMT>1200.00
<FITID>A1
<NAME>Client Gamma
<MEMO>Facture F2026-0012
</STMTTRN>
<STMTTRN>
<TRNTYPE>DEBIT
<DTPOSTED>20260416120000
<TRNAMT>-45.50
<FITID>A2
<NAME>URSSAF
</STMTTRN>
<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260420120000
<TRNAMT>89.99
<FITID>A3
<NAME>Autre client
</STMTTRN>
</BANKTRANLIST>
</STMTRS>
</STMTTRNRS>
</BANKMSGSRSV1>
</OFX>"#;
        let parsed = parse_ofx(ofx).unwrap();
        assert_eq!(parsed.format, "ofx");
        assert_eq!(parsed.movements.len(), 3);
        assert_eq!(parsed.movements[0].amount_cents, 120_000);
        assert_eq!(parsed.movements[0].direction, "credit");
        assert_eq!(parsed.movements[0].date.as_deref(), Some("2026-04-15"));
        assert_eq!(parsed.movements[1].amount_cents, 4_550);
        assert_eq!(parsed.movements[1].direction, "debit");
        assert_eq!(parsed.movements[2].amount_cents, 8_999);
        assert_eq!(parsed.account_id.as_deref(), Some("FR761234"));
        assert!(parsed.closing_balance_cents.is_none());
    }

    #[test]
    fn parse_ofx_with_ledgerbal_closing() {
        let ofx = r#"OFXHEADER:100
<OFX>
<BANKMSGSRSV1>
<STMTTRNRS>
<STMTRS>
<CURDEF>EUR
<BANKACCTFROM>
<ACCTID>FR761234
</BANKACCTFROM>
<BANKTRANLIST>
<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260415120000
<TRNAMT>100.00
<FITID>A1
<NAME>In
</STMTTRN>
</BANKTRANLIST>
<LEDGERBAL>
<BALAMT>1500.50
<DTASOF>20260430120000
</LEDGERBAL>
</STMTRS>
</STMTTRNRS>
</BANKMSGSRSV1>
</OFX>"#;
        let parsed = parse_ofx(ofx).unwrap();
        assert_eq!(parsed.closing_balance_cents, Some(150_050));
        assert_eq!(
            parsed.closing_balance_date.as_deref(),
            Some("2026-04-30")
        );
        let mut payload = json!({});
        enrich_extraction_with_movements(&mut payload, &parsed);
        assert_eq!(payload["bankClosingBalanceCents"], 150_050);
        assert_eq!(payload["bankClosingBalanceDate"], "2026-04-30");
    }

    #[test]
    fn parse_csv_debit_credit_columns() {
        let csv = "Date;Libellé;Débit;Crédit\n\
15/04/2026;Virement Client Gamma;;1200,00\n\
16/04/2026;Prélèvement URSSAF;45,50;\n\
20/04/2026;CB divers;12,00;\n";
        let parsed = parse_csv(csv).unwrap();
        assert_eq!(parsed.movements.len(), 3);
        assert_eq!(parsed.movements[0].direction, "credit");
        assert_eq!(parsed.movements[0].amount_cents, 120_000);
        assert_eq!(parsed.movements[0].date.as_deref(), Some("2026-04-15"));
        assert_eq!(parsed.movements[1].direction, "debit");
        assert_eq!(parsed.movements[1].amount_cents, 4_550);
    }

    #[test]
    fn parse_csv_solde_column_as_closing() {
        let csv = "Date;Libellé;Débit;Crédit;Solde\n\
15/04/2026;Virement;;1200,00;2500,00\n\
16/04/2026;URSSAF;45,50;;2454,50\n";
        let parsed = parse_csv(csv).unwrap();
        assert_eq!(parsed.movements.len(), 2);
        assert_eq!(parsed.closing_balance_cents, Some(245_450));
        assert_eq!(
            parsed.closing_balance_date.as_deref(),
            Some("2026-04-16")
        );
    }

    #[test]
    fn parse_csv_signed_amount() {
        let csv = "date,description,amount\n\
2026-04-15,In,1200.00\n\
2026-04-16,Out,-45.50\n";
        let parsed = parse_csv(csv).unwrap();
        assert_eq!(parsed.movements.len(), 2);
        assert_eq!(parsed.movements[0].direction, "credit");
        assert_eq!(parsed.movements[1].direction, "debit");
    }

    #[test]
    fn enrich_payload_sets_movements() {
        let parsed = parse_ofx(
            r#"<STMTTRN>
<TRNTYPE>CREDIT
<DTPOSTED>20260415120000
<TRNAMT>10.00
<FITID>Z
<NAME>X
</STMTTRN>"#,
        )
        .unwrap();
        let mut payload = json!({"rawTextPreview": "x"});
        enrich_extraction_with_movements(&mut payload, &parsed);
        assert_eq!(payload["docType"], "bank_statement");
        assert_eq!(payload["bankMovementsCount"], 1);
        assert_eq!(payload["htCents"], 1000);
        assert_eq!(payload["bankDirection"], "credit");
    }

    #[test]
    fn parse_file_ofx_roundtrip() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(
            f,
            "<STMTTRN>\n<TRNTYPE>CREDIT\n<DTPOSTED>20260101120000\n<TRNAMT>1.00\n<FITID>1\n</STMTTRN>"
        )
        .unwrap();
        let path = f.path().with_extension("ofx");
        std::fs::copy(f.path(), &path).unwrap();
        let parsed = parse_bank_statement_file(&path).unwrap();
        assert_eq!(parsed.movements.len(), 1);
        let _ = std::fs::remove_file(&path);
    }
}
