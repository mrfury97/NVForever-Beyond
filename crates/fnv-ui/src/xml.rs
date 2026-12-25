//! A forgiving reader for the menu files' XML (docs/spec-notes/menu-xml.md §1).
//!
//! The game's own files are not well-formed XML [observed: 43 of the 126 files under
//! `menus\` fail a strict parser]: entities are used that no file declares (`&true;`,
//! `&-sInventoryItems;`), a file may hold several top-level elements (the prefabs are
//! fragments), end tags may not match, and one attribute is missing its opening quote.
//! So this reader never fails: it builds what it can and lists what it had to mend.

/// One piece of an element's content.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    /// Text as written, with the predefined entities (`&amp;` …, `&#N;`) decoded.
    Text(String),
    /// A named entity the reader does not know, `&name;`, kept by name (without `&`
    /// and `;`). The menu files' constants (`&true;`, `&center;`) and game-setting
    /// strings (`&-sName;`) are these.
    Entity(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    /// The tag as written; compare with [`Element::is`].
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// The 1-based line the start tag is on.
    pub line: u32,
}

impl Element {
    /// Whether the tag is `name`, ignoring case.
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// An attribute's value, its name compared without case.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// The element children.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }
}

/// What a file read into.
#[derive(Clone, Debug, Default)]
pub struct Doc {
    /// The top-level nodes (a menu file has one `<menu>`, a prefab several).
    pub nodes: Vec<Node>,
    /// What the reader mended, one line each, with the line number.
    pub warnings: Vec<String>,
}

/// Bytes of a menu file as text: UTF-8 when it is, else 8-bit text in this run's code
/// page (`fnv_util::text`, #1439) [hypothesis: the files are 8-bit Windows text in the
/// install's code page; every vanilla English one is ASCII].
pub fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => fnv_util::text::decode(bytes),
    }
}

/// A character of a tag's or an attribute's name. `+` too, which XML does not allow but the
/// game's reader evidently does [observed: Vanilla UI Plus names traits `_VUI+Fade`,
/// `_VUI+OverwriteVerify`, `_VUI+brightness` and reads them back by those names; cut at the
/// `+` they all became one `_VUI`, its self-check failed and showed its "installation
/// error" text, and its option titles lost their brightness, #2298].
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '+')
}

/// How many elements may be open inside one another. The trees this reader builds are
/// walked by functions that call themselves once per level (and dropped the same way), so
/// a file with tens of thousands of nested start tags would overflow the stack (#3156).
/// [hypothesis: far beyond any real menu; the limit is NVForever's own, the original's
/// is not known.]
pub const MAX_DEPTH: usize = 256;

/// Reads `src`; never fails.
pub fn parse(src: &str) -> Doc {
    let chars: Vec<char> = src.chars().collect();
    let mut p = Parser { s: &chars, i: 0, line: 1, warnings: Vec::new() };
    // The open elements; the bottom one is the document.
    let mut stack: Vec<Element> = vec![Element::default()];
    // How many elements past `MAX_DEPTH` are open; they and what is in them are left out.
    let mut too_deep = 0usize;
    while p.i < chars.len() {
        if p.peek_str("<!--") {
            let line = p.line;
            p.advance(4);
            if !p.skip_past("-->") {
                p.warn(line, "comment not closed");
            }
        } else if p.peek_str("<![CDATA[") {
            p.advance(9);
            let start = p.i;
            let line = p.line;
            let closed = p.skip_past("]]>");
            let end = if closed { p.i - 3 } else { p.i };
            if !closed {
                p.warn(line, "CDATA not closed");
            }
            if too_deep == 0 {
                let text: String = chars[start..end].iter().collect();
                push_text(&mut stack, text);
            }
        } else if p.peek_str("<?") || p.peek_str("<!") {
            p.advance(2);
            p.skip_past(">");
        } else if p.peek_str("</") {
            let line = p.line;
            p.advance(2);
            let name = p.take_while(name_char);
            p.skip_past(">");
            if too_deep > 0 {
                too_deep -= 1;
            } else {
                close(&mut stack, &name, line, &mut p.warnings);
            }
        } else if p.peek() == Some('<') && p.peek_at(1).is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
            let line = p.line;
            p.advance(1);
            let name = p.take_while(name_char);
            let (attrs, empty) = p.attributes(line, &name);
            let el = Element { name, attrs, children: Vec::new(), line };
            let missing_slash_at = if too_deep == 0
                && !empty
                && el.attrs.is_empty()
                && !is_container(&el.name)
                && !el.is("include")
                && !is_operator(&el.name)
            {
                open_trait_for_missing_slash(&stack, &el.name)
            } else {
                None
            };
            if too_deep > 0 {
                too_deep += usize::from(!empty);
            } else if let Some(at) = missing_slash_at {
                close_missing_slash(&mut stack, at, &el.name, line, &mut p.warnings);
            } else if !empty && stack.len() > MAX_DEPTH {
                p.warn(line, &format!("<{}> is nested more than {MAX_DEPTH} deep; left out with what is in it", el.name));
                too_deep = 1;
            } else if empty {
                stack.last_mut().unwrap().children.push(Node::Element(el));
            } else {
                stack.push(el);
            }
        } else {
            // Text up to the next tag; a `<` that starts no tag is text.
            let start = p.i;
            p.advance(1);
            while p.i < chars.len() {
                let c = chars[p.i];
                if c == '<' && p.peek_at(1).is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '_' | '/' | '!' | '?')) {
                    break;
                }
                p.advance(1);
            }
            if too_deep == 0 {
                let raw: String = chars[start..p.i].iter().collect();
                push_content(&mut stack, &raw);
            }
        }
    }
    while stack.len() > 1 {
        let mut el = stack.pop().unwrap();
        p.warnings.push(format!("line {}: <{}> not closed at the end of the file", el.line, el.name));
        let mut hoisted = if !is_container(&el.name) && !el.is("include") {
            take_trailing_non_operators(&mut el)
        } else {
            Vec::new()
        };
        hoisted.extend(take_traits_out_of_tile_operator(&stack, &mut el, &mut p.warnings));
        let parent = stack.last_mut().unwrap();
        parent.children.push(Node::Element(el));
        parent.children.extend(hoisted);
    }
    Doc { nodes: stack.pop().unwrap().children, warnings: p.warnings }
}

