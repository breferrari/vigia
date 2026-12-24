//! How deep an SVG nests, known before `usvg` converts it: `usvg` follows
//! elements and references by recursion, and a stack that runs out ends the
//! process.

use std::collections::{HashMap, HashSet};

use resvg::usvg::roxmltree::{Document, Node, ParsingOptions};

/// The most elements and references one inside the other in an SVG that is
/// drawn. The deepest of 1,900 ordinary files and `resvg`'s own test files has 18.
pub(super) const DEEPEST: usize = 1000;
/// The stack of a thread that draws an SVG as deep as [`DEEPEST`]. Measured on
/// macOS, a level takes up to 4 KiB in a release build and 17 in a debug one.
pub(super) const STACK: usize = DEEPEST * 32 * 1024;

/// The document `text` holds, or `None` when it nests past [`DEEPEST`] or is
/// not XML.
pub(super) fn document(text: &str) -> Option<Document<'_>> {
    // The XML parser itself goes one call deeper for each element.
    if elements(text) > DEEPEST {
        return None;
    }
    let options = ParsingOptions {
        // As `usvg` parses it.
        allow_dtd: true,
        ..Default::default()
    };
    let document = Document::parse_with_options(text, options).ok()?;
    (levels(&document) <= DEEPEST).then_some(document)
}

/// The most entities the XML parser follows one inside the other.
const ENTITIES: usize = 10;

/// The most elements open at once in `text` by its tags alone, or a number
/// above it: an entity may hold markup, which nests where the entity is used.
/// Text that is not XML is counted at least up to the fault, where the parser
/// stops.
fn elements(text: &str) -> usize {
    let past = |at: usize, end: &str| text[at..].find(end).map(|found| at + found + end.len());
    let (mut open, mut most, mut held, mut at) = (0_usize, 0, 0, 0);
    while let Some(found) = text[at..].find('<') {
        at += found;
        let rest = &text[at..];
        let next = if rest.starts_with("<!--") {
            past(at + 4, "-->")
        } else if rest.starts_with("<![CDATA[") {
            past(at + 9, "]]>")
        } else if rest.starts_with("<?") {
            past(at + 2, "?>")
        } else if rest.starts_with("<!ENTITY") {
            let end = tag_end(text, at);
            let value = &text[at + 1..end.unwrap_or(text.len())];
            held = held.max(value.matches('<').count());
            end
        } else if rest.starts_with("<!DOCTYPE") {
            // Its own declarations are read next, one at a time.
            subset(text, at)
        } else if rest.starts_with("<!") {
            past(at, ">")
        } else if rest.starts_with("</") {
            open = open.saturating_sub(1);
            past(at, ">")
        } else {
            let end = tag_end(text, at);
            if end.is_some_and(|end| !text[..end].ends_with("/>")) {
                open += 1;
                most = most.max(open);
            }
            end
        };
        let Some(next) = next else {
            break;
        };
        at = next;
    }
    most + ENTITIES * held
}

/// Past the `>` that ends the tag at `at`: one in quotes does not.
fn tag_end(text: &str, at: usize) -> Option<usize> {
    unquoted(text, at, b">")
}

/// Past the first of `ends` from `at` that is not in quotes.
fn unquoted(text: &str, at: usize, ends: &[u8]) -> Option<usize> {
    let mut quote = None;
    for (step, byte) in text.as_bytes()[at..].iter().enumerate() {
        match quote {
            Some(open) if open == *byte => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(*byte),
            None if ends.contains(byte) => return Some(at + step + 1),
            None => {}
        }
    }
    None
}

/// Past the `[` that opens a document type's own declarations, or past its
/// `>` when it has none.
fn subset(text: &str, at: usize) -> Option<usize> {
    unquoted(text, at, b"[>")
}

/// How deep one element goes.
#[derive(Clone, Copy, Default)]
struct Depth {
    /// The elements one inside the other, from this one down.
    content: usize,
    /// The same, with the paints, masks and markers they name.
    whole: usize,
}

/// How far the walk is with one element.
#[derive(Clone, Copy)]
enum Met {
    Never,
    /// It is on the way down to where the walk is.
    Open,
    Done(Depth),
}

