//! M243: a hand-written XML parser subset for DOMParser's
//! four XML types (`text/xml`, `application/xml`,
//! `application/xhtml+xml`, `image/svg+xml`).
//!
//! Honest subset, not a fake: elements + attributes (single
//! or double quotes), text, CDATA sections, comments,
//! processing instructions, the XML declaration, DOCTYPE
//! (skipped — no DTD internal-subset entity expansion, so a
//! custom entity reference is an error), basic namespaces
//! (`xmlns` / `xmlns:prefix`, prefix/localName/namespaceURI,
//! unbound prefix is an error), the five predefined entities
//! plus decimal/hex character references, and
//! well-formedness enforcement (mismatched tags, duplicate
//! attributes — qualified and expanded — text outside the
//! root, multiple roots, illegal characters, `]]>` in text,
//! `--` in comments, reserved PI target `xml`).
//!
//! Anything outside the subset is an `Err`, which the
//! DOMParser binding turns into the spec parsererror
//! document — never a silently wrong tree. No DTD, no
//! XSLT/XPath/schema validation (out of scope, recorded).

use std::collections::HashMap;

use veyra_dom::node::{Namespace, XMLNS_NS, XML_NS};
use veyra_dom::{append_child, Document, Node, NodeRef};

/// A well-formedness failure with 1-based line/column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "XML parse error at line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

const MAX_DEPTH: usize = 512;

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

type XmlResult<T> = Result<T, XmlError>;

/// Parse a complete XML document. The returned document's
/// root is a plain `Document` node (primary interface
/// Document, not HTMLDocument); the caller stamps the
/// content type.
pub fn parse_xml_document(input: &str) -> XmlResult<Document> {
    // XML line-ending normalization (§2.11): CRLF and CR
    // become LF before parsing; a literal &#13; reference
    // still produces CR because references decode later.
    let normalized: String = input
        .strip_prefix('\u{feff}')
        .unwrap_or(input)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut parser = Parser {
        chars: normalized.chars().collect(),
        pos: 0,
    };
    parser.parse_document()
}

impl Parser {
    fn error(&self, message: impl Into<String>) -> XmlError {
        let mut line = 1usize;
        let mut column = 1usize;
        for ch in &self.chars[..self.pos.min(self.chars.len())] {
            if *ch == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        XmlError {
            message: message.into(),
            line,
            column,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(i, c)| self.peek_at(i) == Some(c))
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn expect(&mut self, s: &str) -> XmlResult<()> {
        if self.starts_with(s) {
            self.pos += s.chars().count();
            Ok(())
        } else {
            Err(self.error(format!("expected '{s}'")))
        }
    }

    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.peek(), Some(' ' | '\t' | '\n')) {
            self.pos += 1;
        }
        self.pos > start
    }

    fn check_char(&self, ch: char) -> XmlResult<()> {
        // XML 1.0 Char production (subset): tab, LF, and
        // everything from space up except the noncharacters
        // U+FFFE/U+FFFF. CR was normalized away; a CR from a
        // character reference never reaches this check.
        if ch == '\t' || ch == '\n' || (ch >= ' ' && ch != '\u{fffe}' && ch != '\u{ffff}') {
            Ok(())
        } else {
            Err(self.error(format!("illegal XML character U+{:04X}", ch as u32)))
        }
    }