fn is_container(name: &str) -> bool {
    crate::tree::TILE_KINDS.iter().any(|k| name.eq_ignore_ascii_case(k)) || name.eq_ignore_ascii_case("template")
}

fn is_operator(name: &str) -> bool {
    crate::expr::OpKind::from_tag(name).is_some()
}

fn has_non_blank_nodes(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(t) => !t.trim().is_empty(),
        Node::Entity(_) | Node::Element(_) => true,
    })
}

/// Finds an open trait on `stack` with the same name as a repeated attributeless start
/// tag `<T>` when only operators (if any) are open inside it and the trait already holds
/// non-blank content [hypothesis: menu XML prefabs sometimes omit `/` on a closing trait
/// tag (`<height><copy .../><height>`), and closing the open trait keeps subsequent
/// traits and child tiles on the enclosing tile; menu-xml.md §1.1].
fn open_trait_for_missing_slash(stack: &[Element], name: &str) -> Option<usize> {
    for k in (1..stack.len()).rev() {
        let open = &stack[k];
        if open.name.eq_ignore_ascii_case(name) {
            let parent_is_container = k == 1 || is_container(&stack[k - 1].name);
            return (parent_is_container && has_non_blank_nodes(&open.children)).then_some(k);
        }
        if !is_operator(&open.name) {
            return None;
        }
    }
    None
}

fn close_missing_slash(stack: &mut Vec<Element>, at: usize, name: &str, line: u32, warnings: &mut Vec<String>) {
    while stack.len() > at {
        let el = stack.pop().unwrap();
        if stack.len() == at {
            warnings.push(format!("line {line}: <{name}> closes open <{}> (line {}); missing '/'", el.name, el.line));
        } else {
            warnings.push(format!("line {line}: <{}> (line {}) closed by <{name}>", el.name, el.line));
        }
        stack.last_mut().unwrap().children.push(Node::Element(el));
    }
}

/// Detaches contiguous trailing non-operator elements from an implicitly closed trait or
/// operator element when non-blank content precedes them [hypothesis: when an author omits
/// `</trait>` before a following sibling trait, tile, include or template inside a tile,
/// hoisting those trailing elements preserves them on the enclosing tile; menu-xml.md §1.1].
fn take_trailing_non_operators(el: &mut Element) -> Vec<Node> {
    let mut cut = el.children.len();
    let mut saw_element = false;
    for (idx, node) in el.children.iter().enumerate().rev() {
        match node {
            Node::Text(t) if t.trim().is_empty() => {}
            Node::Element(child) if !is_operator(&child.name) => {
                cut = idx;
                saw_element = true;
            }
            _ => break,
        }
    }
    if !saw_element || !has_non_blank_nodes(&el.children[..cut]) {
        return Vec::new();
    }
    el.children.split_off(cut).into_iter().filter(|n| matches!(n, Node::Element(_))).collect()
}

