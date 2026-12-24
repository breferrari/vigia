//! How deep an SVG nests, known before `usvg` converts it: `usvg` follows
//! elements and references by recursion, and a stack that runs out ends the
//! process.

use std::collections::{HashMap, HashSet};

use resvg::usvg::roxmltree::{Document, Node, ParsingOptions};

/// The most elements and references one inside the other in an SVG that is
/// drawn. The deepest of 1,929 ordinary files and `resvg`'s own test files has 24.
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
    let mut entities = 0;
    let open = tags(text, &mut |entity| {
        entities = tags(entity, &mut |_| ()).max(entities)
    });
    open + ENTITIES * entities
}

/// The most elements open at once in `text`, each entity declared in it handed
/// to `declared`.
fn tags(text: &str, declared: &mut dyn FnMut(&str)) -> usize {
    let past = |at: usize, end: &str| text[at..].find(end).map(|found| at + found + end.len());
    let (mut open, mut most, mut at) = (0_usize, 0, 0);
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
            let end = unquoted(text, at, b">");
            declared(&text[at + 8..end.unwrap_or(text.len())]);
            end
        } else if rest.starts_with("<!DOCTYPE") {
            // Up to its own declarations, which are read next, or its end.
            unquoted(text, at, b"[>")
        } else if rest.starts_with("<!") {
            past(at, ">")
        } else if rest.starts_with("</") {
            open = open.saturating_sub(1);
            past(at, ">")
        } else {
            let end = unquoted(text, at, b">");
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
    most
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

/// What an element holds: its children, and what its `<use>` stand for.
#[derive(Clone, Copy, Default)]
struct Held {
    /// The most of them one inside the other, this one included.
    height: usize,
    /// Whether one names an element `usvg` follows.
    names: bool,
}

/// How far the walk is with one element.
#[derive(Clone, Copy)]
enum Met {
    Never,
    Open,
    Done(Held),
}

/// The most elements one inside the other as `usvg` meets them, following each
/// reference, or a number above it.
///
/// A way down enters each referenced element once at most: `usvg` drops a
/// reference that closes a loop. It goes on from one only when something in it
/// or around it names another. So the heights of those are added up, and of the
/// others only the highest counts. Which one names which is not worked out: a
/// paint can be inherited, and a style sheet can name it from anywhere.
fn levels(document: &Document<'_>) -> usize {
    let elements = || document.descendants().filter(Node::is_element);
    let count = document.descendants().count();
    let images = elements().any(|node| node.tag_name().name() == "feImage");
    let mut sheets = Vec::new();
    let mut targets = HashMap::new();
    let mut follows = HashSet::new();
    let (mut context, mut inherit) = (false, false);
    let mut words = |text: &str| {
        context |= text.contains("context-");
        inherit |= text.contains("inherit");
    };
    for node in elements() {
        let tag = node.tag_name().name();
        if tag == "style" {
            let texts = node.children().filter(Node::is_text);
            let sheet: String = texts.filter_map(|text| text.text()).collect();
            words(&sheet);
            sheets.push(sheet);
        }
        // A gradient leads nowhere, and a filter only through an image.
        if !matches!(tag, "linearGradient" | "radialGradient") && (images || tag != "filter") {
            follows.extend(ids(node));
        }
        if let Some(id) = node.attribute("id") {
            targets.entry(id).or_insert(node);
        }
        node.attributes().for_each(|held| words(held.value()));
    }

    if sheets.iter().any(|sheet| calls(sheet) > DEEPEST) {
        return usize::MAX;
    }
    let named = |text: &str| naming(text, &follows);
    let mut entered: HashSet<&str> = sheets.iter().flat_map(|sheet| urls(sheet)).collect();
    // What a style sheet says of any element, and of those of one class.
    let mut any = Naming::default();
    let mut classes: HashMap<&str, Naming> = HashMap::new();
    for sheet in &sheets {
        match rules(sheet) {
            Some(rules) => {
                for (class, body) in rules {
                    classes.entry(class).or_default().add(named(body));
                }
            }
            None => any.add(named(sheet)),
        }
    }
    // Whether an element names one that is followed, and whether what one around
    // it names reaches it.
    let mut names = vec![false; count];
    let mut around = vec![false; count];
    for node in elements() {
        let at = node.id().get_usize();
        let template = matches!(node.tag_name().name(), "feImage" | "pattern" | "filter");
        let mut own = any;
        for held in node.attributes() {
            let value = held.value();
            match held.name() {
                "class" => value
                    .split_whitespace()
                    .filter_map(|class| classes.get(class))
                    .for_each(|class| own.add(*class)),
                "href" if template => {
                    let id = fragment(value).filter(|id| follows.contains(id));
                    own.named |= id.is_some();
                    entered.extend(id);
                }
                "clip-path" | "mask" | "filter" => own.named |= named(value).named,
                _ => own.add(named(value)),
            }
            entered.extend(urls(value));
        }
        names[at] = own.named;
        let reaches = own.inherited || (inherit && own.named);
        around[at] |= node.parent().is_some_and(|up| around[up.id().get_usize()]);
        // Its own is in `names`; its children read theirs from here.
        around[at] |= reaches;
    }

    let (held, looped) = held(document, &targets, &names);
    let (mut all, mut highest, mut passed) = (held[0].height, 0, 0);
    for node in
        elements().filter(|node| ids(*node).any(|id| entered.contains(id) && follows.contains(id)))
    {
        let at = node.id().get_usize();
        if held[at].names || around[at] {
            all = all.saturating_add(held[at].height);
            passed += 1;
        } else {
            highest = highest.max(held[at].height);
        }
    }
    all = all.saturating_add(highest);
    if looped && passed > 0 {
        // `usvg` drops a loop of `<use>` or stops at 1024 levels of it, in each
        // element entered.
        return usize::MAX;
    }
    if context {
        // A marker drawn with the paint of its path leads to that paint, and so
        // can be met again inside each one.
        all = all.saturating_mul(passed + 2);
    }
    all
}

/// What each node of `document` holds, by its place in it, and whether a `<use>`
/// stands for something around it.
fn held(
    document: &Document<'_>,
    targets: &HashMap<&str, Node<'_, '_>>,
    names: &[bool],
) -> (Vec<Held>, bool) {
    let content = |node: Node<'_, '_>| {
        let hrefs = node.attributes().filter(|held| held.name() == "href");
        let hrefs = hrefs.filter(|_| node.tag_name().name() == "use");
        let used = hrefs.filter_map(|href| targets.get(fragment(href.value())?));
        let children = node.children().filter(Node::is_element);
        children
            .chain(used.copied())
            .map(|node| node.id())
            .collect::<Vec<_>>()
    };
    let mut looped = false;
    let mut met = vec![Met::Never; names.len()];
    let mut way = vec![(document.root(), content(document.root()), Held::default())];
    while let Some((node, left, inside)) = way.last_mut() {
        let at = node.id().get_usize();
        let Some(&next) = left.last() else {
            met[at] = Met::Done(Held {
                height: inside.height + 1,
                names: inside.names || names[at],
            });
            way.pop();
            continue;
        };
        match met[next.get_usize()] {
            Met::Never => {
                // `next` stays in `left`, to be read again once it is done.
                met[next.get_usize()] = Met::Open;
                let next = document.get_node(next).expect("a node of this document");
                way.push((next, content(next), Held::default()));
                continue;
            }
            Met::Open => looped = true,
            Met::Done(held) => {
                inside.height = inside.height.max(held.height);
                inside.names |= held.names;
            }
        }
        left.pop();
    }
    let held = met.into_iter().map(|met| match met {
        Met::Done(held) => held,
        Met::Never | Met::Open => Held::default(),
    });
    (held.collect(), looped)
}

/// The ids of `node`, whatever their namespace.
pub(super) fn ids<'a>(node: Node<'a, '_>) -> impl Iterator<Item = &'a str> {
    let ids = node.attributes().filter(|held| held.name() == "id");
    ids.map(|id| id.value())
}

/// The id an `href` holds.
pub(super) fn fragment(href: &str) -> Option<&str> {
    href.trim_start().strip_prefix('#')?.split(' ').next()
}

/// The ids `text` names as `url(#id)`, read as `usvg` reads one.
pub(super) fn urls(text: &str) -> impl Iterator<Item = &str> {
    text.split("url(").skip(1).filter_map(|rest| {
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
}

/// The most calls one inside the other that reading and matching a selector of
/// `sheet` takes, or a number above it: one for each `+` in `a+b+c`, and one for
/// each comment. The data of a font is left out, since it is full of `+`.
fn calls(sheet: &str) -> usize {
    let count = |text: &str| text.matches('+').count() + text.matches("/*").count();
    let data = |c: char| c.is_ascii_alphanumeric() || "+/=".contains(c);
    let mut parts = sheet.split(";base64,");
    let first = parts.next().map_or(0, count);
    let rest = parts.map(|part| {
        let after = part.trim_start_matches(data);
        // What ends the data ends no selector.
        let ended = after.starts_with([')', '"', '\'']);
        count(if ended { after } else { part })
    });
    first + rest.sum::<usize>()
}

/// What a piece of style names among the elements that are followed.
#[derive(Clone, Copy, Default)]
struct Naming {
    named: bool,
    /// Whether it may be a paint or a marker, which what is inside inherits.
    inherited: bool,
}

impl Naming {
    fn add(&mut self, other: Self) {
        self.named |= other.named;
        self.inherited |= other.inherited;
    }
}

/// What `text` names, a value or declarations. All but a clip path, a mask or a
/// filter declared plainly is taken as inherited.
fn naming(text: &str, follows: &HashSet<&str>) -> Naming {
    let count = |text| urls(text).filter(|id| follows.contains(id)).count();
    let all = count(text);
    if all == 0 {
        return Naming::default();
    }
    let kept = text.split(';').filter(|declaration| {
        let name = declaration.split(':').next().unwrap_or_default();
        matches!(name.trim(), "clip-path" | "mask" | "filter")
    });
    Naming {
        named: true,
        inherited: !plain(text) || kept.map(count).sum::<usize>() < all,
    }
}

/// Whether the braces and semicolons in `text` are where a style sheet's rules
/// and declarations end: it has no comment, no `!important` and nothing else
/// that hides one, and in quotes or brackets only names.
pub(super) fn plain(text: &str) -> bool {
    let (mut quote, mut bracket) = (None, false);
    let known = text.chars().all(|c| match (quote, c) {
        (Some(open), _) if c == open => {
            quote = None;
            true
        }
        (Some(_), _) => c.is_alphanumeric() || " -_#,.".contains(c),
        (None, '"' | '\'') => {
            quote = Some(c);
            true
        }
        (None, '(' | ')') => {
            let paired = bracket == (c == ')');
            bracket = c == '(';
            paired
        }
        (None, '{' | '}' | ':' | ';') => !bracket,
        (None, _) => c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || ".-_#,%/+".contains(c),
    });
    known && quote.is_none() && !bracket
}

/// The classes `sheet` styles, each with its declarations, when it has no other
/// rule, as drawing programs write one. `None` at anything else.
fn rules(sheet: &str) -> Option<Vec<(&str, &str)>> {
    if !plain(sheet) {
        return None;
    }
    let mut rules = Vec::new();
    for rule in sheet.split('}').filter(|rule| !rule.trim().is_empty()) {
        let (selectors, body) = rule.split_once('{')?;
        for selector in selectors.split(',') {
            let class = selector.trim().strip_prefix('.')?;
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
            if class.is_empty() || !class.chars().all(plain) || body.contains('{') {
                return None;
            }
            rules.push((class, body));
        }
    }
    Some(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="24" height="24">"#;
    const BOX: &str = r#"x="0" y="0" width="24" height="24""#;
    /// Every way an SVG nests: what each step adds, `#` its number and `~` the
    /// next one's, and what draws the first.
    const CHAINS: [(&str, &str, &str); 12] = [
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
            r##"<filter id="f#"><feImage xlink:href="#p~"/></filter><defs><rect id="p#" BOX filter="url(#f#)"/></defs>"##,
            r##"<use href="#p0"/>"##,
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
            // The rectangle takes the paint of the group its pattern is in.
            "inherited patterns",
            r##"<g fill="url(#p~)"><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX/></pattern></g>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "inherited masks",
            r##"<g mask="url(#p~)"><mask id="p#" mask="inherit" maskUnits="userSpaceOnUse" BOX><rect BOX/></mask></g>"##,
            r##"<rect BOX mask="url(#p0)"/>"##,
        ),
        (
            "split names",
            r##"<style>.c#{fill:url(#<!--x-->p~)}</style><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX class="c#"/></pattern>"##,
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
            let mut names = step.replace('~', &(n + 1).to_string());
            for own in ["p", "f", "c"] {
                names = names.replace(&format!("{own}#"), &format!("{own}{n}"));
            }
            svg.push_str(&names);
        }
        svg.push_str(&format!(r#"<rect id="p{steps}" BOX/>"#));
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
                // `usvg` itself refuses more `<use>` than about half as many.
                let steps = if name == "uses" { low / 2 } else { low };
                // One that overflows ends the test process here.
                let tree = super::super::svg_tree(of(steps).as_bytes());
                let (tree, _) = tree.expect(name);
                super::super::price::Price::of(&tree);
                super::super::render_svg(&tree, 64.0).expect("a render");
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
    fn parser_not_reached() {
        // The XML parser alone runs out of a builder's stack on this one.
        let deep = nested(200 * DEEPEST, "g");
        assert!(on_builder(move || document(&deep).is_none()));
    }

    #[test]
    fn tags_counted() {
        let hidden = r#"<?p <a> ?><!-- <a> ' --><a b='>"<' c="/"><![CDATA[<a>]]><a/></a>"#;
        assert_eq!(elements(hidden), 1);
        assert_eq!(elements("<a><b/><b><c></c></b></a><a>"), 3);
        assert_eq!(elements("<a><b"), 1, "a tag that never ends was counted");
        let typed = r#"<!DOCTYPE svg PUBLIC "[>" '<a>' [<!-- ]> --><!ELEMENT a "><!ENTITY b "<c><d/></c>">]><a>&b;</a>"#;
        assert_eq!(elements(typed), 1 + ENTITIES, "an entity's tags");
        let plain = r#"<!DOCTYPE svg [<!ENTITY ns "http://a/">]><a xmlns="&ns;"/>"#;
        assert_eq!(elements(plain), 0);
    }

    #[test]
    fn entities_refused() {
        let held = |inside: &str| {
            document(&format!(
                r#"<!DOCTYPE svg [<!ENTITY a "{inside}">]>{ROOT}&a;</svg>"#
            ))
            .is_some()
        };
        let deep = "<g>".repeat(DEEPEST) + &"</g>".repeat(DEEPEST);
        assert!(!held(&deep), "nesting in an entity went through");
        assert!(held(&"<g/>".repeat(DEEPEST)), "shapes in one were refused");
    }

    #[test]
    fn levels_followed() {
        let levels = |body: &str| levels(&Document::parse(&format!("{ROOT}{body}</svg>")).unwrap());
        // The document, its root, and what is in it.
        let mask = r#"<mask id="m"><g><g/></g></mask>"#;
        assert_eq!(levels(mask), 5);
        let used = format!(r##"{mask}<g mask="url(#m)"/>"##);
        assert_eq!(levels(&used), 5 + 3);
        // It leads nowhere, so many of them are no deeper than one.
        let many = mask.repeat(9) + &used;
        assert_eq!(levels(&many), 5 + 3);
        let shade = r#"<linearGradient id="l"><stop/></linearGradient>"#;
        assert_eq!(levels(&format!(r#"{shade}<g fill="url(#l)"/>"#)), 4);
        let blur = r#"<filter id="f"><feGaussianBlur/></filter>"#;
        assert_eq!(levels(&format!(r#"{blur}<g filter="url(#f)"/>"#)), 4);
        assert_eq!(levels(r##"<a href="#m"/><g id="m"/>"##), 3, "a link");
        let looped = r##"<g id="u"><use href="#u"/></g>"##;
        assert_eq!(levels(looped), 4);
        let chained = format!(r##"{looped}<mask id="m" mask="url(#n)"/><mask id="n"/>"##);
        let chained = format!(r##"{chained}<g mask="url(#m)"/>"##);
        assert!(levels(&chained) > DEEPEST, "a loop beside a chain");
        // Each paint can hold the marker again.
        let marked = r#"<pattern id="p"><path marker-end="url(#m)"/></pattern><marker id="m"><path fill="context-fill"/></marker><path fill="url(#p)"/>"#;
        assert_eq!(levels(marked), (4 + 2 + 2) * 3);
    }

    #[test]
    fn exports_drawn() {
        // As a drawing program writes a page of clipped shapes.
        let body = (0..2000)
            .map(|n| {
                format!(
                    r##"<style>.c{n},.d{n}{{clip-path:url(#p{n});}}</style><defs><rect id="r{n}"/></defs><clipPath id="p{n}"><use xlink:href="#r{n}"/></clipPath><g class="c{n}"><path/></g>"##
                )
            })
            .collect::<String>();
        // All of it inside one clipped group, which the clips do not inherit.
        let clipped = |style: &str| {
            let sheet = format!("<style>.top{{{style}}}</style><g class='top'>");
            let plain = format!(r#"<g style="{style}">"#);
            let drawn = [sheet, plain]
                .map(|top| document(&format!("{ROOT}{top}{body}</g></svg>")).is_some());
            assert_eq!(drawn[0], drawn[1], "{style} read two ways");
            drawn[0]
        };
        assert!(clipped("fill:#fff;clip-path:url(#p0)"));
        assert!(clipped("clip-path:url('#p0');font-family:'My Font, Bold'"));
        for paint in [
            "fill:url(#p0)",
            "/*;mask:*/fill:url(#p0)",
            "mask:url(#p0)!important fill:url(#p0)",
        ] {
            assert!(!clipped(paint), "{paint} is inherited");
        }
    }

    #[test]
    fn sheets_read_apart() {
        let deep = "<g>".repeat(DEEPEST / 3);
        let shut = "</g>".repeat(DEEPEST / 3);
        let chain = |sheets: &str| {
            document(&format!(
                r#"{ROOT}{sheets}<pattern id="p">{deep}<circle/>{shut}</pattern><pattern id="q">{deep}<path/>{shut}</pattern><rect fill="url(#p)"/></svg>"#
            ))
            .is_some()
        };
        let classes = "<style>.a{fill:url(#q)}</style>";
        assert!(chain(classes), "no element has the class");
        // Together they read as a rule for a class.
        let tag = "<style>.</style><style>circle{fill:url(#q)}</style>";
        assert!(!chain(tag), "a rule for a tag was missed");
        for hidden in ["/*}.z{*/", "x:'}.z{';", r#"x:"}.z{";"#, "x:f(}.z{);"] {
            let sheet = format!("<style>.a{{{hidden}fill:url(#q)}}</style>");
            let classed = chain(&sheet.replace(".a", ".b"));
            assert!(!classed, "{hidden} hid whose rule it is");
        }
    }

    #[test]
    fn calls_limited() {
        let drawn = |sheet: &str, count: usize| {
            let styled = format!("<style>{sheet}{{fill:red}}</style>");
            let svg = format!("{ROOT}{styled}{}<rect BOX/></svg>", "<g/>".repeat(count));
            let svg = svg.replace("BOX", BOX);
            on_builder(move || super::super::svg_tree(svg.as_bytes()).is_some())
        };
        let chain = |count: usize| "g+".repeat(count) + "rect";
        assert!(drawn(&chain(DEEPEST), DEEPEST), "the most let through");
        assert!(!drawn(&chain(500 * DEEPEST), 500 * DEEPEST));
        let hidden = format!("@i url(data:;base64,{}", chain(2 * DEEPEST));
        assert!(!drawn(&hidden, 2 * DEEPEST), "a selector passed for data");
        let noted = |count: usize| format!("g{}", "/**/".repeat(count));
        assert!(drawn(&noted(DEEPEST), 1));
        assert!(!drawn(&noted(500 * DEEPEST), 1));
        let font = "Ab+/".repeat(2 * DEEPEST);
        let face = format!("@font-face{{src:url(data:a/b;base64,{font}==)}}g");
        assert!(drawn(&face, 1), "a font was refused");
    }

    #[test]
    fn same_ids_bounded() {
        let body = r##"<rect id="x" fill="url(#x)"/>"##.repeat(50_000);
        let long = format!(r#"<g fill="{}"/>"#, "url(#x)".repeat(50_000));
        let began = std::time::Instant::now();
        assert!(document(&format!("{ROOT}{body}{long}</svg>")).is_none());
        let took = began.elapsed();
        assert!(took.as_secs() < 10, "a document of one id took {took:?}");
    }
}
