//! PDFs are read in a process of their own, so a bad one cannot take the
//! service down.
//!
//! The files do not end in .pdf on purpose: an installed HearthDrive that
//! looks after the temporary folder would read them too.

use nexus_api::documents::read_pdf_with;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn pdf(dir: &Path, name: &str, objects: &[String]) -> PathBuf {
    let mut out = String::from("%PDF-1.4\n");
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, o) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("{xref}trailer << /Root 1 0 R /Size {} >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    let path = dir.join(name);
    std::fs::write(&path, out).unwrap();
    path
}

fn page(resources: &str, content: &str, other: &str) -> Vec<String> {
    vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 4 0 R /Resources << {resources} >> >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        other.into(),
    ]
}

#[test]
fn bad_pdfs_only_fail_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let read = |path: &Path, timeout| read_pdf_with(Path::new(env!("CARGO_BIN_EXE_nexus-service")), path, timeout);
    let minute = Duration::from_secs(60);

    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";
    let good = pdf(dir.path(), "good ü.bin", &page("/Font << /F 5 0 R >>", "BT /F 12 Tf 9 9 Td (Hello zebra) Tj ET", font));
    assert!(read(&good, minute).unwrap().contains("Hello zebra"));

    // Each of these overflows the reader's stack, or did.
    let deep = |open: &str, close: &str| format!("{}{}", open.repeat(200_000), close.repeat(200_000));
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /X 5 0 R >> >> /Length 5 >>\nstream\n/X Do\nendstream";
    for (name, objects) in [
        ("arrays.bin", page("", "", &deep("[", "]"))),
        ("dictionaries.bin", page("", "", &deep("<</A ", ">>"))),
        ("form that draws itself.bin", page("/XObject << /X 5 0 R >>", "/X Do", form)),
    ] {
        // What comes back does not matter, only that something does.
        let _ = read(&pdf(dir.path(), name, &objects), minute);
    }

    assert_eq!(read(&good, Duration::ZERO).unwrap_err(), "Reading the PDF took too long");
    assert!(read(&dir.path().join("missing.bin"), minute).is_err());
}
