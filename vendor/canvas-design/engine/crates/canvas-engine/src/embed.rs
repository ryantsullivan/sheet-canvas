//! The embed contract: how one canvas shows a live block of another kind of file.
//!
//! Each plugin owns one kind of file, but a file can hold a block from another kind: a sheet's
//! range or chart in a doc or a deck, a design artboard or a motion clip on a slide. The host
//! stores only an [`EmbedRef`] (which kind, which file, which view of it). To draw the block, the
//! host asks the engine, and the engine asks the module that owns that kind ([`Engine::embed`]).
//! The owning module answers with an [`EmbedView`]: a self-contained SVG at the frame's size, plus
//! the live documents it was drawn from, so the host redraws the block when one of them changes.
//!
//! Every canvas draws from the same answer, so the page, Claude's look tool and every export show
//! the same block. An export that cannot keep a live block (a `.pptx` or `.docx`) places the SVG as
//! a picture and records the reference, so an import can make it live again.
//!
//! When no installed module owns the kind, the engine draws a quiet placeholder that names what is
//! missing, and the reference stays untouched in the host file.
//!
//! In the browser, a page asks `GET /api/embed?kind=&src=&view=&w=&h=` for the same answer, and
//! subscribes to the documents in `live` over the WebSocket to learn when to ask again. The answer for a
//! clip has a [`EmbedVideo`] too, which the page plays in place of the picture.

use serde::{Deserialize, Serialize};

use crate::{Engine, ToolError};

/// What a host document stores for an embedded block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedRef {
    /// The kind of the embedded file (`sheet`, `design`, `motion`, `deck`, `doc`).
    pub kind: String,
    /// The file's path, relative to the project.
    pub src: String,
    /// Which part of the file: a range (`Revenue!A1:D12`), a named chart, an artboard, a slide id.
    /// The owning module defines the vocabulary; `None` means the whole file's default view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
}

/// One request to draw an embedded block at a frame size, in CSS pixels (1/96 inch).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedRequest {
    pub src: String,
    #[serde(default)]
    pub view: Option<String>,
    pub width: f64,
    pub height: f64,
    /// `light` or `dark`, for blocks drawn on canvas chrome. Slides and pages draw `light`.
    #[serde(default)]
    pub theme: Option<String>,
}

/// The owning module's answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedView {
    /// A self-contained SVG (no scripts, no external references) whose size is the frame's.
    pub svg: String,
    /// A short name for the block, used as alt text and in the picker.
    pub title: String,
    /// The document keys (`sheet:models/plan.sheet`) the block was drawn from. When one changes,
    /// the host draws the block again.
    pub live: Vec<String>,
    /// Rows behind the block when it is a table or chart, so an export can keep it native
    /// (a PowerPoint chart with its data, a Word table). The first row is the header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<serde_json::Value>>>,
    /// The chart the rows are drawn as: `column`, `bar`, `stackedColumn`, `stackedBar`,
    /// `percentColumn`, `percentBar`, `line`, `area`, `combo`, `pie`, `doughnut`, `waterfall`,
    /// `funnel`, `scatter` or `bubble`. Left out when they are a table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<String>,
    /// A chart of which `rows` and `chart` would leave something out, such as its units. It comes in
    /// place of them, so a host that does not know this field places the picture, and never draws
    /// bare numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_chart: Option<NativeChart>,
    /// The block as a video that plays, such as a published clip. The SVG is then its poster, which a
    /// host shows when it does not know this field or cannot play one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<EmbedVideo>,
    /// Why the block could not be drawn, when the SVG is only a placeholder that says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A chart that a host can draw with its own means, with all that the picture says.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeChart {
    /// The heading of the chart, when it has one of its own. [`EmbedView::title`] describes the
    /// picture either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// One of the kinds of [`EmbedView::chart`].
    pub chart: String,
    /// The header, with the names of the series, and then a row for each category. Values are plain
    /// numbers, or null for a gap.
    pub rows: Vec<Vec<serde_json::Value>>,
    /// What every value is in: a currency sign, a short ending or both on the number itself (`$`,
    /// `€k`, `$m`, `%`), or words that are said once (`hours`). A percentage is in hundredths, so 45
    /// is 45%.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    /// Whether each point has its value beside it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub labels: bool,
    /// Where the numbers come from, for a line under the chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What a newer owner says that this version does not know. A host that finds something here
    /// places the picture, which shows it.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

/// One version of a video, with everything a host needs to play it and to export it. A version never
/// changes once it is there, so a host that keeps [`EmbedVideo::view`] shows the same video for good.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedVideo {
    /// The view of exactly this version. A host stores it in its [`EmbedRef`], also when it asked
    /// without a view and got the newest.
    pub view: String,
    /// The newest version when it is not this one. The host offers it, and stores its view when the
    /// person accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<EmbedOption>,
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    /// Whether it has sound.
    pub sound: bool,
    /// The same video in each of its formats, the one that most programs play first.
    pub files: Vec<EmbedFile>,
    /// A still picture that stands for it.
    pub poster: EmbedFile,
    /// One for each language, as WebVTT.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captions: Vec<EmbedCaptions>,
    /// What is said and shown, as plain text, for people who cannot watch it and for search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
}

/// A file that belongs to an embed. A page loads it from `url`, and an export reads it from `src`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedFile {
    /// Its media type, such as `video/mp4`.
    #[serde(rename = "type")]
    pub media_type: String,
    /// The file, relative to the project.
    pub src: String,
    /// Where a page gets it, from the root of the engine's address. The engine that owns the kind serves
    /// it, in parts when asked to, so that a video can be wound to any moment.
    pub url: String,
    pub bytes: u64,
}

