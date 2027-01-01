pub use gpui::layer_shell::*;

use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

pub(crate) fn wayland_layer(layer: Layer) -> zwlr_layer_shell_v1::Layer {
    match layer {
        Layer::Background => zwlr_layer_shell_v1::Layer::Background,
        Layer::Bottom => zwlr_layer_shell_v1::Layer::Bottom,
        Layer::Top => zwlr_layer_shell_v1::Layer::Top,
        Layer::Overlay => zwlr_layer_shell_v1::Layer::Overlay,
    }
}

pub(crate) fn wayland_anchor(anchor: Anchor) -> zwlr_layer_surface_v1::Anchor {
    zwlr_layer_surface_v1::Anchor::from_bits_truncate(anchor.bits())
}

/// namiOS: the size to ask for. Held at two opposite edges it's as long as there is room between
/// them, which is 0: a length asked for there is kept by the compositor when the screen's scale
/// or mode changes (niri 26.12, as the protocol has it).
pub(crate) fn layer_size(anchor: Anchor, width: u32, height: u32) -> (u32, u32) {
    let fills = |a, b| anchor.contains(a) && anchor.contains(b);
    (
        if fills(Anchor::LEFT, Anchor::RIGHT) { 0 } else { width },
        if fills(Anchor::TOP, Anchor::BOTTOM) { 0 } else { height },
    )
}

pub(crate) fn wayland_keyboard_interactivity(
    value: KeyboardInteractivity,
) -> zwlr_layer_surface_v1::KeyboardInteractivity {
    match value {
        KeyboardInteractivity::None => zwlr_layer_surface_v1::KeyboardInteractivity::None,
        KeyboardInteractivity::Exclusive => zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        KeyboardInteractivity::OnDemand => zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_at_opposite_edges_it_fills_what_is_between() {
        let (top, bottom, sides) = (Anchor::TOP, Anchor::BOTTOM, Anchor::LEFT | Anchor::RIGHT);
        assert_eq!(layer_size(top | sides, 1280, 30), (0, 30));
        assert_eq!(layer_size(top | bottom | sides, 1280, 800), (0, 0));
        assert_eq!(layer_size(top | bottom | Anchor::LEFT, 64, 800), (64, 0));
        assert_eq!(layer_size(bottom | Anchor::RIGHT, 300, 200), (300, 200));
        assert_eq!(layer_size(Anchor::empty(), 300, 200), (300, 200));
    }
}