    fn parse_document(&mut self) -> XmlResult<Document> {
        let doc = Document {
            root: Node::plain_document(),
            quirks_mode: false,
            url: None,
        };
        // XML declaration: only at the very start.
        if self.starts_with("<?xml")
            && matches!(self.peek_at(5), Some(' ' | '\t' | '\n' | '?'))
        {
            self.parse_xml_declaration()?;
        }
        let mut seen_doctype = false;
        let mut seen_root = false;
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some('<') if self.starts_with("<!--") => {
                    let comment = self.parse_comment()?;
                    append_child(&doc.root, comment)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some('<') if self.starts_with("<?") => {
                    let pi = self.parse_pi()?;
                    append_child(&doc.root, pi).map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some('<') if self.starts_with("<!DOCTYPE") => {
                    if seen_root {
                        return Err(self.error("DOCTYPE after the root element"));
                    }
                    if seen_doctype {
                        return Err(self.error("multiple DOCTYPE declarations"));
                    }
                    seen_doctype = true;
                    let doctype = self.parse_doctype()?;
                    append_child(&doc.root, doctype)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some('<') if self.starts_with("<![CDATA[") => {
                    return Err(self.error("CDATA section outside the root element"));
                }
                Some('<') if self.starts_with("</") => {
                    return Err(self.error("end tag without a start tag"));
                }
                Some('<') => {
                    if seen_root {
                        return Err(self.error("multiple root elements"));
                    }
                    seen_root = true;
                    let mut scopes = vec![HashMap::new()];
                    let root = self.parse_element(&mut scopes, 0)?;
                    append_child(&doc.root, root)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some(_) => {
                    return Err(self.error("text outside the root element"));
                }
            }
        }
        if !seen_root {
            return Err(self.error("no root element"));
        }
        Ok(doc)
    }

    fn parse_xml_declaration(&mut self) -> XmlResult<()> {
        // Loose by design: the input is already a UTF-8
        // string, so version/encoding/standalone pseudo-
        // attributes carry no behavior (DOMParser encoding
        // is UTF-8 regardless). The declaration must still
        // terminate properly.
        self.expect("<?xml")?;
        loop {
            match self.bump() {
                None => return Err(self.error("unterminated XML declaration")),
                Some('?') if self.peek() == Some('>') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('<') => return Err(self.error("'<' in XML declaration")),
                Some(ch) => self.check_char(ch)?,
            }
        }
    }

    fn parse_comment(&mut self) -> XmlResult<NodeRef> {
        self.expect("<!--")?;
        let mut data = String::new();
        loop {
            match self.bump() {
                None => return Err(self.error("unterminated comment")),
                Some('-') if self.peek() == Some('-') => {
                    self.pos += 1;
                    if self.peek() == Some('>') {
                        self.pos += 1;
                        return Ok(Node::comment(&data));
                    }
                    return Err(self.error("'--' inside comment"));
                }
                Some(ch) => {
                    self.check_char(ch)?;
                    data.push(ch);
                }
            }
        }
    }

    fn parse_pi(&mut self) -> XmlResult<NodeRef> {
        self.expect("<?")?;
        let target = self.parse_name()?;
        if target.eq_ignore_ascii_case("xml") {
            return Err(self.error("processing instruction target 'xml' is reserved"));
        }
        let mut data = String::new();
        if self.starts_with("?>") {
            self.pos += 2;
            return Ok(Node::processing_instruction(&target, ""));
        }
        if !self.skip_ws() {
            return Err(self.error("expected whitespace after PI target"));
        }
        loop {
            match self.bump() {
                None => return Err(self.error("unterminated processing instruction")),
                Some('?') if self.peek() == Some('>') => {
                    self.pos += 1;
                    return Ok(Node::processing_instruction(&target, &data));
                }
                Some(ch) => {
                    self.check_char(ch)?;
                    data.push(ch);
                }
            }
        }
    }

    fn parse_cdata(&mut self) -> XmlResult<NodeRef> {
        self.expect("<![CDATA[")?;
        let mut data = String::new();
        loop {
            if self.starts_with("]]>") {
                self.pos += 3;
                return Ok(Node::cdata_section(&data));
            }
            match self.bump() {
                None => return Err(self.error("unterminated CDATA section")),
                Some(ch) => {
                    self.check_char(ch)?;
                    data.push(ch);
                }
            }
        }
    }

    fn parse_doctype(&mut self) -> XmlResult<NodeRef> {
        self.expect("<!DOCTYPE")?;
        if !self.skip_ws() {
            return Err(self.error("expected whitespace after DOCTYPE"));
        }
        let name = self.parse_name()?;
        let mut public_id = String::new();
        let mut system_id = String::new();
        let had_ws = self.skip_ws();
        if self.starts_with("PUBLIC") {
            if !had_ws {
                return Err(self.error("expected whitespace in DOCTYPE"));
            }
            self.pos += 6;
            if !self.skip_ws() {
                return Err(self.error("expected whitespace after PUBLIC"));
            }
            public_id = self.parse_quoted_literal()?;
            if !self.skip_ws() {
                return Err(self.error("expected whitespace in DOCTYPE"));
            }
            system_id = self.parse_quoted_literal()?;
            self.skip_ws();
        } else if self.starts_with("SYSTEM") {
            if !had_ws {
                return Err(self.error("expected whitespace in DOCTYPE"));
            }
            self.pos += 6;
            if !self.skip_ws() {
                return Err(self.error("expected whitespace after SYSTEM"));
            }
            system_id = self.parse_quoted_literal()?;
            self.skip_ws();
        }
        if self.peek() == Some('[') {
            // Internal subset: skipped honestly — no DTD
            // entity expansion, so a custom entity reference
            // later is an unknown-entity error.
            self.skip_internal_subset()?;
            self.skip_ws();
        }
        self.expect(">")?;
        Ok(Node::doctype(&name, &public_id, &system_id))
    }

    fn parse_quoted_literal(&mut self) -> XmlResult<String> {
        let quote = match self.bump() {
            Some(q @ ('"' | '\'')) => q,
            _ => return Err(self.error("expected quoted literal")),
        };
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(self.error("unterminated quoted literal")),
                Some(ch) if ch == quote => return Ok(out),
                Some(ch) => {
                    self.check_char(ch)?;
                    out.push(ch);
                }
            }
        }
    }

