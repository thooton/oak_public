//! Pure-Rust PDF text extraction shared by `READ` (`oak-agent`) and `FETCH`
//! (`oak-browser`).

use std::fmt::Write as _;
use std::path::Path;

pub fn is_pdf_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

pub fn is_pdf_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

/// Extracts text per page from a PDF in memory. Catches internal panics from
/// malformed PDFs so a broken document never crashes Oak.
pub fn extract_pages(bytes: &[u8]) -> Result<Vec<String>, String> {
    let owned = bytes.to_vec();
    let res = std::panic::catch_unwind(move || {
        match pdf_extract::extract_text_from_mem_by_pages(&owned) {
            Ok(pages) if !pages.is_empty() => Ok(pages),
            Ok(_) => pdf_extract::extract_text_from_mem(&owned).map(|t| vec![t]),
            Err(e) => pdf_extract::extract_text_from_mem(&owned).map(|t| vec![t]).map_err(|_| e),
        }
    });
    match res {
        Ok(Ok(pages)) => Ok(pages.into_iter().map(|p| tidy(&p)).collect()),
        Ok(Err(e)) => Err(format!("Couldn't extract PDF text: {e}")),
        Err(_) => Err("Couldn't extract PDF text (malformed PDF).".into()),
    }
}

/// Joins all pages of a PDF as readable text (for `FETCH`).
pub fn extract_all_text(bytes: &[u8]) -> Result<String, String> {
    let pages = extract_pages(bytes)?;
    let total = pages.len();
    let mut out = String::new();
    for (i, page) in pages.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n");
        }
        let _ = writeln!(out, "--- Page {} of {total} ---", i + 1);
        if page.is_empty() {
            out.push_str("(no extractable text on this page)");
        } else {
            out.push_str(page);
        }
    }
    Ok(out)
}

/// Formats 1-based page range `[offset .. offset + limit)` bounded by
/// `max_bytes` (for `READ`).
pub fn format_pages(pages: &[String], offset: usize, limit: usize, max_bytes: usize) -> Result<String, String> {
    let total = pages.len();
    if total == 0 {
        return Ok("(empty PDF: 0 pages)".into());
    }
    let start = offset.max(1);
    if start > total {
        return Err(format!("Offset {start} is past the end of the PDF, which has {total} page{}.", crate::plural(total)));
    }
    let end = (start - 1 + limit.max(1)).min(total);
    let mut out = String::new();
    let mut shown_end = start - 1;
    let mut non_empty = false;
    for idx in (start - 1)..end {
        let page_num = idx + 1;
        let body = &pages[idx];
        if !body.is_empty() {
            non_empty = true;
        }
        let header = format!("--- Page {page_num} of {total} ---\n");
        let chunk = if body.is_empty() { "(no extractable text on this page)" } else { body.as_str() };
        let sep = if out.is_empty() { "" } else { "\n\n" };
        if !out.is_empty() && out.len() + sep.len() + header.len() + chunk.len() > max_bytes {
            break;
        }
        out.push_str(sep);
        out.push_str(&header);
        if out.len() + chunk.len() > max_bytes {
            let room = max_bytes.saturating_sub(out.len());
            out.push_str(&chunk[..chunk.floor_char_boundary(room)]);
            out.push_str("\n[page truncated]");
            shown_end = page_num;
            break;
        }
        out.push_str(chunk);
        shown_end = page_num;
    }
    if !non_empty {
        out.push_str("\n\n[Note: no text layer was found; this PDF may consist of scanned images.]");
    }
    if shown_end < total {
        let _ = write!(out, "\n\n[{} more page{}; use offset={} to continue]", total - shown_end, crate::plural(total - shown_end), shown_end + 1);
    }
    Ok(out)
}

fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank = 0usize;
    for line in s.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            blank += 1;
            if blank <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank = 0;
            out.push_str(trimmed);
            out.push('\n');
        }
    }
    out.trim().to_string()
}