/// What `usvg` reaches from an element.
#[derive(Clone, Copy)]
enum Link<'a, 'input> {
    /// A child, or what a `<use>`, a filter image or a template stands for.
    Content(Node<'a, 'input>),
    /// What a `url(#id)` names. Everything in the element may inherit it.
    Named(Node<'a, 'input>),
}

type Ids<'a, 'input> = HashMap<&'a str, Vec<Node<'a, 'input>>>;

/// The most elements one inside the other as `usvg` meets them, following each
/// reference, or a number above it.
///
/// It is the longest way down the elements. Two kinds of reference are left out
/// of it and added whole, since a way down takes each once at most: what a style
/// sheet names, which any element may use, and one that closes a loop, which
/// `usvg` drops at a place of its own.
fn levels(document: &Document<'_>) -> usize {
    let mut ids = Ids::new();
    let mut sheets = String::new();
    let mut nodes = 0;
    for node in document.descendants() {
        nodes = nodes.max(node.id().get_usize() + 1);
        for id in node.attributes().filter(|held| held.name() == "id") {
            ids.entry(id.value()).or_default().push(node);
        }
        if node.tag_name().name() == "style" {
            sheets.extend(node.children().filter_map(|child| child.text()));
        }
    }
    let root = document.root_element();
    let mut added: HashSet<_> = named(&sheets, &ids).map(|node| node.id()).collect();
    let mut met = vec![Met::Never; nodes];
    met[root.id().get_usize()] = Met::Open;
    let mut way = vec![(root, links(root, &ids), Depth::default(), 0)];
    while let Some((node, left, inside, under)) = way.last_mut() {
        let Some(link) = left.last().copied() else {
            let depth = Depth {
                content: inside.content + 1,
                whole: inside.whole.max(inside.content + *under) + 1,
            };
            met[node.id().get_usize()] = Met::Done(depth);
            way.pop();
            continue;
        };
        let (Link::Content(next) | Link::Named(next)) = link;
        match met[next.id().get_usize()] {
            Met::Never => {
                met[next.id().get_usize()] = Met::Open;
                way.push((next, links(next, &ids), Depth::default(), 0));
                // The link is read again once `next` is done.
                continue;
            }
            Met::Open => {
                added.insert(next.id());
            }
            Met::Done(depth) if matches!(link, Link::Named(_)) => {
                *under = depth.whole.max(*under);
            }
            Met::Done(depth) => {
                inside.content = inside.content.max(depth.content);
                inside.whole = inside.whole.max(depth.whole);
            }
        }
        left.pop();
    }
    added.insert(root.id());
    added
        .iter()
        .map(|id| match met[id.get_usize()] {
            Met::Done(depth) => depth.whole,
            Met::Never | Met::Open => 0,
        })
        .fold(0, usize::saturating_add)
}

/// Every link out of `node`.
fn links<'a, 'input>(node: Node<'a, 'input>, ids: &Ids<'a, 'input>) -> Vec<Link<'a, 'input>> {
    let mut links: Vec<_> = node
        .children()
        .filter(Node::is_element)
        .map(Link::Content)
        .collect();
    let follows = matches!(
        node.tag_name().name(),
        "use" | "feImage" | "pattern" | "filter"
    );
    for held in node.attributes() {
        links.extend(named(held.value(), ids).map(Link::Named));
        if follows && held.name() == "href" {
            let id = held.value().trim_start().strip_prefix('#');
            let id = id.and_then(|id| id.split(' ').next()).unwrap_or_default();
            links.extend(
                ids.get(id)
                    .into_iter()
                    .flatten()
                    .copied()
                    .map(Link::Content),
            );
        }
    }
    links
}

