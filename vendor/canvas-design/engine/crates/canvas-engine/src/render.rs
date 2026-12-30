//! SVG to PNG with resvg, on fonts the module loads (never the machine's own fonts, so a picture
//! looks the same everywhere).

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use resvg::{tiny_skia, usvg};

/// The fonts used to render text in SVG.
#[derive(Clone, Default)]
pub struct Fonts {
    db: Arc<usvg::fontdb::Database>,
}

impl Fonts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load one font file (TTF, OTF or a collection). WOFF2 is not read by resvg.
    pub fn load_data(&mut self, data: Vec<u8>) {
        Arc::make_mut(&mut self.db).load_font_data(data);
    }

    /// Load every font file in a folder, recursively.
    pub fn load_dir(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                self.load_dir(&path);
                continue;
            }
            let ext =
                path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            if matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc")
                && let Ok(data) = std::fs::read(&path)
            {
                self.load_data(data);
            }
        }
    }

    /// Family names loaded, sorted and without repeats.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> =
            self.db.faces().flat_map(|f| f.families.iter().map(|(n, _)| n.clone())).collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn database(&self) -> &Arc<usvg::fontdb::Database> {
        &self.db
    }

    /// Set the family used when a text element names none or names one that is not loaded.
    pub fn set_fallback(&mut self, family: &str) {
        let db = Arc::make_mut(&mut self.db);
        db.set_sans_serif_family(family);
        db.set_serif_family(family);
    }
}

/// Render an SVG document to PNG. `scale` multiplies the SVG's own size (2.0 for a sharp picture).
pub fn svg_to_png(svg: &str, fonts: &Fonts, scale: f32) -> anyhow::Result<Vec<u8>> {
    let options = usvg::Options { fontdb: fonts.db.clone(), ..usvg::Options::default() };
    let tree = usvg::Tree::from_str(svg, &options).context("the SVG could not be read")?;
    let size = tree.size().to_int_size().scale_by(scale).context("the picture size is zero")?;
    let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height())
        .context("the picture is too large to render")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap.encode_png().context("the picture could not be encoded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_shapes_at_scale() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#336"/></svg>"##;
        let png = svg_to_png(svg, &Fonts::new(), 2.0).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        // Width is stored big-endian at byte 16 of the IHDR chunk.
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        assert_eq!(width, 80);
    }

    #[test]
    fn rejects_bad_svg() {
        assert!(svg_to_png("<nope", &Fonts::new(), 1.0).is_err());
    }
}
