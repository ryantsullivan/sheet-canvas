//! Layout and painting, by Takumi.

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fmt::Write,
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use takumi::prelude::{
    ColorScheme, FontOverride, FontResource, FontSource, Fonts, FromHtml, FromHtmlOptions,
    GenericFamily, ImageSource, MeasuredNode, Node, OutputFormat, RenderNeeds, RenderOptions,
    StyleSheet, SvgOptions, Viewport,
};

use takumi_core::{
    geometry::Size,
    layout::tree::{LayoutResults, RenderNode},
    scene::Scene,
};

use crate::{
    Artboard, Lead, LookError, Picture,
    boxes::{self, Boxes},
    broken, css, lost,
    parts::{Area, Parts, turns},
};

/// The tallest and widest a picture can be, and the most pixels it can have.
const SIDE: f32 = 16_384.0;
const PIXELS: f32 = 64_000_000.0;
/// The longest side of a picture inside a document of shapes, in pixels.
const MOST: f32 = 4096.0;
/// CSS animations are drawn this far in, when those that play once have ended.
const SETTLED: u64 = 10_000;

/// How many lost styles to name.
const LOST: usize = 20;

/// For text in a family the design brings no file for, as a browser falls back to the system's fonts.
const FONTS: [(&[u8], &str, GenericFamily); 3] = [
    (include_bytes!("../fonts/inter-latin-wght-normal.woff2"), "Inter", GenericFamily::SANS_SERIF),
    (
        include_bytes!("../fonts/inter-latin-ext-wght-normal.woff2"),
        "Inter",
        GenericFamily::SANS_SERIF,
    ),
    (
        include_bytes!("../fonts/jetbrains-mono-latin-wght-normal.woff2"),
        "JetBrains Mono",
        GenericFamily::MONOSPACE,
    ),
];

/// For characters that none of the families has, in this order: more letters and arrows, signs, emoji.
/// None of them is a family that a design can name.
const REST: [&[u8]; 3] = [
    include_bytes!("../fonts/inter-more-wght-normal.woff2"),
    include_bytes!("../fonts/noto-sans-symbols-2-normal.woff2"),
    include_bytes!("../fonts/twemoji-colr.woff2"),
];

/// Refuse a frame no picture can be made of.
pub(crate) fn size(artboard: &Artboard) -> Result<(), LookError> {
    let Artboard { width, height, scale, .. } = *artboard;
    fits(width as f32, height as f32, scale)
}

fn fits(width: f32, height: f32, scale: f32) -> Result<(), LookError> {
    let (w, h) = (width * scale, height * scale);
    if !(scale.is_finite() && w >= 1.0 && h >= 1.0) {
        return Err(LookError::Size(
            "A picture needs a width, a height and a scale above 0.".into(),
        ));
    }
    if w > SIDE || h > SIDE || w * h > PIXELS {
        return Err(LookError::Size(format!(
            "A picture of {w:.0} by {h:.0} pixels is too large. Use a smaller scale, or draw part of \
             the design."
        )));
    }
    Ok(())
}

/// The number of a link, the `data-dc-id` it goes by, and where it leads.
pub(crate) type Leading = (u32, Option<String>, String);
/// The `data-dc-id` of each element that has one, by number, and the links.
pub(crate) type Named = (Vec<(u32, String)>, Vec<Leading>);

/// The styles, fonts and images of one artboard.
pub(crate) struct Painter {
    fonts: Fonts,
    styles: Arc<StyleSheet>,
    /// The artboard's styles, and those the design has added since.
    css: String,
    added: String,
    /// The page as last measured, for its computed styles.
    drawn: Option<RenderNode>,
    images: HashMap<Arc<str>, ImageSource>,
    fonts_given: HashMap<String, Vec<u8>>,
    /// The images again as files, for an `<image>` in an `<svg>`, which reads only `data:`.
    files: HashMap<String, Vec<u8>>,
    pub width: f32,
    pub height: f32,
    /// The height of the frame, which `vh` is of, also when the picture is taller.
    frame: f32,
    scale: f32,
    dark: bool,
    pub missing: Vec<String>,
    /// Styles that something on the page has and the painter does not know.
    pub lost: Vec<String>,
    /// Characters that no font here has.
    pub unwritten: Vec<char>,
}

thread_local!(static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) });