/// The captions of a video in one language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedCaptions {
    /// Its tag, such as `en` or `pt-BR`.
    pub language: String,
    /// Its name for people.
    pub label: String,
    pub file: EmbedFile,
}

/// One embeddable view of a document, for a picker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedOption {
    pub view: String,
    pub title: String,
}

impl Engine {
    /// The module that owns a kind of document, if one is installed in this engine.
    pub fn module(&self, kind: &str) -> Option<&std::sync::Arc<dyn crate::Module>> {
        self.modules.iter().find(|m| m.kind() == kind)
    }

    /// The kind of the document at `path`, from the modules that own it.
    pub fn kind_of(&self, path: &str) -> Option<&'static str> {
        self.modules.iter().find(|m| m.owns(path)).map(|m| m.kind())
    }

    /// Draw an embedded block: asks the module that owns its kind, or draws a placeholder when no
    /// installed module does. A module's error is drawn as a placeholder too, with its message.
    pub async fn embed(
        self: &std::sync::Arc<Self>,
        reference: &EmbedRef,
        width: f64,
        height: f64,
    ) -> EmbedView {
        let request = EmbedRequest {
            src: reference.src.clone(),
            view: reference.view.clone(),
            width,
            height,
            theme: None,
        };
        let Some(module) = self.module(&reference.kind).cloned() else {
            // The hub knows who has a kind, and an engine that shares its page asks the hub.
            let spoke = self.spokes.get(&reference.kind).map(|spoke| (spoke.port, spoke.token));
            let public = self.public_page();
            let shares = self.addr().is_some() && !self.ports().contains(&public.0);
            let hub = shares.then_some(public);
            if let Some(there) = spoke.or(hub)
                && let Some(view) = crate::hub::embed_at(there, reference, width, height).await
            {
                return view;
            }
            let note = format!("Install the {} canvas to see this", reference.kind);
            return placeholder(reference, width, height, &note);
        };
        match module.embed(self, &request).await {
            Ok(view) => view,
            // The canvas's own words are for Claude: they name tools and whole paths.
            Err(_) if !self.config.root.join(&reference.src).exists() => {
                let note = format!(
                    "{} is not there any more. It may have been renamed, moved or deleted.",
                    reference.src
                );
                placeholder(reference, width, height, &note)
            }
            Err(ToolError(message)) => placeholder(reference, width, height, &message),
        }
    }
}

/// A quiet box that says what the block is and why it is not drawn.
pub fn placeholder(reference: &EmbedRef, width: f64, height: f64, note: &str) -> EmbedView {
    let title = match &reference.view {
        Some(view) => format!("{} · {}", reference.src, view),
        None => reference.src.clone(),
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><rect x="0.5" y="0.5" width="{w1}" height="{h1}" rx="6" fill="#f4f4f2" stroke="#c9c9c4" stroke-dasharray="4 3"/><text x="{cx}" y="{cy}" text-anchor="middle" font-family="sans-serif" font-size="13" fill="#55554f">{t}</text><text x="{cx}" y="{cy2}" text-anchor="middle" font-family="sans-serif" font-size="11" fill="#77776f">{n}</text></svg>"##,
        w = width,
        h = height,
        w1 = (width - 1.0).max(0.0),
        h1 = (height - 1.0).max(0.0),
        cx = width / 2.0,
        cy = height / 2.0 - 4.0,
        cy2 = height / 2.0 + 14.0,
        t = xml_escape(&title),
        n = xml_escape(note),
    );
    EmbedView { svg, title, problem: Some(note.into()), ..EmbedView::default() }
}

/// Escape text for SVG and XML.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_video_reads_as_a_page_expects_it() {
        let file = |kind: &str, name: &str| {
            json!({
                "type": kind, "src": format!("clips/a/published/v2/{name}"),
                "url": format!("/api/motion/published/file?path=clips%2Fa&version=v2&file={name}"),
                "bytes": 10,
            })
        };
        let answer = json!({
            "svg": "<svg/>", "title": "Day one", "live": ["motion:clips/a"],
            "video": {
                "view": "v2", "newer": { "view": "v3", "title": "Version 3" },
                "seconds": 20.5, "width": 1920, "height": 1080, "sound": true,
                "files": [file("video/mp4", "clip.mp4"), file("video/webm", "clip.webm")],
                "poster": file("image/png", "poster.png"),
                "captions": [{ "language": "en", "label": "English", "file": file("text/vtt", "en.vtt") }],
                "transcript": "Fifteen days.",
            },
        });
        let view: EmbedView = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(view.video.as_ref().unwrap().newer.as_ref().unwrap().view, "v3");
        assert_eq!(serde_json::to_value(&view).unwrap(), answer);
    }

    #[test]
    fn a_chart_with_units_keeps_what_a_newer_owner_says_of_it() {
        let answer = json!({
            "svg": "<svg/>", "title": "Revenue", "live": ["sheet:plan.sheet"],
            "nativeChart": {
                "title": "Revenue by year", "chart": "column", "rows": [["", "Revenue"], ["2027", 1200]], "units": "$k",
                "trend": "linear",
            },
        });
        let view: EmbedView = serde_json::from_value(answer.clone()).unwrap();
        // Without the rows, a host that only knows those places the picture.
        assert_eq!((&view.rows, &view.chart), (&None, &None));
        let chart = view.native_chart.as_ref().unwrap();
        assert_eq!(chart.title.as_deref(), Some("Revenue by year"));
        assert_eq!((chart.units.as_deref(), chart.labels), (Some("$k"), false));
        assert_eq!(chart.other["trend"], "linear");
        assert_eq!(serde_json::to_value(&view).unwrap(), answer);
        assert_eq!(
            serde_json::to_value(EmbedView::default()).unwrap(),
            json!({ "svg": "", "title": "", "live": [] })
        );
    }
}
