//! Which node the controller is on, and how it got there.

use ds5::hidraw::NodeState;
use ds5::{Link, Node, link};

/// How each node is linked, asked once per device.
#[derive(Default)]
pub(super) struct Links(pub(super) Vec<(Node, Link)>);

impl Links {
    pub(super) fn of(&mut self, node: &Node) -> Link {
        if let Some((_, link)) = self.0.iter().find(|(n, _)| n == node) {
            return *link;
        }
        let Some(link) = link::identify(node) else { return link::guess(node) };
        // Another device under the same name replaces the old one.
        self.0.retain(|(n, _)| n.path != node.path);
        self.0.push((node.clone(), link));
        link
    }
}

pub(super) struct Seen {
    /// The node a live pad is on.
    pub(super) active: Option<(Node, Link)>,
    pub(super) dongle_idle: bool,
}

/// Picks the node in use out of a probe: the current one while it is live,
/// else the first live one.
pub(super) fn look(nodes: &[(Node, NodeState)], current: Option<&std::path::Path>, mut link_of: impl FnMut(&Node) -> Link) -> Seen {
    let live = || nodes.iter().filter(|(_, s)| *s == NodeState::Flowing).map(|(n, _)| n);
    let active = live().find(|n| Some(n.path.as_path()) == current).or_else(|| live().next());
    let active = active.map(|n| (n.clone(), link_of(n)));
    let dongle_idle = active.is_none() && nodes.iter().any(|(n, s)| *s == NodeState::Silent && link_of(n) == Link::Dongle);
    Seen { active, dongle_idle }
}

/// Whether a report may leave the motors on (`DualSense::keep_motors`).
///
/// - On the cable that silences the vibration that comes from sound, so not
///   while there is any; `sound` is only asked while this app keeps writing
///   (`writing`), for it costs a `pw-dump`.
/// - Bluetooth takes no sound to the pad: nothing to silence.
/// - The dongle mixes both itself, if its firmware knows how.
pub(super) fn keeps_motors(link: Link, dongle: Option<bool>, writing: bool, sound: impl FnOnce() -> Option<bool>) -> bool {
    match link {
        Link::Cable => writing && sound() == Some(false),
        Link::Bluetooth => true,
        Link::Dongle => dongle == Some(true),
    }
}
