//! Image and PDF tools: the Mac's own `sips` and Automator `join` on macOS,
//! ImageMagick, `pdftoppm` and `qpdf` elsewhere (the Linux container).

use std::path::Path;
use std::process::Command;

/// What to do to an image while converting it. The output format comes from
/// the output file's extension.
#[derive(Default)]
pub(crate) struct Edit {
    /// Longest side at most this many pixels, keeping the shape.
    pub(crate) max: Option<u32>,
    /// Exactly this width and height, shape ignored (thumbnails to compare).
    pub(crate) exact: Option<u32>,
    /// Turn clockwise by this many degrees.
    pub(crate) rotate: u32,
    /// Tag the file with this resolution, so it prints at its real size.
    pub(crate) dpi: Option<u32>,
    /// JPEG quality, 1 to 100.
    pub(crate) quality: Option<u32>,
}

const MAC: bool = cfg!(target_os = "macos");

/// The format name for an output path's extension: `jpeg`, `png`, `tiff`, `heic` or `bmp`.
pub(crate) fn format_of(to: &Path) -> String {
    match to.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "jpeg".into(),
        "tif" | "tiff" => "tiff".into(),
        other => other.into(),
    }
}

/// The command that makes `to` from `from`, for this platform.
pub(crate) fn convert_command(from: &Path, to: &Path, edit: &Edit, mac: bool) -> Command {
    let format = format_of(to);
    if mac {
        let mut cmd = Command::new("sips");
        cmd.args(["-s", "format", &format]);
        if let Some(px) = edit.exact {
            cmd.args(["-z", &px.to_string(), &px.to_string()]);
        }
        if let Some(px) = edit.max {
            cmd.args(["-Z", &px.to_string()]);
        }
        if edit.rotate != 0 {
            cmd.args(["-r", &edit.rotate.to_string()]);
        }
        if let Some(d) = edit.dpi {
            cmd.args(["-s", "dpiWidth", &d.to_string(), "-s", "dpiHeight", &d.to_string()]);
        }
        if let Some(q) = edit.quality {
            cmd.args(["-s", "formatOptions", &q.to_string()]);
        }
        cmd.arg(from).arg("--out").arg(to);
        return cmd;
    }
    let mut cmd = Command::new("magick");
    // `[0]`: the first page or frame only, as sips reads it.
    cmd.arg(format!("{}[0]", from.display())).arg("-auto-orient");
    if let Some(px) = edit.exact {
        cmd.args(["-resize", &format!("{px}x{px}!")]);
    }
    if let Some(px) = edit.max {
        cmd.args(["-resize", &format!("{px}x{px}>")]);
    }
    if edit.rotate != 0 {
        cmd.args(["-rotate", &edit.rotate.to_string()]);
    }
    if let Some(d) = edit.dpi {
        cmd.args(["-units", "PixelsPerInch", "-density", &d.to_string()]);
    }
    if let Some(q) = edit.quality {
        cmd.args(["-quality", &q.to_string()]);
    }
    // BMP3 keeps the plain header bmp_pixels() reads; others take the extension's format.
    let prefix = if format == "bmp" { "BMP3" } else { format.as_str() };
    cmd.arg(format!("{prefix}:{}", to.display()));
    cmd
}

/// Converts `from` into `to` (format from its extension). True when `to` was made.
pub(crate) fn convert(from: &Path, to: &Path, edit: &Edit) -> bool {
    // ImageMagick's PDF reading needs Ghostscript and is often switched off by
    // policy; pdftoppm renders the first page instead, then ImageMagick finishes.
    let pdf = !MAC && std::fs::read(from).is_ok_and(|b| b.starts_with(b"%PDF"));
    let rendered = from.with_extension("page1.png");
    let from = if pdf {
        let prefix = rendered.with_extension("");
        let ok = Command::new("pdftoppm").args(["-png", "-r", "300", "-f", "1", "-l", "1", "-singlefile"]).arg(from).arg(&prefix).output().is_ok_and(|o| o.status.success());
        if !ok {
            return false;
        }
        rendered.as_path()
    } else {
        from
    };
    convert_command(from, to, edit, MAC).output().is_ok_and(|o| o.status.success()) && to.exists()
}

/// Joins PDFs into `out`, in order. True when `out` was made.
pub(crate) fn join_pdfs(parts: &[std::path::PathBuf], out: &Path) -> bool {
    let mut cmd = if MAC {
        let mut c = Command::new("/System/Library/Automator/Combine PDF Pages.action/Contents/MacOS/join");
        c.arg("-o").arg(out).args(parts);
        c
    } else {
        let mut c = Command::new("qpdf");
        c.arg("--empty").arg("--pages").args(parts).arg("--").arg(out);
        c
    };
    cmd.output().is_ok_and(|o| o.status.success()) && out.exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(cmd: &Command) -> Vec<String> {
        std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn same_edit_as_sips_on_a_mac() {
        let edit = Edit { max: Some(1400), quality: Some(70), ..Edit::default() };
        let cmd = convert_command(Path::new("a.pgm"), Path::new("b.jpg"), &edit, true);
        assert_eq!(args(&cmd), ["sips", "-s", "format", "jpeg", "-Z", "1400", "-s", "formatOptions", "70", "a.pgm", "--out", "b.jpg"]);
    }

    #[test]
    fn imagemagick_elsewhere_with_the_same_meaning() {
        let edit = Edit { rotate: 90, dpi: Some(300), ..Edit::default() };
        let cmd = convert_command(Path::new("a.pgm"), Path::new("b.png"), &edit, false);
        assert_eq!(args(&cmd), ["magick", "a.pgm[0]", "-auto-orient", "-rotate", "90", "-units", "PixelsPerInch", "-density", "300", "png:b.png"]);
        let thumb = convert_command(Path::new("a.pgm"), Path::new("a.thumb.bmp"), &Edit { exact: Some(128), ..Edit::default() }, false);
        assert_eq!(args(&thumb)[3..], ["-resize", "128x128!", "BMP3:a.thumb.bmp"]);
    }

    #[test]
    fn formats_come_from_the_extension() {
        assert_eq!(format_of(Path::new("x.JPG")), "jpeg");
        assert_eq!(format_of(Path::new("x.tif")), "tiff");
        assert_eq!(format_of(Path::new("x.heic")), "heic");
    }
}
