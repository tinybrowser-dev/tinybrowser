pub mod dom_string;
pub mod net;
pub mod node_id;
pub mod shell;
pub mod time;

pub use dom_string::DomString;
pub use node_id::NodeId;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HitResult {
    pub node_id: NodeId,
    pub x: f32,
    pub y: f32,
    pub is_text: bool,
}
