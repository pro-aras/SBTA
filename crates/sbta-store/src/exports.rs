// SBTA V2 — Exact Integer Money Formatting, UTF-8 BOM RFC-4180 CSV & Pure-Rust Native PDF-1.4 Writers.

use crate::reconcile::BalanceFlowRecord;
use crate::zakat::ZakatReport;
use crate::MonthlyStatementRow;

/// Formats integer micro-units (`1 USD = 1_000_000`) to exact CSV decimal (`-123.45`) with zero f64 drift.
pub fn format_micro_csv(micro: i64) -> String {
    let neg = micro < 0;
    let abs = (micro as i128).abs();
    let rounded_cents = (abs + 5_000) / 10_000;
    let dollars = rounded_cents / 100;
    let cents = rounded_cents % 100;
    if neg && rounded_cents > 0 {
        format!("-{dollars}.{cents:02}")
    } else {
        format!("{dollars}.{cents:02}")
    }
}

/// Formats integer micro-units to display USD (`$10,482.60` or `-$250.00`).
pub fn format_micro_usd(micro: i64) -> String {
    let neg = micro < 0;
    let abs = (micro as i128).abs();
    let rounded_cents = (abs + 5_000) / 10_000;
    let dollars = rounded_cents / 100;
    let cents = rounded_cents % 100;
    let d_str = dollars.to_string();
    let mut with_commas = String::with_capacity(d_str.len() + d_str.len() / 3);
    for (i, ch) in d_str.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }
    let d_fmt: String = with_commas.chars().rev().collect();
    if neg && rounded_cents > 0 {
        format!("-${d_fmt}.{cents:02}")
    } else {
        format!("${d_fmt}.{cents:02}")
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn format_iso_utc_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    format!(
        "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn csv_escape(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') || field.contains('\r') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Renders UTF-8 BOM RFC-4180 monthly statement CSV from integer micro-units.
pub fn render_monthly_statement_csv(
    stmt: &MonthlyStatementRow,
    flows: &[BalanceFlowRecord],
) -> Vec<u8> {
    let mut out = String::with_capacity(1024);
    out.push('\u{FEFF}');
    out.push_str("Month UTC,Era,Opening USD,Added USD,Outflow USD,Gross Profit USD,Fees USD,Net Trading Profit USD,Closing USD,Drift USD,Trades\r\n");
    out.push_str(&format!(
        "{},{},{},{},{},{},{},{},{},{},{}\r\n",
        csv_escape(&stmt.month_utc),
        csv_escape(&stmt.era),
        format_micro_csv(stmt.open_micro),
        format_micro_csv(stmt.added_micro),
        format_micro_csv(stmt.outflow_micro),
        format_micro_csv(stmt.gross_pnl_micro),
        format_micro_csv(stmt.fees_micro),
        format_micro_csv(stmt.net_pnl_micro),
        format_micro_csv(stmt.close_micro),
        format_micro_csv(stmt.drift_micro),
        stmt.trades_count
    ));
    if !flows.is_empty() {
        out.push_str("\r\nFlow ID,Timestamp UTC,Delta USD,Tier,Status,Classification,Note\r\n");
        for f in flows {
            out.push_str(&format!(
                "{},{},{},{},{},{},{}\r\n",
                csv_escape(&f.flow_id),
                format_iso_utc_ms(f.ts_ms),
                format_micro_csv(f.delta_micro),
                f.tier,
                csv_escape(f.status.as_str()),
                csv_escape(f.classification.as_str()),
                csv_escape(&f.note)
            ));
        }
    }
    out.into_bytes()
}

/// Renders UTF-8 BOM RFC-4180 Zakat CSV record.
pub fn render_zakat_csv(rep: &ZakatReport) -> Vec<u8> {
    let mut out = String::with_capacity(512);
    out.push('\u{FEFF}');
    out.push_str("Cycle,Venue,Nisab Standard,Nisab USD,Basis,Rate,Zakatable USD,Purification USD,Cushion USD,Lunar Days,Estimated Due USD\r\n");
    let venue_lbl = match rep.venue {
        crate::zakat::VenueMode::Live => "Live",
        crate::zakat::VenueMode::Testnet => "Testnet",
    };
    out.push_str(&format!(
        "{},{},{},{},{},{},{},{},{},{}/{},{}\r\n",
        csv_escape(&rep.cycle_label),
        venue_lbl,
        csv_escape(rep.nisab_standard.label()),
        format_micro_csv(rep.nisab_usd_micro),
        match rep.basis {
            crate::zakat::ZakatBasis::Lunar => "Lunar",
            crate::zakat::ZakatBasis::Solar => "Solar",
        },
        csv_escape(&rep.rate_label),
        format_micro_csv(rep.zakatable_assets_micro),
        format_micro_csv(rep.purification_due_micro),
        format_micro_csv(rep.cushion_micro),
        rep.elapsed_lunar_days,
        crate::zakat::LUNAR_YEAR_DAYS,
        format_micro_csv(rep.estimated_due_micro),
    ));
    out.into_bytes()
}

fn pdf_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() && (c as u8) >= 32 => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}

/// Pure-Rust `%PDF-1.4` single-page tabular report writer with valid `xref` table.
fn build_pdf_document(title: &str, lines: &[(String, bool)]) -> Vec<u8> {
    let mut stream = String::with_capacity(4096);
    // Header band
    stream.push_str("0.07 0.08 0.11 rg 36 742 540 52 re f\n");
    stream.push_str("0.96 0.97 0.98 rg BT /F2 17 Tf 52 764 Td (SBTA) Tj ET\n");
    stream.push_str(&format!(
        "0.72 0.75 0.82 rg BT /F1 11 Tf 112 765 Td ({}) Tj ET\n",
        pdf_escape(title)
    ));
    let mut y = 716_i32;
    for (text, bold) in lines {
        if y < 52 {
            break;
        }
        let font = if *bold { "/F2" } else { "/F1" };
        let size = if *bold { 11 } else { 9 };
        let color = if *bold { "0.08 0.09 0.13 rg" } else { "0.22 0.25 0.32 rg" };
        stream.push_str(&format!(
            "{color} BT {font} {size} Tf 48 {y} Td ({}) Tj ET\n",
            pdf_escape(text)
        ));
        y -= if *bold { 18 } else { 14 };
    }
    stream.push_str("0.55 0.58 0.65 rg 48 40 516 0.5 re f\n");
    stream.push_str("BT /F1 8 Tf 48 28 Td (Generated by SBTA. All monetary amounts computed from exact integer ledger units in UTC.) Tj ET\n");

    let stream_bytes = stream.as_bytes();
    let mut pdf = Vec::with_capacity(stream_bytes.len() + 1024);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = vec![0];
    let mut push_obj = |id: usize, body: &[u8]| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };

    push_obj(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    push_obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>",
    );
    push_obj(4, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    push_obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>");

    let mut content_obj = Vec::with_capacity(stream_bytes.len() + 64);
    content_obj.extend_from_slice(format!("<< /Length {} >>\nstream\n", stream_bytes.len()).as_bytes());
    content_obj.extend_from_slice(stream_bytes);
    content_obj.extend_from_slice(b"endstream");
    push_obj(6, &content_obj);

    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", offsets.len()).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );
    pdf
}

pub fn render_monthly_statement_pdf(
    stmt: &MonthlyStatementRow,
    flows: &[BalanceFlowRecord],
) -> Vec<u8> {
    let mut lines = vec![
        (format!("Monthly Statement  |  {} (UTC)", stmt.month_utc), true),
        (format!("Account Mode: {}", stmt.era), false),
        (String::new(), false),
        ("Capital and Profit Bridge".to_string(), true),
        (format!("Opening Balance:          {}", format_micro_usd(stmt.open_micro)), false),
        (format!("Capital Added:            {}", format_micro_usd(stmt.added_micro)), false),
        (format!("Capital Outflows:         {}", format_micro_usd(stmt.outflow_micro)), false),
        (format!("Gross Trading Profit:     {}", format_micro_usd(stmt.gross_pnl_micro)), false),
        (format!("Exchange Fees:            {}", format_micro_usd(stmt.fees_micro)), false),
        (format!("Net Trading Profit:       {}", format_micro_usd(stmt.net_pnl_micro)), false),
        (format!("Closing Balance:          {}", format_micro_usd(stmt.close_micro)), false),
        (format!("Reconciliation Drift:     {}", format_micro_usd(stmt.drift_micro)), false),
        (format!("Closed Trades:            {}", stmt.trades_count), false),
        (String::new(), false),
        ("Verified Balance Changes".to_string(), true),
    ];
    if flows.is_empty() {
        lines.push(("No external capital changes recorded in this period.".to_string(), false));
    } else {
        for f in flows.iter().take(18) {
            lines.push((
                format!(
                    "{}  |  {}  |  {}  |  {}",
                    format_iso_utc_ms(f.ts_ms),
                    format_micro_usd(f.delta_micro),
                    f.status.as_str(),
                    f.note
                ),
                false,
            ));
        }
    }
    build_pdf_document("Monthly Statement", &lines)
}

pub fn render_zakat_pdf(rep: &ZakatReport) -> Vec<u8> {
    let venue_lbl = match rep.venue {
        crate::zakat::VenueMode::Live => "Live",
        crate::zakat::VenueMode::Testnet => "Testnet Practice Preview",
    };
    let lines = vec![
        (format!("Zakat Calculation Record  |  {}", rep.cycle_label), true),
        (format!("Account Mode:             {venue_lbl}"), false),
        (format!("Status:                   {}", rep.venue_badge), false),
        (String::new(), false),
        ("Nisab and Hawl Summary".to_string(), true),
        (format!("Nisab Standard:           {}", rep.nisab_standard.label()), false),
        (format!("Nisab Threshold:          {}", format_micro_usd(rep.nisab_usd_micro)), false),
        (format!("Zakatable Assets:         {}", format_micro_usd(rep.zakatable_assets_micro)), false),
        (format!("Purification Reserved:    {}", format_micro_usd(rep.purification_due_micro)), false),
        (format!("Margin vs Threshold:      {}", format_micro_usd(rep.cushion_micro)), false),
        (format!("Calculation Basis:        {}", rep.rate_label), false),
        (format!("Hawl Progress:            Day {} of {}", rep.elapsed_lunar_days, crate::zakat::LUNAR_YEAR_DAYS), false),
        (format!("Estimated Zakat Due:      {}", format_micro_usd(rep.estimated_due_micro)), true),
        (String::new(), false),
        (rep.venue_note.clone(), false),
    ];
    build_pdf_document("Zakat Record", &lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zakat::{compute_zakat_report, NisabStandard, VenueMode, ZakatBasis, GOLD_85G_DEFAULT_MICRO, SILVER_595G_DEFAULT_MICRO};

    #[test]
    fn exact_micro_formatting_and_csv_pdf_headers() {
        assert_eq!(format_micro_usd(10_482_600_000), "$10,482.60");
        assert_eq!(format_micro_usd(-250_000_000), "-$250.00");
        assert_eq!(format_micro_csv(-250_000_000), "-250.00");
        assert_eq!(format_micro_csv(0), "0.00");

        let stmt = MonthlyStatementRow {
            era: "live".to_string(),
            month_utc: "2026-12".to_string(),
            open_micro: 10_000_000_000,
            added_micro: 500_000_000,
            outflow_micro: -120_000_000,
            gross_pnl_micro: 142_600_000,
            fees_micro: -40_000_000,
            net_pnl_micro: 102_600_000,
            close_micro: 10_482_600_000,
            drift_micro: 0,
            trades_count: 19,
        };
        let csv = render_monthly_statement_csv(&stmt, &[]);
        assert!(csv.starts_with(b"\xEF\xBB\xBF"));
        let csv_str = String::from_utf8(csv).expect("utf8");
        assert!(csv_str.contains("10482.60"));

        let pdf = render_monthly_statement_pdf(&stmt, &[]);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert!(pdf.windows(4).any(|w| w == b"xref"));

        let zrep = compute_zakat_report(
            VenueMode::Live,
            "1448 AH",
            NisabStandard::Silver595g,
            ZakatBasis::Lunar,
            10_482_600_000,
            0,
            284,
            SILVER_595G_DEFAULT_MICRO,
            GOLD_85G_DEFAULT_MICRO,
        );
        let zpdf = render_zakat_pdf(&zrep);
        assert!(zpdf.starts_with(b"%PDF-1.4"));
        assert!(zpdf.ends_with(b"%%EOF\n"));
    }
}
