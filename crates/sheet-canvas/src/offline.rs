//! A dashboard as one HTML file. `pnpm canvas` builds the page (`canvas/offline`), with the
//! calculation in it, and this puts in the cells and a picture for where no scripts run.

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use canvas_engine::ToolError;
use canvas_engine::render::Fonts;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::json;
use sheet_kit::Theme;
use sheet_live::Session;
use sheet_live::board;
use sheet_live::draw::Options;
use sheet_live::offline::{Offline, offline};
use sheet_live::scene;

use crate::tools::{refused, width};

/// The page without a dashboard, in the folder of the canvas page.
pub const PAGE: &str = "offline.html";

/// How wide and high the picture of the dashboard can be. Nothing is cut off.
const PICTURE: (f64, f64) = (1480.0, 1e6);

/// An open workbook's dashboard, taken at one moment.
pub struct Taken {
    pub offline: Offline,
    /// The sheet's id and name.
    pub sheet: String,
    pub name: String,
    /// What the dashboard calls itself.
    title: String,
    pub version: String,
    /// The workbook's name.
    book: String,
    /// In milliseconds since 1970.
    at: u64,
    picture: String,
}

pub fn take(session: &Session, id: &str, path: &str, fonts: &Fonts) -> Result<Taken, ToolError> {
    let offline = offline(session, id).map_err(refused)?;
    let family = session.kit().font.family.clone();
    let measure = |text: &str, bold: bool, size: f64| width(fonts, &family, text, bold, size);
    let (most_width, most_height) = PICTURE;
    let options = Options { theme: Theme::Light, most_width, most_height, measure: &measure };
    let own = session.files().book.get("name").and_then(|name| name.as_str());
    let own = own.filter(|name| !name.trim().is_empty());
    let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".sheet");
    let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok(Taken {
        picture: scene::scene(session, id, None, &options).map_err(refused)?.svg,
        offline,
        sheet: id.to_string(),
        name: session.sheet_name(id).to_string(),
        title: board::board(session, id, &Default::default()).map_err(refused)?.title,
        version: session.version(),
        book: own.unwrap_or(stem).to_string(),
        at: at.as_millis() as u64,
    })
}

impl Taken {
    /// The page with this dashboard in it.
    pub fn page(&self, empty: &str) -> Result<String, ToolError> {
        let saved = json!({
            "book": self.book,
            "sheet": self.sheet,
            "at": self.at,
            "timezone": self.offline.timezone,
            "kit": self.offline.kit,
            "document": STANDARD.encode(&self.offline.document),
        });
        let mut packed = GzEncoder::new(Vec::new(), Compression::best());
        let packed = packed.write_all(saved.to_string().as_bytes()).and_then(|()| packed.finish());
        let packed = packed.map_err(|why| ToolError::new(why.to_string()))?;
        let title = escaped(&match self.title == self.book {
            true => self.book.clone(),
            false => format!("{} - {}", self.title, self.book),
        });
        let mut page = empty.to_string();
        for (place, what) in [
            ("<title>Dashboard</title>", format!("<title>{title}</title>")),
            ("id=\"saved\">", format!("id=\"saved\">{}", STANDARD.encode(packed))),
            (
                "<!--picture-->",
                format!(
                    "<figure class=\"so-picture\" role=\"img\" aria-label=\"{title}\">{}</figure>",
                    self.picture
                ),
            ),
        ] {
            if page.matches(place).count() != 1 {
                return Err(ToolError::new(
                    "The page for a dashboard file does not fit this build.",
                ));
            }
            page = page.replace(place, &what);
        }
        Ok(page)
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