/// Detaches the non-operator elements (traits, tiles, includes, templates) written inside
/// an operator element that stands directly in a tile (or at the top of a prefab, which is
/// a tile's content) rather than inside a trait, so they are kept on that tile, with a
/// warning each [hypothesis: an operator only means something inside a trait, so an
/// element such an operator holds is the author's sibling trait or tile, not a term; a
/// player's Kill Feed (ESPless) `combatlog.xml` puts a `<_KF_Attacker>` inside a tile-level
/// `<add>` in each of its ten feed rows, #9042; what the original does with it is not
/// known (observer check 9042-trait-in-tile-level-operator); menu-xml.md §1.1]. The operator itself stays as it was.
fn take_traits_out_of_tile_operator(stack: &[Element], el: &mut Element, warnings: &mut Vec<String>) -> Vec<Node> {
    let parent_is_tile = stack.len() == 1 || stack.last().is_some_and(|p| is_container(&p.name));
    if !parent_is_tile || !is_operator(&el.name) || !el.children.iter().any(|n| matches!(n, Node::Element(c) if !is_operator(&c.name))) {
        return Vec::new();
    }
    let (kept, out): (Vec<Node>, Vec<Node>) =
        std::mem::take(&mut el.children).into_iter().partition(|n| !matches!(n, Node::Element(c) if !is_operator(&c.name)));
    el.children = kept;
    for n in &out {
        if let Node::Element(c) = n {
            warnings.push(format!(
                "line {}: <{}> inside <{}> (line {}), which stands in no trait; kept on the enclosing tile",
                c.line, c.name, el.name, el.line
            ));
        }
    }
    out
}

/// Whether an open `<hotrect>` and closing `</rect>` (or `<rect>` and `</hotrect>`) form
/// a mismatched rect-family container pair [observed: Fallout: New Vegas 1.4.0.525 +
/// xNVSE 6.4.9 + UI Organizer 230 / vanilla XML parser, 2026-11-24, `GSDocMitchellHouse`
/// (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only
/// `PrintToConsole` probe; zero writes to game install or Saves),
/// `w4h_01_quest_added_button2_parent` (`tools/capture/nvse/catalogs/wave4h_reconcile.json`,
/// #3802):
/// `PROBE|w4h_01_quest_added_button2_parent|hotrect_rect(ld=1,b1=11,b2Main=22,b2B1=-999,b2Menu=-999)|rect_hotrect(ld=1,in=33,sibMain=44,sibIn=-999,sibMenu=-999)`;
/// zero DLL, PDB, or third-party source consulted — closing `<hotrect>` with `</rect>`
/// (as in vanilla `quest_added.xml`) closes the inner `<hotrect>` and keeps `Button2`
/// parented under `MainRect`, and `<rect>` closed with `</hotrect>` behaves symmetrically;
/// menu-xml.md §1.1].
fn is_rect_pair(open: &str, close: &str) -> bool {
    (open.eq_ignore_ascii_case("hotrect") && close.eq_ignore_ascii_case("rect"))
        || (open.eq_ignore_ascii_case("rect") && close.eq_ignore_ascii_case("hotrect"))
}