/// The styles for a design's own `css`.
fn sheet(css: &str) -> Arc<StyleSheet> {
    StyleSheet::parse_loosy(&format!("{}{}", css::BASE, css::rewrite(css))).into()
}

/// Use the painter this thread draws with. JavaScript asks for layout through a plain function, which
/// has nowhere else to find it.
pub(crate) fn with<T>(run: impl FnOnce(&mut Painter) -> T) -> Result<T, LookError> {
    PAINTER.with_borrow_mut(|painter| painter.as_mut().map(run)).ok_or_else(|| broken("no painter"))
}

pub(crate) fn start(artboard: &Artboard) -> Result<(), LookError> {
    let borrowed: Vec<Vec<u8>> =
        artboard.borrowed.iter().filter_map(|path| std::fs::read(path).ok()).collect();
    let rest = || REST.into_iter().map(FontResource::new);
    let all = rest().chain(borrowed.iter().map(|bytes| FontResource::new(bytes.as_slice())));
    let mut fonts = Fonts::with_system_fonts(all)
        .or_else(|_| Fonts::with_system_fonts(rest()))
        .map_err(broken)?;
    for (bytes, name, generic) in FONTS {
        let font = FontResource::new(bytes)
            .override_info(FontOverride { family_name: Some(name.into()), ..Default::default() })
            .generic_family(generic);
        fonts.register(font).map_err(broken)?;
    }
    let mut missing = Vec::new();
    let mut images = HashMap::new();
    let mut fonts_given = HashMap::new();
    let mut files = HashMap::new();
    for (name, bytes) in &artboard.assets {
        if [".woff2", ".woff", ".ttf", ".otf"].iter().any(|end| name.ends_with(end)) {
            fonts_given.insert(name.clone(), bytes.clone());
            continue;
        }
        match readable(bytes).and_then(|bytes| Ok((image(&bytes)?, bytes))) {
            Ok((source, bytes)) => {
                images.insert(Arc::from(name.as_str()), source);
                files.insert(name.clone(), bytes.into_owned());
            }
            Err(why) => missing.push(format!("The image {name} could not be read: {why}.")),
        }
    }
    PAINTER.set(Some(Painter {
        fonts,
        styles: sheet(&artboard.css),
        css: artboard.css.clone(),
        added: String::new(),
        drawn: None,
        images,
        fonts_given,
        files,
        width: artboard.width as f32,
        height: artboard.height as f32,
        frame: artboard.height as f32,
        scale: artboard.scale,
        dark: artboard.dark,
        missing,
        lost: Vec::new(),
        unwritten: Vec::new(),
    }));
    Ok(())
}

/// The file as one the painter can read.
fn readable(bytes: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp(bytes).map(Cow::Owned).map_err(|error| error.to_string());
    }
    Ok(Cow::Borrowed(bytes))
}

fn image(bytes: &[u8]) -> Result<ImageSource, String> {
    ImageSource::from_bytes(bytes).map_err(|error| error.to_string())
}

fn address(bytes: &[u8]) -> String {
    let kind = match bytes {
        [0x89, b'P', ..] => "png",
        [0xFF, 0xD8, ..] => "jpeg",
        [b'G', b'I', b'F', ..] => "gif",
        _ => "svg+xml",
    };
    format!("data:image/{kind};base64,{}", STANDARD.encode(bytes))
}

/// WebP as PNG. The painter's own WebP reader is a C library.
fn webp(bytes: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes))?;
    let mut pixels = vec![0; decoder.output_buffer_size().ok_or("it is too large")?];
    decoder.read_image(&mut pixels)?;
    let (width, height) = decoder.dimensions();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(if decoder.has_alpha() { png::ColorType::Rgba } else { png::ColorType::Rgb });
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(out)
}

