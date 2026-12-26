use crate::nsname;
use crate::stylo_taffy::CopyStyleGetters;
use html_escape::{encode_quoted_attribute_to_string, encode_text_to_string};
use markup5ever::{Namespace, QualName, local_name, ns};
use style_traits::values::ToCss;

use super::{Node, NodeData};

#[derive(Clone, Copy)]
enum OutputStyle {
    Normal,
    Pretty,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "CSS layout/paint state flags"
)]
#[derive(Clone, Copy)]
pub struct SerializeOpts {
    style: OutputStyle,
    resolve_current_color: bool,
    xml_namespaces: bool,
    skip_root_transform: bool,
    skip_root_background: bool,
}

impl SerializeOpts {
    const fn html(style: OutputStyle) -> Self {
        Self {
            style,
            resolve_current_color: false,
            xml_namespaces: false,
            skip_root_transform: false,
            skip_root_background: false,
        }
    }
}

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

fn write_attr_name(name: &QualName, writer: &mut String) {
    match name.ns {
        ns!() | ns!(html) => {}
        ns!(xml) => writer.push_str("xml:"),
        ns!(xmlns) if name.local.as_str() == "xmlns" => {}
        ns!(xmlns) => writer.push_str("xmlns:"),
        ns!(xlink) => writer.push_str("xlink:"),
        _ => {
            if let Some(prefix) = &name.prefix {
                writer.push_str(prefix);
                writer.push(':');
            }
        }
    }
    writer.push_str(&name.local);
}

#[expect(
    clippy::single_match_else,
    reason = "explicit match structure for CSS case handling"
)]
fn write_xml_attr_name(
    name: &QualName,
    declared: &mut Vec<(String, Namespace)>,
    writer: &mut String,
) -> bool {
    if name.expanded() == nsname!("xmlns") {
        return false;
    }
    match name.ns {
        ns!(xmlns) => return false,
        ns!() if name.local.contains(':') => return false,
        ns!() => {}
        ns!(xml) => writer.push_str("xml:"),
        ns!(xlink) => writer.push_str("xlink:"),
        _ => {
            let prefix = match declared.iter().find(|(_, ns)| *ns == name.ns) {
                Some((prefix, _)) => prefix.clone(),
                None => {
                    let mut prefix = name
                        .prefix
                        .as_deref()
                        .filter(|prefix| !matches!(*prefix, "xml" | "xmlns" | "xlink"))
                        .unwrap_or("ns")
                        .to_string();
                    let base_len = prefix.len();
                    let mut suffix = 0;
                    while declared.iter().any(|(declared, _)| *declared == prefix) {
                        suffix += 1;
                        prefix.truncate(base_len);
                        prefix.push_str(&suffix.to_string());
                    }
                    writer.push_str("xmlns:");
                    writer.push_str(&prefix);
                    writer.push_str("=\"");
                    encode_quoted_attribute_to_string(&name.ns, writer);
                    writer.push_str("\" ");
                    declared.push((prefix.clone(), name.ns.clone()));
                    prefix
                }
            };
            writer.push_str(&prefix);
            writer.push(':');
        }
    }
    writer.push_str(&name.local);
    true
}

pub trait SerializeNodeExt {
    fn outer_html(&self, tree: &crate::NodeTree) -> String;
    fn outer_html_pretty(&self, tree: &crate::NodeTree) -> String;
    fn write_outer_html(&self, tree: &crate::NodeTree, writer: &mut String);
    fn write_outer_html_pretty(&self, tree: &crate::NodeTree, writer: &mut String);
    fn svg_source(&self, tree: &crate::NodeTree, styles: &crate::StyleTable) -> String;
    fn write_outer_html_in_style(
        &self,
        tree: &crate::NodeTree,
        styles: Option<&crate::StyleTable>,
        writer: &mut String,
        opts: SerializeOpts,
        nesting: usize,
    );
}

impl SerializeNodeExt for Node {
    fn outer_html(&self, tree: &crate::NodeTree) -> String {
        let mut output = String::new();
        self.write_outer_html(tree, &mut output);
        output
    }

    fn outer_html_pretty(&self, tree: &crate::NodeTree) -> String {
        let mut output = String::new();
        self.write_outer_html_pretty(tree, &mut output);
        output
    }

    fn write_outer_html(&self, tree: &crate::NodeTree, writer: &mut String) {
        self.write_outer_html_in_style(
            tree,
            None,
            writer,
            SerializeOpts::html(OutputStyle::Normal),
            0,
        );
    }

    fn write_outer_html_pretty(&self, tree: &crate::NodeTree, writer: &mut String) {
        self.write_outer_html_in_style(
            tree,
            None,
            writer,
            SerializeOpts::html(OutputStyle::Pretty),
            0,
        );
    }

    fn svg_source(&self, tree: &crate::NodeTree, styles: &crate::StyleTable) -> String {
        let mut output = String::new();
        let opts = SerializeOpts {
            style: OutputStyle::Normal,
            resolve_current_color: true,
            xml_namespaces: true,
            skip_root_transform: true,
            skip_root_background: true,
        };
        self.write_outer_html_in_style(tree, Some(styles), &mut output, opts, 0);
        output
    }