    fn skip_internal_subset(&mut self) -> XmlResult<()> {
        self.expect("[")?;
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated DOCTYPE internal subset")),
                Some(']') => {
                    // ']' ends the subset only when a '>'
                    // follows after optional whitespace.
                    let mut look = self.pos + 1;
                    while matches!(self.chars.get(look), Some(' ' | '\t' | '\n')) {
                        look += 1;
                    }
                    if self.chars.get(look) == Some(&'>') {
                        self.pos += 1;
                        return Ok(());
                    }
                    self.pos += 1;
                }
                Some(q @ ('"' | '\'')) => {
                    self.pos += 1;
                    loop {
                        match self.bump() {
                            None => {
                                return Err(
                                    self.error("unterminated literal in DOCTYPE")
                                )
                            }
                            Some(ch) if ch == q => break,
                            Some(_) => {}
                        }
                    }
                }
                Some('<') if self.starts_with("<!--") => {
                    self.parse_comment()?;
                }
                Some('<') if self.starts_with("<?") => {
                    self.parse_pi()?;
                }
                Some(_) => {
                    self.pos += 1;
                }
            }
        }
    }

    /// An XML Name (qualified): NCName or prefix:local with
    /// exactly the namespace-well-formed shape. Returns the
    /// qualified name verbatim (case-sensitive).
    fn parse_name(&mut self) -> XmlResult<String> {
        let start = self.pos;
        match self.peek() {
            Some(ch) if is_name_start(ch) => {
                self.pos += 1;
            }
            _ => return Err(self.error("expected a name")),
        }
        while let Some(ch) = self.peek() {
            if is_name_char(ch) || ch == ':' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let name: String = self.chars[start..self.pos].iter().collect();
        validate_qualified_name(&name).map_err(|m| self.error(m))?;
        Ok(name)
    }

    fn parse_element(
        &mut self,
        scopes: &mut Vec<HashMap<Option<String>, String>>,
        depth: usize,
    ) -> XmlResult<NodeRef> {
        if depth > MAX_DEPTH {
            return Err(self.error("element nesting too deep"));
        }
        self.expect("<")?;
        let qname = self.parse_name()?;
        // Raw attributes in source order: (qualified name,
        // decoded value).
        let mut raw_attrs: Vec<(String, String)> = Vec::new();
        let self_closing = loop {
            let had_ws = self.skip_ws();
            match self.peek() {
                Some('/') => {
                    self.pos += 1;
                    self.expect(">")?;
                    break true;
                }
                Some('>') => {
                    self.pos += 1;
                    break false;
                }
                Some(_) => {
                    if !had_ws {
                        return Err(
                            self.error("expected whitespace before attribute")
                        );
                    }
                    let attr_name = self.parse_name()?;
                    self.skip_ws();
                    self.expect("=")?;
                    self.skip_ws();
                    let value = self.parse_attribute_value()?;
                    if raw_attrs.iter().any(|(n, _)| *n == attr_name) {
                        return Err(
                            self.error(format!("duplicate attribute '{attr_name}'"))
                        );
                    }
                    raw_attrs.push((attr_name, value));
                }
                None => return Err(self.error("unterminated start tag")),
            }
        };

        // Namespace declarations on this element open a scope.
        let mut scope: HashMap<Option<String>, String> = HashMap::new();
        for (name, value) in &raw_attrs {
            if name == "xmlns" {
                if value == XMLNS_NS {
                    return Err(
                        self.error("default namespace must not be the xmlns namespace")
                    );
                }
                scope.insert(None, value.clone());
            } else if let Some(prefix) = name.strip_prefix("xmlns:") {
                if prefix == "xmlns" {
                    return Err(self.error("prefix 'xmlns' must not be declared"));
                }
                if value.is_empty() {
                    return Err(self.error(format!(
                        "prefix '{prefix}' must not be bound to an empty namespace"
                    )));
                }
                if value == XMLNS_NS {
                    return Err(self.error(format!(
                        "prefix '{prefix}' must not be bound to the xmlns namespace"
                    )));
                }
                if prefix == "xml" && value != XML_NS {
                    return Err(self.error(
                        "prefix 'xml' must be bound to the XML namespace",
                    ));
                }
                if prefix != "xml" && value == XML_NS {
                    return Err(self.error(
                        "the XML namespace must not be bound to another prefix",
                    ));
                }
                scope.insert(Some(prefix.to_string()), value.clone());
            }
        }
        scopes.push(scope);

        let result = (|| {
            let (prefix, _local) = split_qname(&qname);
            if prefix == Some("xmlns") {
                return Err(self.error("element prefix 'xmlns' is reserved"));
            }
            let element_ns = self.resolve_prefix(scopes, prefix, true)?;
            let namespace = match &element_ns {
                Some(uri) => Namespace::from_uri(Some(uri))
                    .unwrap_or_else(|| Namespace::Other(uri.clone())),
                None => Namespace::None,
            };
            let element = Node::element_ns(&qname, namespace);
            // Expanded-name duplicate check for attributes:
            // same (namespace, local) under two prefixes is
            // a well-formedness error even though the
            // qualified names differ.
            let mut expanded: Vec<(Option<String>, String)> = Vec::new();
            for (name, value) in &raw_attrs {
                let (attr_prefix, attr_local) = split_qname(name);
                let attr_ns = if name == "xmlns" || attr_prefix == Some("xmlns") {
                    Some(XMLNS_NS.to_string())
                } else {
                    // The default namespace never applies to
                    // attributes.
                    self.resolve_prefix(scopes, attr_prefix, false)?
                };
                let key = (attr_ns, attr_local.to_string());
                if expanded.contains(&key) {
                    return Err(self.error(format!(
                        "duplicate attribute '{name}' (expanded name)"
                    )));
                }
                expanded.push(key.clone());
                element
                    .borrow_mut()
                    .set_attribute_ns(key.0.as_deref(), name, value);
            }
            if !self_closing {
                self.parse_content(&element, &qname, scopes, depth)?;
            }
            Ok(element)
        })();
        scopes.pop();
        result
    }

    fn resolve_prefix(
        &self,
        scopes: &[HashMap<Option<String>, String>],
        prefix: Option<&str>,
        is_element: bool,
    ) -> XmlResult<Option<String>> {
        match prefix {
            None => {
                if !is_element {
                    return Ok(None);
                }
                for scope in scopes.iter().rev() {
                    if let Some(uri) = scope.get(&None) {
                        return if uri.is_empty() {
                            Ok(None)
                        } else {
                            Ok(Some(uri.clone()))
                        };
                    }
                }
                Ok(None)
            }
            Some("xml") => Ok(Some(XML_NS.to_string())),
            Some(p) => {
                for scope in scopes.iter().rev() {
                    if let Some(uri) = scope.get(&Some(p.to_string())) {
                        return Ok(Some(uri.clone()));
                    }
                }
                Err(self.error(format!("unbound namespace prefix '{p}'")))
            }
        }
    }

    fn parse_content(
        &mut self,
        parent: &NodeRef,
        qname: &str,
        scopes: &mut Vec<HashMap<Option<String>, String>>,
        depth: usize,
    ) -> XmlResult<()> {
        loop {
            match self.peek() {
                None => {
                    return Err(self.error(format!("unterminated element '{qname}'")));
                }
                Some('<') if self.starts_with("</") => {
                    self.pos += 2;
                    let end_name = self.parse_name()?;
                    self.skip_ws();
                    self.expect(">")?;
                    if end_name != qname {
                        return Err(self.error(format!(
                            "end tag '</{end_name}>' does not match start tag '<{qname}>'"
                        )));
                    }
                    return Ok(());
                }
                Some('<') if self.starts_with("<!--") => {
                    let comment = self.parse_comment()?;
                    append_child(parent, comment)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some('<') if self.starts_with("<![CDATA[") => {
                    let cdata = self.parse_cdata()?;
                    append_child(parent, cdata)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some('<') if self.starts_with("<?") => {
                    let pi = self.parse_pi()?;
                    append_child(parent, pi)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some('<') if self.starts_with("<!") => {
                    return Err(self.error("markup declaration inside element content"));
                }
                Some('<') => {
                    let child = self.parse_element(scopes, depth + 1)?;
                    append_child(parent, child)
                        .map_err(|e| self.error(format!("{e:?}")))?;
                }
                Some(_) => {
                    let text = self.parse_text()?;
                    if !text.is_empty() {
                        append_child(parent, Node::text(&text))
                            .map_err(|e| self.error(format!("{e:?}")))?;
                    }
                }
            }
        }
    }

    fn parse_text(&mut self) -> XmlResult<String> {
        let mut out = String::new();
        loop {
            match self.peek() {
                None | Some('<') => return Ok(out),
                Some('&') => {
                    out.push(self.parse_reference()?);
                }
                Some(']') if self.starts_with("]]>") => {
                    return Err(self.error("']]>' is not allowed in text content"));
                }
                Some(ch) => {
                    self.check_char(ch)?;
                    out.push(ch);
                    self.pos += 1;
                }
            }
        }
    }

    fn parse_attribute_value(&mut self) -> XmlResult<String> {
        let quote = match self.bump() {
            Some(q @ ('"' | '\'')) => q,
            _ => return Err(self.error("attribute value must be quoted")),
        };
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(self.error("unterminated attribute value")),
                Some(ch) if ch == quote => return Ok(out),
                Some('<') => {
                    return Err(self.error("'<' is not allowed in an attribute value"));
                }
                Some('&') => {
                    self.pos -= 1;
                    out.push(self.parse_reference()?);
                }
                // Attribute-value normalization (§3.3.3):
                // literal whitespace becomes a space;
                // character references keep their character.
                Some('\t' | '\n') => out.push(' '),
                Some(ch) => {
                    self.check_char(ch)?;
                    out.push(ch);
                }
            }
        }
    }

    /// `&name;` / `&#123;` / `&#x7B;` — predefined entities
    /// and character references only; anything else (a DTD
    /// custom entity included) is an error.
    fn parse_reference(&mut self) -> XmlResult<char> {
        self.expect("&")?;
        if self.peek() == Some('#') {
            self.pos += 1;
            let hex = matches!(self.peek(), Some('x' | 'X'));
            if hex {
                self.pos += 1;
            }
            let start = self.pos;
            while let Some(ch) = self.peek() {
                if (hex && ch.is_ascii_hexdigit()) || (!hex && ch.is_ascii_digit()) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos == start {
                return Err(self.error("empty character reference"));
            }
            let digits: String = self.chars[start..self.pos].iter().collect();
            self.expect(";")?;
            let code = u32::from_str_radix(&digits, if hex { 16 } else { 10 })
                .map_err(|_| self.error("character reference out of range"))?;
            let ch = char::from_u32(code)
                .ok_or_else(|| self.error("character reference is not a valid character"))?;
            // Referenced characters must satisfy the Char
            // production too (CR is allowed here even though
            // literal CR was normalized away).
            if ch == '\r' {
                return Ok(ch);
            }
            self.check_char(ch)?;
            Ok(ch)
        } else {
            let name = self.parse_name()?;
            self.expect(";")?;
            match name.as_str() {
                "amp" => Ok('&'),
                "lt" => Ok('<'),
                "gt" => Ok('>'),
                "quot" => Ok('"'),
                "apos" => Ok('\''),
                other => Err(self.error(format!(
                    "unknown entity '&{other};' (no DTD entity expansion in this parser)"
                ))),
            }
        }
    }
}

fn is_name_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.')
}

/// Namespace-well-formed qualified name: NCName, or
/// prefix:local with both parts NCNames. (The scanner
/// already consumed name chars and colons greedily.)
fn validate_qualified_name(name: &str) -> Result<(), String> {
    let mut parts = name.split(':');
    let first = parts.next().unwrap_or("");
    let second = parts.next();
    if parts.next().is_some() {
        return Err(format!("name '{name}' contains more than one ':'"));
    }
    for part in [Some(first), second].into_iter().flatten() {
        let mut chars = part.chars();
        match chars.next() {
            Some(ch) if is_name_start(ch) => {}
            _ => return Err(format!("invalid name '{name}'")),
        }
        if !chars.all(is_name_char) {
            return Err(format!("invalid name '{name}'"));
        }
    }
    Ok(())
}

fn split_qname(qname: &str) -> (Option<&str>, &str) {
    match qname.split_once(':') {
        Some((prefix, local)) => (Some(prefix), local),
        None => (None, qname),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::node::NodeKind;

    fn root_of(xml: &str) -> NodeRef {
        let doc = parse_xml_document(xml).unwrap();
        let children = doc.root.borrow().children.clone();
        children
            .iter()
            .find(|c| c.borrow().is_element())
            .cloned()
            .unwrap()
    }

    #[test]
    fn namespaces_cdata_entities_pi() {
        let root = root_of(
            "<?xml version=\"1.0\"?><!-- c --><p:root xmlns:p=\"urn:x\" xmlns=\"urn:d\" a=\"1&amp;2\">\
             <child p:attr=\"v\">t&#65;&#x42;</child><![CDATA[<raw>]]><?pi data?></p:root>",
        );
        let borrowed = root.borrow();
        assert_eq!(borrowed.tag_name(), Some("p:root"));
        assert_eq!(
            borrowed.namespace().map(|n| n.uri()),
            Some("urn:x".to_string())
        );
        assert_eq!(borrowed.get_attribute("a"), Some("1&2"));
        let kinds: Vec<String> = borrowed
            .children
            .iter()
            .map(|c| format!("{:?}", c.borrow().kind).split(['(', ' ']).next().unwrap().to_string())
            .collect();
        assert_eq!(kinds, ["Element", "CdataSection", "ProcessingInstruction"]);
        let child = borrowed.children[0].clone();
        assert_eq!(
            child.borrow().namespace().map(|n| n.uri()),
            Some("urn:d".to_string())
        );
        assert_eq!(veyra_dom::text_content(&root), "tAB<raw>");
    }

    #[test]
    fn xhtml_and_svg_namespaces() {
        let root = root_of(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>hi</p></body></html>",
        );
        assert_eq!(root.borrow().namespace(), Some(Namespace::Html));
        let svg = root_of("<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"1\"/></svg>");
        assert_eq!(svg.borrow().namespace(), Some(Namespace::Svg));
        // No namespace at all: the DOM null namespace.
        let plain = root_of("<Root><Child/></Root>");
        assert_eq!(plain.borrow().namespace(), None);
        assert_eq!(plain.borrow().tag_name(), Some("Root"));
    }

    #[test]
    fn doctype_kept_internal_subset_skipped() {
        let doc = parse_xml_document(
            "<!DOCTYPE greeting [ <!ENTITY x \"y\"> ]><greeting>hi</greeting>",
        )
        .unwrap();
        assert!(matches!(
            doc.root.borrow().children[0].borrow().kind,
            NodeKind::DocumentType { .. }
        ));
        // The custom entity is NOT expanded: referencing it
        // is an honest error.
        assert!(parse_xml_document(
            "<!DOCTYPE g [ <!ENTITY x \"y\"> ]><g>&x;</g>"
        )
        .is_err());
    }

    #[test]
    fn well_formedness_errors() {
        for bad in [
            "<a></b>",                    // mismatched
            "<a x=\"1\" x=\"2\"/>",       // duplicate attribute
            "<p:a xmlns:p=\"urn:1\" xmlns:q=\"urn:1\" p:x=\"1\" q:x=\"2\"/>", // expanded dup
            "text<a/>",                   // text outside root
            "<a/><b/>",                   // two roots
            "<p:a/>",                     // unbound prefix
            "<a>&nbsp;</a>",              // unknown entity
            "<a>]]></a>",                 // ]]> in text
            "<a><!-- x -- y --></a>",     // -- in comment
            "<a b=1/>",                   // unquoted attribute
            "<a b=\"<\"/>",               // < in attribute
            "<a>&#0;</a>",                // illegal char ref
            "<a>",                        // unterminated
            "",                           // no root
            "<a><?xml v?></a>",           // reserved PI target
            "<1a/>",                      // invalid name
            "<a xmlns:p=\"\"/>",          // empty prefix binding
        ] {
            assert!(parse_xml_document(bad).is_err(), "should fail: {bad}");
        }
    }

    #[test]
    fn attribute_normalization_and_char_refs() {
        let root = root_of("<a b=\"x\ty\nz&#9;w\"/>");
        assert_eq!(root.borrow().get_attribute("b"), Some("x y z\tw"));
    }
}