/// An end tag closes the innermost open element of the name it gives (and those opened
/// inside it), treating `<hotrect>`/`</rect>` and `<rect>`/`</hotrect>` as matching
/// rect-family containers [observed: `w4h_01_quest_added_button2_parent`, #3802,
/// menu-xml.md §1.1] so a typo'd `</rect>` on an inner `<hotrect>` does not pop out
/// to an enclosing `<rect>`; when none of that name is open, it closes the innermost open
/// element whatever its name; with nothing open it is dropped [hypothesis for non-rect
/// mismatches, from what works in the original: MCM runs with both `<_KeyInut>` …
/// `</_KeyInput>` and a `<_target>` whose `<onlyif>` is never closed (ModListRect.xml).
/// Observer check: menu-xml.md §8].
///
/// Except that a stray end tag whose name is no tile kind (nor `template`) never closes a
/// tile: when none of its name is open and the innermost open element is a tile, it is
/// dropped [hypothesis, from what works in the original: "Pip-Boy - True Condition"'s
/// `TrueCondition\ConditionLabel.xml` closes its `<x>` twice (lines 19 and 20) inside
/// `<text name="ConditionLabel">` and its `<y>`, `<visible>`, `<font>`, `<zoom>`,
/// `<depth>` follow; with the same mods the original shows one condition value in the
/// CND box [observed: owner's report, Pip-Boy inventory]. Letting `</x>` close the
/// `<text>` instead made those traits the injected-into `ConditionInfo`'s (its `y` among
/// them, so the whole CND card moved up over the CHC card) and left the label without
/// them. In the whole Nuclear Sunset load order this is the only tile a trait's end tag
/// closed [observed: log nvforever-20261210-131320-10248.log, every other mended tile
/// is a `<hotrect>`/`</rect>` pair]].
fn close(stack: &mut Vec<Element>, name: &str, line: u32, warnings: &mut Vec<String>) {
    if stack.len() == 1 {
        warnings.push(format!("line {line}: </{name}> closes nothing open; dropped"));
        return;
    }
    let named = (1..stack.len()).rev().find(|&k| stack[k].name.eq_ignore_ascii_case(name) || is_rect_pair(&stack[k].name, name));
    let innermost = &stack[stack.len() - 1];
    if named.is_none() && is_container(&innermost.name) && !is_container(name) {
        warnings.push(format!("line {line}: </{name}> closes nothing open inside <{}> (line {}); dropped", innermost.name, innermost.line));
        return;
    }
    let at = named.unwrap_or(stack.len() - 1);
    let closing_enclosing_container = at < stack.len() - 1 && is_container(&stack[at].name);
    while stack.len() > at {
        let mut el = stack.pop().unwrap();
        let implicit = stack.len() > at;
        if !el.name.eq_ignore_ascii_case(name) {
            warnings.push(format!("line {line}: <{}> (line {}) closed by </{name}>", el.name, el.line));
        }
        let mut hoisted = if implicit && closing_enclosing_container && !is_container(&el.name) && !el.is("include") {
            take_trailing_non_operators(&mut el)
        } else {
            Vec::new()
        };
        hoisted.extend(take_traits_out_of_tile_operator(stack, &mut el, warnings));
        let parent = stack.last_mut().unwrap();
        parent.children.push(Node::Element(el));
        parent.children.extend(hoisted);
    }
}

fn push_text(stack: &mut [Element], text: String) {
    let top = stack.last_mut().unwrap();
    if let Some(Node::Text(t)) = top.children.last_mut() {
        t.push_str(&text);
    } else {
        top.children.push(Node::Text(text));
    }
}

