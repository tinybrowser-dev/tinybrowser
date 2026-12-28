use markup5ever::ns;

use crate::mutator::DocumentMutator;
use crate::node::ShadowRootInit;
use crate::{Attribute, DomString, ElementData, NodeData, QualName, local_name, qual_name};
use dom::node::MAIN_SUMMARY_SLOT;
use dom::{NodeId, UserAgentPart};

const EMPTY_FILE_LABEL: &str = "No File Selected";
const FILE_BUTTON_LABEL: &str = "Browse";
const DEFAULT_SUMMARY: &str = "Details";

enum Control {
    Button(String),
    File,
    Details { open: bool },
}

impl Control {
    fn of(element: &ElementData) -> Option<Self> {
        if element.name.ns != ns!(html) {
            return None;
        }
        match element.name.local {
            local_name!("details") => Some(Self::Details {
                open: element.has_attr(local_name!("open")),
            }),
            local_name!("input") if element.is_button_input() => element
                .attr(local_name!("value"))
                .filter(|value| !value.is_empty())
                .map(|value| Self::Button(value.to_owned())),
            local_name!("input")
                if element
                    .attr(local_name!("type"))
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("file")) =>
            {
                Some(Self::File)
            }
            _ => None,
        }
    }
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-details-and-summary-elements
fn default_summary_style(open: bool) -> &'static str {
    if open {
        "display: list-item; counter-increment: list-item 0; list-style: disclosure-open inside"
    } else {
        "display: list-item; counter-increment: list-item 0; list-style: disclosure-closed inside"
    }
}

fn attribute(name: QualName, value: &str) -> Attribute {
    Attribute {
        name,
        value: DomString::from(value),
    }
}

impl DocumentMutator<'_> {
    pub(crate) fn is_control_attribute(name: &QualName) -> bool {
        name.ns == ns!()
            && matches!(
                name.local,
                local_name!("type") | local_name!("value") | local_name!("open")
            )
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-details-and-summary-elements
    // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-button
    // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-file-upload-control
    pub(crate) fn build_user_agent_shadow(&mut self, host: NodeId) {
        let Some(element) = self.doc.nodes[host].element_data() else {
            return;
        };
        if element.shadow_root().is_some() {
            return;
        }
        let Some(control) = Control::of(element) else {
            return;
        };
        let content = match control {
            Control::Button(value) => vec![self.create_text_node(&value)],
            Control::File => {
                let button = self.create_element(
                    qual_name!("button", html),
                    vec![attribute(qual_name!("type"), "button")],
                );
                self.set_user_agent_part(button, UserAgentPart::FileSelectorButton);
                let button_text = self.create_text_node(FILE_BUTTON_LABEL);
                self.append_children(button, &[button_text]);
                let label = self.create_element(qual_name!("span", html), Vec::new());
                let label_text = self.create_text_node(EMPTY_FILE_LABEL);
                self.append_children(label, &[label_text]);
                vec![button, label]
            }
            Control::Details { open } => {
                let summary_slot = self.create_element(
                    qual_name!("slot", html),
                    vec![attribute(qual_name!("name"), MAIN_SUMMARY_SLOT)],
                );
                let summary = self.create_element(
                    qual_name!("summary", html),
                    vec![attribute(qual_name!("style"), default_summary_style(open))],
                );
                let summary_text = self.create_text_node(DEFAULT_SUMMARY);
                self.append_children(summary, &[summary_text]);
                self.append_children(summary_slot, &[summary]);
                let content_slot = self.create_element(qual_name!("slot", html), Vec::new());
                self.set_user_agent_part(content_slot, UserAgentPart::DetailsContent);
                vec![summary_slot, content_slot]
            }
        };
        let root = self.attach_shadow_root(
            host,
            ShadowRootInit {
                closed: true,
                user_agent: true,
                ..ShadowRootInit::default()
            },
        );
        self.append_children(root, &content);
    }

    pub(crate) fn update_user_agent_shadow(&mut self, host: NodeId, changed: &QualName) {
        let Some(element) = self.doc.nodes[host].element_data() else {
            return;
        };
        if let (Some(Control::Details { open }), Some(root)) =
            (Control::of(element), element.shadow_root())
        {
            if changed.local == local_name!("open") {
                self.style_default_summary(root, open);
            }
            return;
        }
        let button_label = changed.local == local_name!("value") && element.is_button_input();
        if changed.local != local_name!("type") && !button_label {
            return;
        }
        self.remove_user_agent_shadow(host);
        if self.doc.nodes[host].flags.is_in_document() {
            self.build_user_agent_shadow(host);
        }
    }

    fn set_user_agent_part(&mut self, node: NodeId, part: UserAgentPart) {
        if let Some(element) = self.doc.nodes[node].element_data_mut() {
            element.set_user_agent_part(part);
        }
    }

    fn style_default_summary(&mut self, root: NodeId, open: bool) {
        let summary = self.doc.nodes[root]
            .first_child_id()
            .and_then(|slot| self.doc.nodes[slot].first_child_id());
        if let Some(summary) = summary {
            self.set_attribute(summary, qual_name!("style"), default_summary_style(open));
        }
    }

    fn remove_user_agent_shadow(&mut self, host: NodeId) {
        let Some(root) = self.user_agent_shadow(host) else {
            return;
        };
        for child in self.child_ids(root) {
            self.remove_node(child);
        }
        if let Some(element) = self.doc.nodes[host].element_data_mut() {
            element.set_shadow_root(None);
        }
        self.doc
            .insert_damage(host, crate::layout::damage::ALL_DAMAGE);
        self.doc.mark_ancestors_dirty(host);
    }

    fn user_agent_shadow(&self, host: NodeId) -> Option<NodeId> {
        let root = self.doc.nodes[host].element_data()?.shadow_root()?;
        matches!(
            &self.doc.nodes[root].data,
            NodeData::ShadowRoot { init, .. } if init.user_agent
        )
        .then_some(root)
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-file-upload-control
    pub fn set_file_input_label(&mut self, input: NodeId, names: &[String]) {
        let label = self
            .user_agent_shadow(input)
            .and_then(|root| self.doc.nodes[root].last_child_id())
            .and_then(|label| self.doc.nodes[label].first_child_id());
        let Some(label) = label else {
            return;
        };
        match names {
            [] => self.set_node_text(label, EMPTY_FILE_LABEL),
            [name] => self.set_node_text(label, name),
            _ => self.set_node_text(label, &format!("{} files selected.", names.len())),
        }
    }
}