/// The elements `text` names as `url(#id)`, read as `usvg` reads one. A
/// gradient holds nothing that is followed.
fn named<'a, 'input>(text: &str, ids: &Ids<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    text.split("url(")
        .skip(1)
        .filter_map(|rest| {
            let rest = rest.trim_start();
            let quote = rest
                .chars()
                .next()
                .filter(|first| matches!(first, '"' | '\''));
            let Some(quote) = quote else {
                return rest.strip_prefix('#')?.split([' ', ')']).next();
            };
            let id = rest[1..].trim_start().strip_prefix('#')?;
            id.split(quote).next().map(str::trim_end)
        })
        .filter_map(|id| ids.get(id))
        .flatten()
        .copied()
        .filter(|node| !matches!(node.tag_name().name(), "linearGradient" | "radialGradient"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="24" height="24">"#;
    const BOX: &str = r#"x="0" y="0" width="24" height="24""#;
    /// Every way an SVG nests: what each step adds, `#` its number and `~` the
    /// next one's, and what draws the first.
    const CHAINS: [(&str, &str, &str); 9] = [
        (
            "patterns",
            r##"<pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX fill="url(#p~)"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "masks",
            r##"<mask id="p#" maskUnits="userSpaceOnUse" BOX><rect BOX fill="red" mask="url( '#p~' )"/></mask>"##,
            r##"<rect BOX mask="url(#p0)"/>"##,
        ),
        (
            "linked masks",
            r##"<mask id="p#" maskUnits="userSpaceOnUse" BOX mask="url(#p~)"><rect BOX/></mask>"##,
            r##"<rect BOX mask="url(#p0)"/>"##,
        ),
        (
            "clip paths",
            r##"<clipPath id="p#"><rect BOX clip-path="url(#p~)"/></clipPath>"##,
            r##"<rect BOX clip-path="url(#p0)"/>"##,
        ),
        (
            "markers",
            r##"<marker id="p#" markerWidth="9" markerHeight="9"><path d="M0 0H9" stroke="red" style="marker-start:url(#p~)"/></marker>"##,
            r##"<path d="M0 0H9" stroke="red" marker-start="url(#p0)"/>"##,
        ),
        (
            "filter images",
            r##"<filter id="f#"><feImage xlink:href="#p~"/></filter><rect id="p#" BOX filter="url(#f#)"/>"##,
            "",
        ),
        (
            "uses",
            r##"<defs><g id="p#"><use href="#p~"/></g></defs>"##,
            r##"<use href="#p0"/>"##,
        ),
        (
            "styled patterns",
            r##"<style>.c#{fill:url(#p~)}</style><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX class="c#"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "masks of groups",
            r##"<mask id="p#" maskUnits="userSpaceOnUse" BOX><g><g opacity=".5"><g><g><g><rect BOX fill="red" mask="url(#p~)"/><path d="M0 0H9V9"/></g></g></g></g></g></mask>"##,
            r##"<rect BOX mask="url(#p0)"/>"##,
        ),
    ];

    fn chain(steps: usize, step: &str, first: &str) -> String {
        let mut svg = ROOT.to_owned();
        for n in 0..steps {
            let names = step.replace('~', &(n + 1).to_string());
            // `#p1` and `#f1` name an element, `p#` numbers one.
            let own = n.to_string();
            let names = names
                .replace("p#", &format!("p{own}"))
                .replace("f#", &format!("f{own}"))
                .replace("c#", &format!("c{own}"));
            svg.push_str(&names);
        }
        let last = r#"<rect id="pLAST" BOX/>"#.replace("LAST", &steps.to_string());
        svg.push_str(&last);
        svg.push_str(first);
        svg.push_str("</svg>");
        svg.replace("BOX", BOX)
    }

    fn nested(steps: usize, tag: &str) -> String {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let (open, close) = (open.repeat(steps), close.repeat(steps));
        let inside = r#"<rect width="9" height="9"/>a"#;
        format!(r#"{ROOT}<text y="9">{open}{inside}{close}</text>{open}{inside}{close}</svg>"#)
    }

    /// Every kind of nesting, by its number of steps.
    fn kinds() -> impl Iterator<Item = (&'static str, Box<dyn Fn(usize) -> String>)> {
        let chains = CHAINS.into_iter().map(|(name, step, first)| {
            let of: Box<dyn Fn(usize) -> String> = Box::new(move |steps| chain(steps, step, first));
            (name, of)
        });
        let tags = ["g", "svg", "switch", "a", "tspan"];
        chains.chain(tags.into_iter().map(|tag| {
            let of: Box<dyn Fn(usize) -> String> = Box::new(move |steps| nested(steps, tag));
            (tag, of)
        }))
    }

    /// `work` on a stack as large as a builder's.
    fn on_builder<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let thread = std::thread::Builder::new().stack_size(STACK);
        thread.spawn(work).expect("a thread").join().expect("done")
    }

    #[test]
    fn deepest_drawn() {
        on_builder(|| {
            for (name, of) in kinds() {
                // The most steps that are let through.
                let (mut low, mut high) = (0, DEEPEST + 1);
                while high - low > 1 {
                    let steps = (low + high) / 2;
                    if document(&of(steps)).is_some() {
                        low = steps;
                    } else {
                        high = steps;
                    }
                }
                assert!(low >= DEEPEST / 10, "{name} stopped at {low} steps");
                // One that overflows ends the test process here. `usvg` refuses
                // more `<use>` than half as many, by itself.
                let tree = super::super::svg_tree(of(low).as_bytes());
                assert!(tree.is_some() || name == "uses", "{name} was not drawn");
                if let Some((tree, _)) = tree {
                    super::super::price::Price::of(&tree);
                    super::super::render_svg(&tree, 64.0).expect("a render");
                }
            }
        });
    }

    #[test]
    fn deeper_refused() {
        on_builder(|| {
            for (name, of) in kinds() {
                for steps in [DEEPEST, 20 * DEEPEST] {
                    let svg = of(steps);
                    assert!(document(&svg).is_none(), "{name} {steps} deep went through");
                }
            }
        });
    }

    #[test]
    fn tags_counted() {
        let hidden = r#"<?p <a> ?><!-- <a> ' --><a b='>"<' c="/"><![CDATA[<a>]]><a/></a>"#;
        assert_eq!(elements(hidden), 1);
        assert_eq!(elements("<a><b/><b><c></c></b></a><a>"), 3);
        assert_eq!(elements("<a><b"), 1, "a tag that never ends was counted");
        let typed = r#"<!DOCTYPE svg PUBLIC "[>" '<a>' [<!-- ]> --><!ELEMENT a "><!ENTITY b "<c><d/></c>">]><a>&b;</a>"#;
        assert_eq!(elements(typed), 1 + ENTITIES * 3, "an entity's tags");
        let plain = r#"<!DOCTYPE svg [<!ENTITY ns "http://a/">]><a xmlns="&ns;"/>"#;
        assert_eq!(elements(plain), 0);
    }

    #[test]
    fn entities_refused() {
        let deep = "<g>".repeat(DEEPEST) + &"</g>".repeat(DEEPEST);
        let svg = format!(r#"<!DOCTYPE svg [<!ENTITY a "{deep}">]>{ROOT}&a;</svg>"#);
        assert!(
            document(&svg).is_none(),
            "nesting in an entity went through"
        );
        let svg = format!(r#"<!DOCTYPE svg [<!ENTITY a "<g><g/></g>">]>{ROOT}&a;</svg>"#);
        assert!(
            document(&svg).is_some(),
            "an entity with a shape was refused"
        );
    }

    #[test]
    fn levels_followed() {
        let levels = |body: &str| levels(&Document::parse(&format!("{ROOT}{body}</svg>")).unwrap());
        let mask = r#"<mask id="m"><g><g/></g></mask>"#;
        assert_eq!(levels(mask), 4);
        // The group inherits what its parent names, two levels further down.
        assert_eq!(levels(&format!(r#"{mask}<g fill="url(#m)"><g/></g>"#)), 6);
        let shade = r#"<linearGradient id="l"><stop/></linearGradient>"#;
        assert_eq!(levels(&format!(r#"{shade}<g fill="url(#l)"/>"#)), 3);
        // Dropped by `usvg` somewhere, so each is counted whole.
        let looped = r#"<mask id="m"><g mask="url(#m)"/></mask>"#;
        assert_eq!(levels(looped), 5);
        assert_eq!(
            levels(r##"<a href="#m" id="m"/>"##),
            2,
            "a link was followed"
        );
    }
}