/// Text with entities: the predefined ones decoded into the text, the others kept as
/// [`Node::Entity`].
fn push_content(stack: &mut [Element], raw: &str) {
    let mut text = String::new();
    let mut rest = raw;
    while let Some(k) = rest.find('&') {
        text.push_str(&rest[..k]);
        let after = &rest[k + 1..];
        let len = after.find(|c: char| !(name_char(c) || c == '#')).unwrap_or(after.len());
        if len > 0 && after[len..].starts_with(';') {
            let name = &after[..len];
            match predefined(name) {
                Some(c) => text.push(c),
                None => {
                    if !text.is_empty() {
                        push_text(stack, std::mem::take(&mut text));
                    }
                    stack.last_mut().unwrap().children.push(Node::Entity(name.to_string()));
                }
            }
            rest = &after[len + 1..];
        } else {
            text.push('&');
            rest = after;
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        push_text(stack, text);
    }
}

fn predefined(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let n = name.strip_prefix('#')?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(v)?
        }
    })
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
    line: u32,
    warnings: Vec<String>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn peek_at(&self, k: usize) -> Option<char> {
        self.s.get(self.i + k).copied()
    }

    fn peek_str(&self, t: &str) -> bool {
        t.chars().enumerate().all(|(k, c)| self.peek_at(k) == Some(c))
    }

    fn advance(&mut self, n: usize) {
        for _ in 0..n {
            if self.peek() == Some('\n') {
                self.line += 1;
            }
            if self.i < self.s.len() {
                self.i += 1;
            }
        }
    }

    /// Moves past the next `t`; false (at the end) when there is none.
    fn skip_past(&mut self, t: &str) -> bool {
        while self.i < self.s.len() {
            if self.peek_str(t) {
                self.advance(t.chars().count());
                return true;
            }
            self.advance(1);
        }
        false
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let start = self.i;
        while self.peek().is_some_and(&f) {
            self.advance(1);
        }
        self.s[start..self.i].iter().collect()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.advance(1);
        }
    }

    fn warn(&mut self, line: u32, what: &str) {
        self.warnings.push(format!("line {line}: {what}"));
    }

    fn peek_name_at(&self, offset: usize) -> String {
        let mut k = offset;
        let mut out = String::new();
        while let Some(c) = self.peek_at(k) {
            if !name_char(c) {
                break;
            }
            out.push(c);
            k += 1;
        }
        out
    }

    /// The attributes up to the tag's `>`; true when it ends `/>`.
    fn attributes(&mut self, line: u32, tag: &str) -> (Vec<(String, String)>, bool) {
        let mut attrs = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None => {
                    self.warn(line, "tag not closed at the end of the file");
                    return (attrs, true);
                }
                Some('>') => {
                    self.advance(1);
                    return (attrs, false);
                }
                Some('/') if self.peek_at(1) == Some('>') => {
                    self.advance(2);
                    return (attrs, true);
                }
                // A start tag cut short by the next tag:
                // - When immediately followed by its own end tag (`<systemcolor</systemcolor>`
                //   in two vanilla files [observed]), end open so the end tag closes it.
                // - When followed by a different start tag or an enclosing end tag, end empty
                //   (self-closed) so following sibling traits/tiles are not swallowed [hypothesis].
                Some('<') => {
                    self.warn(line, "tag cut short by the next one");
                    let own_close = self.peek_str("</") && self.peek_name_at(2).eq_ignore_ascii_case(tag);
                    return (attrs, !own_close);
                }
                Some(c) if name_char(c) => {
                    let name = self.take_while(name_char);
                    self.skip_space();
                    let value = if self.peek() == Some('=') {
                        self.advance(1);
                        self.skip_space();
                        self.attr_value(line, &name)
                    } else {
                        String::new()
                    };
                    attrs.push((name, value));
                }
                Some(_) => self.advance(1),
            }
        }
    }

    fn attr_value(&mut self, line: u32, name: &str) -> String {
        match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.advance(1);
                let v = self.take_while(|c| c != q);
                self.advance(1);
                v
            }
            _ => {
                // Unquoted (or missing its opening quote): up to a space or the tag's end,
                // a stray closing quote dropped.
                let v = self.take_while(|c| !c.is_whitespace() && c != '>' && c != '/');
                self.warn(line, &format!("attribute {name} not quoted"));
                v.trim_matches(['"', '\'']).to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(n: &Node) -> &Element {
        match n {
            Node::Element(e) => e,
            other => panic!("not an element: {other:?}"),
        }
    }

    #[test]
    fn fragments_entities_and_comments() {
        let d = parse("<!-- head -->\n<a> 1 </a>\n<b x=\"p()\">&true; and &amp; &-sName;</b>");
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        let els: Vec<_> = d.nodes.iter().filter(|n| matches!(n, Node::Element(_))).map(el).collect();
        assert_eq!(els.len(), 2);
        assert_eq!(els[0].children, vec![Node::Text(" 1 ".into())]);
        assert_eq!(els[1].attr("X"), Some("p()"));
        assert_eq!(
            els[1].children,
            vec![Node::Entity("true".into()), Node::Text(" and & ".into()), Node::Entity("-sName".into())]
        );
        assert_eq!(els[1].line, 3);
    }

    #[test]
    fn mends_stray_and_mismatched_end_tags() {
        // `</Bx>` (no such open) closes `<b>`; `</a>` closes the unclosed `<onlyif>` and
        // the `<a>` it is in; `</x>` closes nothing.
        let d = parse("<rect><b>1</Bx><a><onlyif>2</a><c/></rect></x><text>");
        let r = el(&d.nodes[0]);
        assert!(r.is("RECT"));
        let names: Vec<_> = r.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "c"]);
        assert!(el(&el(&r.children[1]).children[0]).is("onlyif"));
        assert_eq!(d.warnings.len(), 4, "{:?}", d.warnings);
        assert!(el(&d.nodes[1]).is("text"));
    }

    #[test]
    fn attribute_missing_its_opening_quote() {
        let d = parse("<rect name=item_parent\"><copy src='me()' trait=\"x\"/></rect>");
        let r = el(&d.nodes[0]);
        assert_eq!(r.attr("name"), Some("item_parent"));
        let c = el(&r.children[0]);
        assert_eq!(c.attr("src"), Some("me()"));
        assert_eq!(d.warnings.len(), 1);
    }

    #[test]
    fn a_start_tag_cut_short() {
        let d = parse("<image><systemcolor</systemcolor><locus>1</locus></image>");
        let i = el(&d.nodes[0]);
        let names: Vec<_> = i.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["systemcolor", "locus"]);
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
    }

    #[test]
    fn nesting_stops_at_the_cap() {
        // 100,000 nested start tags, none closed: the tree is built, walked and dropped
        // without running out of stack (#3156).
        let deep = "<a>".repeat(100_000);
        let d = parse(&deep);
        let mut depth = 0;
        let mut at = el(&d.nodes[0]);
        while let Some(inner) = at.elements().next() {
            depth += 1;
            at = inner;
        }
        assert_eq!(depth + 1, MAX_DEPTH);
        assert!(d.warnings.iter().any(|w| w.contains("nested more than 256 deep")), "{:?}", &d.warnings[..2]);
        assert_eq!(d.clone().nodes, d.nodes);
        // What is past the cap is left out whole, and the file reads on after it.
        let src = format!("{}<deep><x/>text</deep><kept/>{}<after/>", "<a>".repeat(MAX_DEPTH), "</a>".repeat(MAX_DEPTH));
        let d = parse(&src);
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        assert_eq!(d.nodes.len(), 2);
        assert!(el(&d.nodes[1]).is("after"));
        let mut at = el(&d.nodes[0]);
        for _ in 1..MAX_DEPTH {
            at = at.elements().next().unwrap();
        }
        assert_eq!(at.children.len(), 1);
        assert!(at.elements().next().unwrap().is("kept"));
    }

    #[test]
    fn a_lone_less_than_is_text() {
        let d = parse("<a> 1 < 2 &unknown </a>");
        assert_eq!(el(&d.nodes[0]).children, vec![Node::Text(" 1 < 2 &unknown ".into())]);
    }

    #[test]
    fn latin1_fallback() {
        assert_eq!(decode(&[b'a', 0xE9]), "a\u{e9}");
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'x']), "x");
    }

    #[test]
    fn missing_slash_on_repeated_trait_closes_and_preserves_siblings() {
        // Synthetic control: repeated attributeless trait start tags `<_offset> 20 <_offset>`
        // and `<height><copy .../><height>` close the open trait instead of swallowing
        // subsequent traits and child tiles.
        let src = r#"<rect name="Panel">
            <_offset> 20 <_offset>
            <height><copy src="screen()" trait="height"/><height>
            <x> 12 </x>
            <text name="Label"><string>ok</string></text>
        </rect>"#;
        let d = parse(src);
        let r = el(&d.nodes[0]);
        let names: Vec<_> = r.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["_offset", "height", "x", "text"]);
        assert_eq!(el(&r.children[1]).children, vec![Node::Text(" 20 ".into())]);
        assert!(d.warnings.iter().any(|w| w.contains("<_offset> closes open <_offset>") && w.contains("missing '/'")), "{:?}", d.warnings);
        assert!(d.warnings.iter().any(|w| w.contains("<height> closes open <height>") && w.contains("missing '/'")), "{:?}", d.warnings);
    }

    #[test]
    fn unclosed_trait_hoists_trailing_sibling_traits_and_tiles_on_container_close() {
        // Synthetic control: omitted `</alpha>` before `<brightness>` and a child tile
        // hoists those non-operator siblings onto the enclosing container without
        // disturbing explicitly closed traits that contain unknown operator tags.
        let src = r#"<image name="Gauge">
            <alpha>
                <copy> 0 </copy>
                <add> 128 </add>
                <brightness> 200 </brightness>
                <rect name="Child"><x> 4 </x></rect>
        </image>
        <rect name="Explicit">
            <_flag><copy> 1 </copy><unknown_op> 2 </unknown_op></_flag>
        </rect>"#;
        let d = parse(src);
        let els: Vec<_> = d.nodes.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        }).collect();
        let img = els[0];
        let img_names: Vec<_> = img.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(img_names, ["alpha", "brightness", "rect"]);
        let alpha_ops: Vec<_> = img.elements().next().unwrap().elements().map(|e| e.name.as_str()).collect();
        assert_eq!(alpha_ops, ["copy", "add"]);
        // Explicitly closed trait retains unknown inner tag for ops_of to warn on as before.
        let explicit_flag = els[1].elements().next().unwrap();
        let flag_kids: Vec<_> = explicit_flag.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(flag_kids, ["copy", "unknown_op"]);
    }

    #[test]
    fn unclosed_chained_traits_and_eof_fragment_hoist_without_affecting_nested_operators() {
        let chained = r#"<rect name="Box"><alpha> 120 <brightness> 240 <width> 64 </width></rect>"#;
        let d = parse(chained);
        let r = el(&d.nodes[0]);
        let names: Vec<_> = r.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["alpha", "brightness", "width"]);
        // Top-level prefab fragment closed at EOF.
        let eof = r#"<alpha> 90 <brightness> 180 </brightness>"#;
        let d2 = parse(eof);
        let top_names: Vec<_> = d2.nodes.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e.name.as_str()),
            _ => None,
        }).collect();
        assert_eq!(top_names, ["alpha", "brightness"]);
        // Nested operators of the same name are untouched by missing-slash closing.
        let nested_op = r#"<rect name="Calc"><x><add> 1 <add> 2 </add></add></x></rect>"#;
        let d3 = parse(nested_op);
        assert!(d3.warnings.is_empty(), "{:?}", d3.warnings);
    }

    #[test]
    fn rect_and_hotrect_mismatched_end_tags_keep_enclosing_containers_intact() {
        // Synthetic control mirroring `quest_added.xml`: two `<hotrect>` buttons inside an
        // enclosing `<rect>` closed by `</rect>` must close each `<hotrect>`, not pop the
        // enclosing `<rect>` and leave `<menu>` closed prematurely.
        let src = r#"<menu name="GenericDialog">
            <rect name="MainRect">
                <hotrect name="Button1"><x>10</x></rect>
                <hotrect name="Button2"><alpha>100<x>20</x></rect>
            </rect>
        </menu>"#;
        let d = parse(src);
        let menu = el(&d.nodes[0]);
        assert!(menu.is("menu"));
        let top_children: Vec<_> = menu.elements().map(|e| e.attr("name").unwrap_or("")).collect();
        assert_eq!(top_children, ["MainRect"]);
        let main = menu.elements().next().unwrap();
        let buttons: Vec<_> = main.elements().map(|e| (e.name.as_str(), e.attr("name").unwrap_or(""))).collect();
        assert_eq!(buttons, [("hotrect", "Button1"), ("hotrect", "Button2")]);
        // Unclosed `<alpha>` inside Button2 hoisted sibling `<x>` onto Button2 when `</rect>` closed `<hotrect>`.
        let btn2 = main.elements().nth(1).unwrap();
        let btn2_traits: Vec<_> = btn2.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(btn2_traits, ["alpha", "x"]);
        assert_eq!(d.warnings.len(), 3, "{:?}", d.warnings);
        assert!(d.warnings.iter().all(|w| !w.contains("<menu>") && !w.contains("closes nothing open")), "{:?}", d.warnings);

        // Symmetric case: `<rect>` inside `<hotrect>` closed by `</hotrect>` keeps outer `<hotrect>` open.
        let sym = r#"<hotrect name="List"><rect name="Row1"><x>1</x></hotrect><rect name="Row2"><x>2</x></rect></hotrect>"#;
        let d2 = parse(sym);
        let list = el(&d2.nodes[0]);
        let rows: Vec<_> = list.elements().map(|e| e.attr("name").unwrap_or("")).collect();
        assert_eq!(rows, ["Row1", "Row2"]);
        assert_eq!(d2.warnings.len(), 1, "{:?}", d2.warnings);
    }

    #[test]
    fn truncated_start_tag_before_sibling_or_parent_end_does_not_swallow_siblings() {
        // Cut short before own end tag (`<systemcolor</systemcolor>`): stays open for its own end tag.
        let own = parse("<image><systemcolor</systemcolor><locus>1</locus></image>");
        let img = el(&own.nodes[0]);
        assert_eq!(img.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["systemcolor", "locus"]);
        assert_eq!(own.warnings.len(), 1, "{:?}", own.warnings);

        // Cut short before a different start tag: self-closes so `<locus>` stays a sibling.
        let sib = parse("<image><systemcolor\n<locus>1</locus></image>");
        let img2 = el(&sib.nodes[0]);
        assert_eq!(img2.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["systemcolor", "locus"]);
        assert_eq!(sib.warnings.len(), 1, "{:?}", sib.warnings);

        // Cut short right before the parent's closing tag: self-closes without clobbering `</image>`.
        let end = parse("<image><systemcolor</image>");
        let img3 = el(&end.nodes[0]);
        assert_eq!(img3.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["systemcolor"]);
        assert_eq!(end.warnings.len(), 1, "{:?}", end.warnings);
    }

    #[test]
    fn a_trait_end_tag_written_twice_does_not_close_the_tile() {
        // Reduced from the shape of True Condition's `ConditionLabel.xml` (a prefab
        // fragment UIO injects into `ConditionInfo`): `</x>` twice, then more traits.
        // The second `</x>` must not close `<text>`, or `y`, `visible` and `depth` land
        // on the tile the fragment is included into and move that card.
        let src = r#"<!-- label -->
<text name="ConditionLabel">
	<string> <copy src="parent" trait="user5" /> </string>
	<x>
		<copy src="sibling(ConditionMeter)" trait="x"/>
		<sub> <copy src="sibling(ConditionMeter)" trait="width"/> </sub>
	</x>
	</x>
	<y> <copy src="sibling(ConditionMeter)" trait="y"/> <add> 2 </add> </y>
	<font> <copy src="parent" trait="font" /> </font>
	<visible> <copy src="parent" trait="visible"/> </visible>
	<zoom> 80 </zoom>
	<depth> 20 </depth>
</text>"#;
        let d = parse(src);
        let tops: Vec<_> = d.nodes.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e.name.as_str()),
            _ => None,
        }).collect();
        assert_eq!(tops, ["text"], "nothing may spill out of the tile: {:?}", d.warnings);
        let label = d.nodes.iter().find_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        }).unwrap();
        let traits: Vec<_> = label.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(traits, ["string", "x", "y", "font", "visible", "zoom", "depth"]);
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        assert!(d.warnings[0].starts_with("line 8: </x> closes nothing open inside <text> (line 2)"), "{:?}", d.warnings);

        // A stray end tag inside a trait still closes that trait (VUI+, JLM), and a tile
        // kind's end tag still closes a tile of another kind.
        let d = parse("<rect><_a> 1 </_b><x> 2 </x></rect><rect><text><x>1</x></image><y>3</y></rect>");
        let r = el(&d.nodes[0]);
        assert_eq!(r.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["_a", "x"]);
        let r2 = el(&d.nodes[1]);
        assert_eq!(r2.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["text", "y"]);
    }

    #[test]
    fn mismatched_single_trait_and_operator_end_tags_preserve_structure() {
        // Synthetic controls mirroring VUI+/JAM/VATS mismatched closing tags.
        let src = r#"<rect name="Panel">
            <_Ratio><copy>16</copy><div>9</div></_Height>
            <_Action1> 1 </_Interact1>
            <_Action2> 7 </_Interact2>
            <width><copy>0</copy><add><copy>256</copy><onlyif>1</onlyif></suaddb><add>12</add></width>
            <brightness><copy>200</copy></alpha>
        </rect>"#;
        let d = parse(src);
        let r = el(&d.nodes[0]);
        let names: Vec<_> = r.elements().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["_Ratio", "_Action1", "_Action2", "width", "brightness"]);
        let width_ops: Vec<_> = r.elements().nth(3).unwrap().elements().map(|e| e.name.as_str()).collect();
        assert_eq!(width_ops, ["copy", "add", "add"]);
        assert_eq!(d.warnings.len(), 5, "{:?}", d.warnings);
    }

    #[test]
    fn a_trait_inside_a_tile_level_operator_is_kept_on_the_tile() {
        // Synthetic, shaped like Kill Feed (ESPless)'s feed rows (#9042): an `<add>` written
        // straight in the row tile holds the row's `<_KF_Attacker>` trait.
        let src = r#"<rect name="KF_Row1">
            <add>
                <_KF_Attacker> </_KF_Attacker>
                <copy>4</copy>
            </add>
            <x><copy>0</copy><add><_inner>2</_inner></add></x>
        </rect>
        <add><_KF_Top>1</_KF_Top></add>"#;
        let d = parse(src);
        let row = el(&d.nodes[0]);
        assert_eq!(row.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["add", "_KF_Attacker", "x"]);
        let add = row.elements().next().unwrap();
        assert_eq!(add.elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["copy"]);
        // Inside a trait an operator's stray element stays where it is (expr warns of it).
        let x = row.elements().nth(2).unwrap();
        assert_eq!(x.elements().nth(1).unwrap().elements().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["_inner"]);
        // A prefab's top level is a tile's content too.
        let tops: Vec<_> = d.nodes.iter().filter_map(|n| match n { Node::Element(e) => Some(e.name.as_str()), _ => None }).collect();
        assert_eq!(tops, ["rect", "add", "_KF_Top"]);
        assert_eq!(d.warnings.len(), 2, "{:?}", d.warnings);
        assert!(d.warnings[0].contains("line 3: <_KF_Attacker> inside <add> (line 2)"), "{:?}", d.warnings);
    }
}