impl Painter {
    fn options(&self, html: &str) -> Result<RenderOptions<'_>, LookError> {
        let size = ((self.width * self.scale) as u32, (self.height * self.scale) as u32);
        let frame = Size { width: self.width * self.scale, height: self.frame * self.scale };
        let mut viewport =
            Viewport::new(size).with_device_pixel_ratio(self.scale).with_unit_reference(frame);
        viewport.color_scheme = if self.dark { ColorScheme::Dark } else { ColorScheme::Light };
        let mut html = Cow::Borrowed(html);
        if html.contains("<image") {
            for (name, bytes) in &self.files {
                let href = format!("href=\"{}\"", name.replace('&', "&amp;"));
                if html.contains(&href) {
                    html = html.replace(&href, &format!("href=\"{}\"", address(bytes))).into();
                }
            }
        }
        let node = Node::from_html(&html, FromHtmlOptions::default()).map_err(broken)?;
        Ok(RenderOptions::builder()
            .viewport(viewport)
            .node(node)
            .stylesheet(self.styles.clone())
            .fonts(&self.fonts)
            .images(self.images.clone())
            .time_ms(SETTLED)
            .build())
    }

    /// Load the fonts the page has come to need, from the `data:` addresses in its styles.
    fn load_fonts(&mut self, html: &str) -> Result<RenderNeeds, LookError> {
        let needs = takumi::needs(self.options(html)?);
        let mut loaded = false;
        for url in &needs.font_files {
            let bytes = url
                .strip_prefix("data:")
                .and_then(|rest| rest.split_once(";base64,"))
                .and_then(|(_, text)| STANDARD.decode(text.trim()).ok())
                .or_else(|| self.fonts_given.get(url).cloned());
            let done = bytes.is_some_and(|bytes| {
                self.fonts.load_font_file(url.as_str(), FontSource::from(bytes)).is_ok()
            });
            loaded |= done;
            if !done {
                self.note(format!("The font {} could not be read.", short(url)));
            }
        }
        Ok(if loaded { takumi::needs(self.options(html)?) } else { needs })
    }

    /// Use the styles the design has added to the page.
    pub fn restyle(&mut self, added: &str) {
        if self.added != added {
            self.added = added.to_owned();
            self.styles = sheet(&format!("{}\n{added}", self.css));
        }
    }

    fn lay_out(&mut self, html: &str, names: Option<&[(u32, String)]>) -> Result<Boxes, LookError> {
        self.load_fonts(html)?;
        let mut options = self.options(html)?;
        let (node, viewport) = (options.node().clone(), *options.viewport());
        let context = options.take_render_context();
        let parts = names.map(|names| {
            let root = RenderNode::from_node(&context, node.clone());
            let scene = Scene::lay_out(root, viewport, false).map_err(broken)?;
            Ok::<_, LookError>(Parts::new(
                names.iter().cloned().collect(),
                turns(&scene),
                self.scale,
            ))
        });
        let parts = parts.transpose()?;
        let mut root = RenderNode::from_node(&context, node);
        let layout = LayoutResults::compute_document(&root, viewport.into());
        let tree = MeasuredNode::of(&mut root, &layout, viewport.size.into()).map_err(broken)?;
        let boxes = boxes::of(&root, &layout, &tree, self.scale, (self.width, self.height), parts)?;
        self.drawn = Some(root);
        Ok(boxes)
    }

    /// The natural size of an image: one of the design's files, or one given whole in base64.
    pub fn natural_size(&self, name: &str, data: &str) -> Option<(f32, f32)> {
        if data.is_empty() {
            return Some(self.images.get(name)?.dimensions());
        }
        let bytes = STANDARD.decode(data.trim()).ok()?;
        Some(image(&readable(&bytes).ok()?).ok()?.dimensions())
    }

    /// Where every element of the page is, as JSON: its number and its [`boxes::Place`].
    pub fn measure(&mut self, html: &str) -> Result<String, LookError> {
        serde_json::to_string(&self.lay_out(html, None)?.elements).map_err(broken)
    }

    /// A computed style of the element with this number, as last measured. Only those a design has
    /// reason to read: its own properties, and colours and sizes for a chart.
    pub fn style(&self, id: &str, name: &str) -> Option<String> {
        let node = boxes::find(self.drawn.as_ref()?, id);
        let Some(node) = node else {
            return (name == "display").then(|| "none".into());
        };
        let style = &node.context.style;
        match name {
            "color" => Some(boxes::colour(node.context.current_color)),
            "background-color" => Some(boxes::colour(boxes::background(node))),
            "font-size" => Some(format!("{}px", node.context.sizing.font_size / self.scale)),
            _ => style.custom_properties.get(name).map(|value| value.trim().to_owned()),
        }
    }

    /// Paint the page to a PNG, and note what could not be drawn as a browser would.
    pub fn paint(
        &mut self,
        html: &str,
        whole: bool,
        names: Option<Named>,
        svg: bool,
    ) -> Result<Picture, LookError> {
        let needs = self.load_fonts(html)?;
        self.note_needs(&needs);
        self.note_styles(html, &needs)?;
        self.ink(html)?;
        let bottom = self.lay_out(html, None)?.bottom;
        let css = format!("{}\n{}", self.css, self.added);
        let mut base = css::BASE.to_owned();
        if whole {
            // A body is at least as tall as the frame, which says nothing about the design.
            let own = css::BASE.replace("body { min-height: 100vh; }", "");
            let own = StyleSheet::parse_loosy(&format!("{own}{}", css::rewrite(&css)));
            let framed = std::mem::replace(&mut self.styles, own.into());
            let bottom =
                if bottom > self.height { self.lay_out(html, None)?.bottom.ceil() } else { 0.0 };
            self.styles = framed;
            if bottom > self.height {
                fits(self.width, bottom, self.scale)?;
                self.height = bottom;
                // The page still fills the picture, whatever part of the frame its own heights are.
                base = base.replace(
                    "body { min-height: 100vh; }",
                    &format!(
                        "html {{ min-height: {bottom}px !important; }} body {{ min-height: {bottom}px; }}"
                    ),
                );
                self.styles =
                    StyleSheet::parse_loosy(&format!("{base}{}", css::rewrite(&css))).into();
            }
        }
        // The body's colour fills the page, margins and all, unless the root has its own.
        if let Some(colour) = self.drawn.as_ref().and_then(boxes::body_colour) {
            let base = base.replacen("background: white", &format!("background: {colour}"), 1);
            self.styles = StyleSheet::parse_loosy(&format!("{base}{}", css::rewrite(&css))).into();
        }
        let image = takumi::render(self.options(html)?).map_err(broken)?;
        let mut png = Vec::new();
        takumi::write_image(&image, &mut png, OutputFormat::Png).map_err(broken)?;
        let (mut parts, mut places) = (Vec::new(), BTreeMap::<String, Vec<Area>>::new());
        let mut leads = Vec::new();
        if let Some((names, links)) = names {
            let boxes = self.lay_out(html, Some(&names))?;
            parts = boxes.parts;
            let mut seen = boxes.seen;
            for (number, element, to) in links {
                if let Some(areas) = seen.get(&number) {
                    leads.push(Lead { element, to, areas: areas.clone() });
                }
            }
            for (number, name) in names {
                if let Some(areas) = seen.remove(&number) {
                    places.entry(name).or_default().extend(areas);
                }
            }
        }
        let svg = if svg { Some(self.shapes(html)?) } else { None };
        let (width, height) = ((self.width * self.scale) as u32, (self.height * self.scale) as u32);
        Ok(Picture {
            png,
            width,
            height,
            missing: Vec::new(),
            styles: Vec::new(),
            unwritten: Vec::new(),
            errors: Vec::new(),
            parts,
            places,
            leads,
            svg,
        })
    }

    /// The page as an SVG document.
    fn shapes(&self, html: &str) -> Result<String, LookError> {
        let options = self.options(html)?;
        let shapes = SvgOptions::builder()
            .viewport(*options.viewport())
            .node(options.node().clone())
            .stylesheet(self.styles.clone())
            .fonts(&self.fonts)
            .images(self.images.clone())
            .time_ms(SETTLED)
            .build();
        self.flat(takumi::render_svg(shapes).map_err(broken)?)
    }

    /// The document with each picture that is an SVG in itself as a PNG. Those are SVGs with effects
    /// that have no shapes, and other readers know neither their fonts nor what is in them.
    fn flat(&self, svg: String) -> Result<String, LookError> {
        const KIND: &str = "data:image/svg+xml";
        let mut out = String::new();
        let mut rest = svg.as_str();
        while let Some(at) = rest.find(KIND) {
            let address = &rest[at..];
            let address = &address[..address.find('"').unwrap_or(address.len())];
            let tag = rest[..at].rfind('<').map_or("", |start| &rest[start..]);
            let tag = &tag[..tag.find('>').unwrap_or(tag.len())];
            let side = |name: &str| -> Option<f32> {
                tag.split_once(&format!(" {name}=\""))?.1.split_once('"')?.0.parse().ok()
            };
            out.push_str(&rest[..at]);
            match side("width").zip(side("height")) {
                Some((width, height)) if width > 0.0 && height > 0.0 => {
                    out.push_str(&self::address(&self.raster(address, width, height)?));
                }
                _ => out.push_str(address),
            }
            rest = &rest[at + address.len()..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// The image at `address` as a PNG that is sharp at this size.
    fn raster(&self, address: &str, width: f32, height: f32) -> Result<Vec<u8>, LookError> {
        let sharp = 2f32.min(MOST / width.max(height));
        let size = [width, height].map(|side| (side * sharp).ceil().max(1.0) as u32);
        let html = format!(
            "<img src=\"{address}\" style=\"display: block; width: {width}px; height: {height}px\">"
        );
        let options = RenderOptions::builder()
            .viewport(Viewport::new((size[0], size[1])).with_device_pixel_ratio(sharp))
            .node(Node::from_html(&html, FromHtmlOptions::default()).map_err(broken)?)
            .fonts(&self.fonts)
            .images(self.images.clone())
            .time_ms(SETTLED)
            .build();
        let mut png = Vec::new();
        let image = takumi::render(options).map_err(broken)?;
        takumi::write_image(&image, &mut png, OutputFormat::Png).map_err(broken)?;
        Ok(png)
    }

    pub fn note(&mut self, text: String) {
        if !self.missing.contains(&text) {
            self.missing.push(text);
        }
    }

    fn note_needs(&mut self, needs: &RenderNeeds) {
        for url in &needs.images {
            if !self.images.contains_key(url.as_str()) {
                self.note(not_given(url));
            }
        }
        // A page draws nothing for a control character, and looks for no font for it.
        let missing = needs.missing_characters.iter().copied().filter(|c| !c.is_control());
        self.unwritten = missing.collect();
        if !self.unwritten.is_empty() {
            let text: String = self.unwritten.iter().take(20).collect();
            self.missing.push(format!("No font here has these characters: {text}"));
        }
    }

    /// Note the styles the painter does not know that something on the page has.
    fn note_styles(&mut self, html: &str, needs: &RenderNeeds) -> Result<(), LookError> {
        let ignored = lost::telling(&needs.ignored_declarations);
        let (rules, styles): (Vec<_>, Vec<_>) =
            ignored.into_iter().partition(|it| lost::is_rule(it));
        for rule in &rules {
            self.note(lost::of_rule(rule).into());
        }
        let mut said: Vec<String> = rules.iter().map(|rule| short(&rule.to_string())).collect();
        if !styles.is_empty() {
            let own = css::rewrite(&format!("{}\n{}", self.css, self.added));
            let marked = format!("{}{}", css::BASE, lost::marked(&own, &styles));
            let plain =
                std::mem::replace(&mut self.styles, StyleSheet::parse_loosy(&marked).into());
            let tree = self.tree(&lost::marked_page(html, &styles));
            self.styles = plain;
            let found = lost::found(&tree?, &styles);
            for sentence in lost::sentences(&found, &styles) {
                self.note(sentence);
            }
            said.extend(found.iter().map(|one| short(&styles[one.style].to_string())));
        }
        said.sort();
        said.dedup();
        let more = said.len().saturating_sub(LOST);
        said.truncate(LOST);
        if more > 0 {
            said.push(format!("{more} more"));
        }
        self.lost = said;
        Ok(())
    }

    /// Tell the styles that mix a colour with that of the text which one it is.
    fn ink(&mut self, html: &str) -> Result<(), LookError> {
        let used = |css: &str| css::rewrite(css).contains(css::INK);
        if html.contains(css::INK) || used(&self.css) || used(&self.added) {
            let mut added = self.added.clone();
            for (number, colour) in boxes::inks(&self.tree(html)?) {
                let _ = write!(
                    added,
                    "\n:is([alt=\"{number}\"], img[scope=\"{number}\"]) {{ {}: {colour} }}",
                    css::INK
                );
            }
            self.restyle(&added);
        }
        Ok(())
    }

    /// The page with its styles worked out, and not laid out yet.
    fn tree(&self, html: &str) -> Result<RenderNode, LookError> {
        let mut options = self.options(html)?;
        let node = options.node().clone();
        Ok(RenderNode::from_node(&options.take_render_context(), node))
    }
}

pub(crate) fn not_given(url: &str) -> String {
    format!("The image {} is not one of the design's files.", short(url))
}

fn short(url: &str) -> String {
    let mut text: String = url.chars().take(60).collect();
    if text.len() < url.len() {
        text.push('…');
    }
    text
}
