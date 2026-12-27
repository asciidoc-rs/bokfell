//! Plain-text extraction from inline AST nodes.

use asciidoc_parser::inlines::{CharRef, InlineNode, RawForm};
use bokfell_search::{decode_entities, html_to_text};

/// Collects the plain text of a run of inline nodes: text leaves and
/// character references, plus the text inside formatted spans and references.
/// Non-text constructs (images, footnotes, UI macros, …) contribute nothing.
pub(crate) fn inline_text(nodes: &[InlineNode<'_>]) -> String {
    let mut out = String::new();
    collect(nodes, &mut out);
    out
}

fn collect(nodes: &[InlineNode<'_>], out: &mut String) {
    for node in nodes {
        match node {
            InlineNode::Text { value, .. } => out.push_str(value),
            InlineNode::CharRef { value, .. } => match value {
                CharRef::Special(c) => out.push(*c),
                CharRef::Replacement(text) => out.push_str(text),
                CharRef::Entity(entity) => out.push_str(&decode_entities(entity)),
                _ => {}
            },
            InlineNode::Raw { value, form, .. } => match form {
                RawForm::AsIs if value.contains('<') => out.push_str(&html_to_text(value)),
                RawForm::AsIs => out.push_str(&decode_entities(value)),
                _ => out.push_str(value),
            },
            InlineNode::Styled(styled) => collect(&styled.children, out),
            InlineNode::Ref(reference) => collect(&reference.children, out),
            _ => {}
        }
    }
}
