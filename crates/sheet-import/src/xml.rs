//! Just enough XML: a part of the file as a tree, and a reader that hands out one element at a time for
//! sheets, which can be long. Names are without their namespace, since every program picks its own
//! prefixes.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::Unreadable;

/// How deep elements may nest. Office's own files stay far below it.
const DEEPEST: usize = 200;

/// The most elements and attributes that a part may have as a tree. Each takes far more memory than it
/// does in the file.
const MOST: usize = 5_000_000;

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// The text directly inside, without that of the children.
    pub text: String,
}

impl Node {
    /// An attribute by its name without a prefix. Of `id` and `r:id`, the first is meant.
    pub fn attr(&self, name: &str) -> Option<&str> {
        find(&self.attrs, name)
    }

    /// The `r:id` that names a relationship.
    pub fn link(&self) -> Option<&str> {
        let is_it = |name: &str| name.split_once(':').is_some_and(|(_, own)| own == "id");
        self.attrs.iter().find(|(name, _)| is_it(name)).map(|(_, value)| value.as_str())
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.attr(name)?.trim().parse().ok().filter(|n: &f64| n.is_finite())
    }

    pub fn whole(&self, name: &str) -> Option<u32> {
        self.attr(name)?.trim().parse().ok()
    }

    /// An on or off attribute, when it is there.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.attr(name).map(is_on)
    }

    pub fn is_on(&self, name: &str) -> bool {
        self.flag(name) == Some(true)
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// Follows one child after another.
    pub fn at(&self, path: &[&str]) -> Option<&Node> {
        path.iter().try_fold(self, |node, name| node.child(name))
    }

    /// The `val` of a child, which is how charts write most things.
    pub fn val(&self, name: &str) -> Option<&str> {
        self.child(name)?.attr("val")
    }

    /// Visits this element and all inside it.
    pub fn each<'a>(&'a self, visit: &mut impl FnMut(&'a Node)) {
        visit(self);
        for child in &self.children {
            child.each(visit);
        }
    }

    /// The first element of this name at any depth.
    pub fn find(&self, name: &str) -> Option<&Node> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(name))
    }
}

fn find<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let plain = attrs.iter().find(|(own, _)| own == name);
    let is_it = |own: &str| own.split_once(':').is_some_and(|(_, own)| own == name);
    let found = plain.or_else(|| attrs.iter().find(|(own, _)| is_it(own)));
    found.map(|(_, value)| value.as_str())
}

pub fn is_on(value: &str) -> bool {
    matches!(value.trim(), "1" | "true" | "on" | "t")
}

pub enum Piece {
    /// An element begins. What is inside comes next.
    Start(Node),
    /// The element ends, with the text since the last piece.
    End(String),
}

pub struct Pieces<'a> {
    reader: Reader<&'a [u8]>,
    text: String,
    /// How many elements and attributes `rest` has handed out.
    pub kept: usize,
}

impl<'a> Pieces<'a> {
    pub fn new(xml: &'a str) -> Self {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().expand_empty_elements = true;
        Self { reader, text: String::new(), kept: 0 }
    }

    pub fn next(&mut self) -> Result<Option<Piece>, Unreadable> {
        loop {
            match self.reader.read_event().map_err(broken)? {
                Event::Eof => return Ok(None),
                Event::Text(text) => self.text.push_str(&text),
                Event::CData(text) => self.text.push_str(&text),
                Event::GeneralRef(name) => {
                    let entity = format!("&{};", &*name);
                    self.text.push_str(&quick_xml::escape::unescape(&entity).map_err(broken)?);
                }
                Event::Start(start) => {
                    self.text.clear();
                    return Ok(Some(Piece::Start(element(&start))));
                }
                Event::End(_) => {
                    return Ok(Some(Piece::End(std::mem::take(&mut self.text))));
                }
                _ => {}
            }
        }
    }

    /// The whole of an element that has just begun.
    pub fn rest(&mut self, start: Node) -> Result<Node, Unreadable> {
        let mut open = vec![start];
        loop {
            match self.next()? {
                Some(Piece::Start(node)) if open.len() < DEEPEST => {
                    self.kept += 1 + node.attrs.len();
                    if self.kept > MOST {
                        return Err(Unreadable::TooLarge);
                    }
                    open.push(node);
                }
                Some(Piece::Start(_)) => return Err(broken("elements nest too deep")),
                Some(Piece::End(text)) => {
                    let Some(mut done) = open.pop() else { return Err(broken("an odd end")) };
                    done.text.push_str(&text);
                    match open.last_mut() {
                        Some(parent) => parent.children.push(done),
                        None => return Ok(done),
                    }
                }
                None => return Err(broken("it ends too early")),
            }
        }
    }
}

fn broken(why: impl std::fmt::Display) -> Unreadable {
    Unreadable::Broken(why.to_string())
}

fn element(start: &BytesStart) -> Node {
    let value = |value: &str| match quick_xml::escape::unescape(value) {
        Ok(text) => text.into_owned(),
        Err(_) => value.to_string(),
    };
    let attrs = start.attributes().flatten();
    let attrs = attrs.map(|a| (a.key.as_ref().to_string(), value(&a.value))).collect();
    Node { name: start.local_name().as_ref().to_string(), attrs, ..Node::default() }
}

/// A whole part as a tree.
pub fn tree(xml: &str) -> Result<Node, Unreadable> {
    let mut pieces = Pieces::new(xml);
    loop {
        match pieces.next()? {
            Some(Piece::Start(node)) => return pieces.rest(node),
            Some(Piece::End(..)) => {}
            None => return Err(broken("it is empty")),
        }
    }
}

/// Excel writes characters that XML cannot hold as `_x000D_`.
pub fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        let code = rest.get(at + 2..at + 6).filter(|_| rest.get(at + 6..at + 7) == Some("_"));
        let code = code.filter(|code| code.bytes().all(|b| b.is_ascii_hexdigit()));
        match code.and_then(|code| u32::from_str_radix(code, 16).ok()).and_then(char::from_u32) {
            Some(c) => {
                out.push_str(&rest[..at]);
                out.push(c);
                rest = &rest[at + 7..];
            }
            None => {
                out.push_str(&rest[..at + 2]);
                rest = &rest[at + 2..];
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_keeps_text_and_attributes_whatever_the_prefix() {
        let node = tree(r#"<?xml version="1.0"?><x:a r:id="r1" id="7"><x:b> A &amp; B&#10;</x:b><c val="1"/></x:a>"#).unwrap();
        assert_eq!((node.attr("id"), node.link()), (Some("7"), Some("r1")));
        assert_eq!(node.child("b").unwrap().text, " A & B\n");
        assert_eq!(node.val("c"), Some("1"));
    }

    #[test]
    fn a_part_that_would_fill_the_memory_is_too_large() {
        let text = format!("<a>{}</a>", "<b/>".repeat(MOST + 1));
        assert_eq!(tree(&text).unwrap_err(), Unreadable::TooLarge);
    }

    #[test]
    fn broken_parts_are_errors() {
        for text in ["", "<a>", "<a><b></a>", "plain"] {
            assert!(tree(text).is_err(), "{text}");
        }
        assert!(tree(&"<a>".repeat(100_000)).is_err());
    }

    #[test]
    fn characters_that_xml_cannot_hold_come_back() {
        assert_eq!(unescaped("a_x000D_b_x005F_x000D_"), "a\rb_x000D_");
        assert_eq!(unescaped("max_x 5é_x"), "max_x 5é_x");
    }
}