    #[expect(
        clippy::match_same_arms,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn write_outer_html_in_style(
        &self,
        tree: &crate::NodeTree,
        styles: Option<&crate::StyleTable>,
        writer: &mut String,
        opts: SerializeOpts,
        nesting: usize,
    ) {
        const INDENT: &str = "  ";
        let style = opts.style;
        let has_children = self.has_children();
        let current_color = opts
            .resolve_current_color
            .then(|| styles.and_then(|styles| styles.primary_styles(self.id)))
            .flatten()
            .map(|style| style.clone_color())
            .map(|color| color.to_css_string());

        match &self.data {
            NodeData::Document(_) => {}
            NodeData::Comment { .. } => {}
            NodeData::AnonymousBlock(_) => {}
            NodeData::Text(data) => {
                if matches!(style, OutputStyle::Pretty) {
                    for _ in 0..nesting {
                        writer.push_str(INDENT);
                    }
                }
                let in_raw_text_element = self
                    .parent
                    .and_then(|id| tree[id].data.downcast_element())
                    .is_some_and(|el| {
                        el.name.ns == ns!(html)
                            && matches!(
                                el.name.local.as_ref(),
                                "style"
                                    | "script"
                                    | "xmp"
                                    | "iframe"
                                    | "noembed"
                                    | "noframes"
                                    | "plaintext"
                            )
                    });
                if in_raw_text_element {
                    writer.push_str(data.content.as_lossy_str());
                } else {
                    encode_text_to_string(data.content.as_lossy_str(), writer);
                }
                if matches!(style, OutputStyle::Pretty) {
                    writer.push('\n');
                }
            }
            NodeData::Element(data) => {
                if matches!(style, OutputStyle::Pretty) {
                    for _ in 0..nesting {
                        writer.push_str(INDENT);
                    }
                }
                writer.push('<');
                writer.push_str(&data.name.local);

                if opts.xml_namespaces {
                    let parent_ns = (nesting > 0)
                        .then(|| self.parent.and_then(|id| tree[id].element_data()))
                        .flatten()
                        .map(|parent| &parent.name.ns);
                    if data.name.ns != *parent_ns.unwrap_or(&ns!()) {
                        writer.push_str(" xmlns=\"");
                        encode_quoted_attribute_to_string(&data.name.ns, writer);
                        writer.push('"');
                    }
                    if nesting == 0 {
                        writer.push_str(" xmlns:xlink=\"");
                        writer.push_str(XLINK_NS);
                        writer.push('"');
                    }
                }

                let mut declared_prefixes = Vec::new();
                for attr in data.attrs() {
                    if opts.skip_root_transform
                        && nesting == 0
                        && attr.name.expanded() == nsname!("transform")
                    {
                        continue;
                    }
                    writer.push(' ');
                    if opts.xml_namespaces {
                        if !write_xml_attr_name(&attr.name, &mut declared_prefixes, writer) {
                            writer.pop();
                            continue;
                        }
                    } else {
                        write_attr_name(&attr.name, writer);
                    }
                    writer.push_str("=\"");
                    let attr_value = attr.value.as_lossy_str();
                    if let Some(color) = current_color.as_ref()
                        && attr_value.contains("currentColor")
                    {
                        let value = attr_value.replace("currentColor", color);
                        encode_quoted_attribute_to_string(&value, writer);
                    } else {
                        encode_quoted_attribute_to_string(attr_value, writer);
                    }
                    if opts.skip_root_background
                        && nesting == 0
                        && attr.name.expanded() == nsname!("style")
                    {
                        if !attr_value.trim().is_empty() {
                            writer.push(';');
                        }
                        writer.push_str("background-color:initial!important");
                    }
                    writer.push('"');
                }
                if opts.skip_root_background
                    && nesting == 0
                    && data.attr(local_name!("style")).is_none()
                {
                    writer.push_str(" style=\"background-color:initial!important\"");
                }
                if !has_children {
                    writer.push_str(" /");
                }
                writer.push('>');
                if matches!(style, OutputStyle::Pretty) {
                    writer.push('\n');
                }

                if has_children {
                    for child_id in self.children_iter(tree) {
                        tree[child_id].write_outer_html_in_style(
                            tree,
                            styles,
                            writer,
                            opts,
                            nesting + 1,
                        );
                    }

                    if matches!(style, OutputStyle::Pretty) {
                        for _ in 0..nesting {
                            writer.push_str(INDENT);
                        }
                    }
                    writer.push_str("</");
                    writer.push_str(&data.name.local);
                    writer.push('>');
                    if matches!(style, OutputStyle::Pretty) {
                        writer.push('\n');
                    }
                }
            }
            NodeData::Doctype { .. }
            | NodeData::ProcessingInstruction { .. }
            | NodeData::CDataSection { .. }
            | NodeData::Fragment { .. }
            | NodeData::ShadowRoot { .. } => {}
        }
    }
}
