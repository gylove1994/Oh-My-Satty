use std::process::{Command, Stdio};

use relm4::{
    Component, ComponentParts, ComponentSender,
    gtk::{self, gdk, gdk_pixbuf, prelude::*},
};

use crate::configuration::APP_CONFIG;

const ZOOM_MIN: f64 = 0.25;
const ZOOM_MAX: f64 = 4.0;
const ZOOM_STEP: f64 = 1.1;
const OPACITY_MIN: f64 = 0.15;
const OPACITY_MAX: f64 = 1.0;

pub struct PinWindowInit {
    pub pixbuf: gtk::gdk_pixbuf::Pixbuf,
}

#[derive(Debug)]
pub enum PinWindowInput {
    Close,
    SetZoom(f64),
    ZoomBy(f64),
    SetOpacity(f64),
    NudgeOpacity(f64),
    UnlockUpdating,
}

#[derive(Debug)]
pub enum PinWindowOutput {
    Closed,
}

pub struct PinWindow {
    closed: bool,
    updating: bool,
    base_width: i32,
    base_height: i32,
    zoom: f64,
    opacity: f64,
    pixbuf: gdk_pixbuf::Pixbuf,
    picture: gtk::Picture,
    zoom_scale: gtk::Scale,
    opacity_scale: gtk::Scale,
    niri_window_id: Option<u64>,
}

/// Logical window size for a pinned image: apply `input-scale`, then cap to 80% of the monitor.
pub fn pin_window_size(
    img_w: i32,
    img_h: i32,
    monitor: Option<(i32, i32)>,
    scale: f32,
) -> (i32, i32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let mut w = (img_w as f32 / scale).max(1.0);
    let mut h = (img_h as f32 / scale).max(1.0);
    if let Some((mw, mh)) = monitor {
        let max_w = (mw as f32 * 0.8).max(1.0);
        let max_h = (mh as f32 * 0.8).max(1.0);
        if w > max_w || h > max_h {
            let factor = (max_w / w).min(max_h / h);
            w *= factor;
            h *= factor;
        }
    }
    (w.round().max(1.0) as i32, h.round().max(1.0) as i32)
}

pub fn clamp_zoom(zoom: f64) -> f64 {
    zoom.clamp(ZOOM_MIN, ZOOM_MAX)
}

pub fn clamp_opacity(opacity: f64) -> f64 {
    opacity.clamp(OPACITY_MIN, OPACITY_MAX)
}

fn apply_picture_size(
    picture: &gtk::Picture,
    pixbuf: &gdk_pixbuf::Pixbuf,
    width: i32,
    height: i32,
) {
    let width = width.max(1);
    let height = height.max(1);
    let shown = if pixbuf.width() == width && pixbuf.height() == height {
        pixbuf.clone()
    } else {
        pixbuf
            .scale_simple(width, height, gdk_pixbuf::InterpType::Bilinear)
            .unwrap_or_else(|| pixbuf.clone())
    };
    picture.set_paintable(Some(&gdk::Texture::for_pixbuf(&shown)));
    // Intrinsic size now matches `shown`; don't keep a larger size-request.
    picture.set_size_request(-1, -1);
    picture.set_can_shrink(false);
}

fn pin_window_id_from_json(bytes: &[u8]) -> Option<u64> {
    let windows: Vec<serde_json::Value> = serde_json::from_slice(bytes).ok()?;
    windows.into_iter().find_map(|window| {
        let title = window.get("title")?.as_str()?;
        if title == "Pin" {
            window.get("id")?.as_u64()
        } else {
            None
        }
    })
}

fn lookup_niri_pin_window_id() -> Option<u64> {
    let output = Command::new("niri")
        .args(["msg", "-j", "windows"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if output.status.success() {
        pin_window_id_from_json(&output.stdout)
    } else {
        None
    }
}

fn request_compositor_resize(id: u64, width: i32, height: i32) {
    let id = id.to_string();
    std::thread::spawn(move || {
        for (action, size) in [("set-window-width", width), ("set-window-height", height)] {
            let _ = Command::new("niri")
                .args(["msg", "action", action, "--id", &id, &size.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

fn primary_monitor_size() -> Option<(i32, i32)> {
    let display = gdk::Display::default()?;
    let monitor = display
        .monitors()
        .item(0)?
        .downcast::<gdk::Monitor>()
        .ok()?;
    let g = monitor.geometry();
    Some((g.width(), g.height()))
}

impl PinWindow {
    fn apply_visuals(&mut self, root: &gtk::Window) {
        let (width, height) = self.window_size_for_zoom();
        apply_picture_size(&self.picture, &self.pixbuf, width, height);
        // GTK4: <=0 resets to the child's current natural size so the
        // window can shrink after the paintable got smaller.
        root.set_default_size(-1, -1);
        root.set_default_size(width, height);
        root.queue_resize();
        root.set_opacity(self.opacity);
        if std::env::var_os("NIRI_SOCKET").is_some() {
            if self.niri_window_id.is_none() {
                self.niri_window_id = lookup_niri_pin_window_id();
            }
            if let Some(id) = self.niri_window_id {
                request_compositor_resize(id, width, height);
            }
        }
    }

    fn window_size_for_zoom(&self) -> (i32, i32) {
        let mut width = ((self.base_width as f64) * self.zoom).round().max(1.0);
        let mut height = ((self.base_height as f64) * self.zoom).round().max(1.0);
        if let Some((mw, mh)) = primary_monitor_size() {
            let max_w = mw as f64;
            let max_h = mh as f64;
            if width > max_w || height > max_h {
                let factor = (max_w / width).min(max_h / height);
                width *= factor;
                height *= factor;
            }
        }
        (width.round().max(1.0) as i32, height.round().max(1.0) as i32)
    }

    fn sync_controls(&mut self) {
        self.updating = true;
        self.zoom_scale.set_value(self.zoom * 100.0);
        self.opacity_scale.set_value(self.opacity * 100.0);
    }

    fn queue_unlock(sender: &ComponentSender<Self>) {
        let sender = sender.clone();
        gtk::glib::idle_add_local_once(move || {
            sender.input(PinWindowInput::UnlockUpdating);
        });
    }
}

#[relm4::component(pub)]
impl Component for PinWindow {
    type Init = PinWindowInit;
    type Input = PinWindowInput;
    type Output = PinWindowOutput;
    type CommandOutput = ();

    view! {
        #[root]
        gtk::Window {
            set_title: Some("Pin"),
            set_decorated: false,
            set_resizable: true,
            set_modal: false,
            add_css_class: "pin-window",

            connect_close_request[sender] => move |_| {
                sender.input(PinWindowInput::Close);
                gtk::glib::Propagation::Stop
            },

            add_controller = gtk::EventControllerKey {
                connect_key_pressed[sender] => move |_, key, _, _| {
                    if key == gdk::Key::Escape {
                        sender.input(PinWindowInput::Close);
                        gtk::glib::Propagation::Stop
                    } else if matches!(key, gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add) {
                        sender.input(PinWindowInput::ZoomBy(ZOOM_STEP));
                        gtk::glib::Propagation::Stop
                    } else if matches!(key, gdk::Key::minus | gdk::Key::KP_Subtract) {
                        sender.input(PinWindowInput::ZoomBy(1.0 / ZOOM_STEP));
                        gtk::glib::Propagation::Stop
                    } else {
                        gtk::glib::Propagation::Proceed
                    }
                }
            },

            gtk::Overlay {
                #[name(picture)]
                gtk::Picture {
                    set_paintable: Some(&gdk::Texture::for_pixbuf(&pixbuf)),
                    set_can_shrink: false,

                    add_controller = gtk::GestureClick {
                        connect_released[sender] => move |_, n_press, _, _| {
                            if n_press >= 2 {
                                sender.input(PinWindowInput::Close);
                            }
                        }
                    },

                    add_controller = gtk::EventControllerScroll {
                        set_flags: gtk::EventControllerScrollFlags::VERTICAL,
                        connect_scroll[sender] => move |controller, _, dy| {
                            if dy == 0.0 {
                                return gtk::glib::Propagation::Proceed;
                            }
                            let dy = dy.clamp(-3.0, 3.0);
                            let shift = controller
                                .current_event_state()
                                .contains(gdk::ModifierType::SHIFT_MASK);
                            if shift {
                                sender.input(PinWindowInput::NudgeOpacity((-dy * 0.04).clamp(-0.2, 0.2)));
                            } else {
                                sender.input(PinWindowInput::ZoomBy(ZOOM_STEP.powf(-dy)));
                            }
                            gtk::glib::Propagation::Stop
                        }
                    },
                },

                add_overlay = &gtk::Button {
                    set_icon_name: "dismiss-regular",
                    set_tooltip_text: Some("Close (Esc)"),
                    set_halign: gtk::Align::End,
                    set_valign: gtk::Align::Start,
                    set_margin_top: 6,
                    set_margin_end: 6,
                    add_css_class: "circular",
                    add_css_class: "pin-close",
                    set_focus_on_click: false,
                    connect_clicked => PinWindowInput::Close,
                },

                add_overlay = &gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 6,
                    set_halign: gtk::Align::Center,
                    set_valign: gtk::Align::End,
                    set_margin_bottom: 8,
                    add_css_class: "pin-controls",

                    gtk::Button {
                        set_label: "−",
                        set_tooltip_text: Some("Zoom out"),
                        set_focus_on_click: false,
                        connect_clicked => PinWindowInput::ZoomBy(1.0 / ZOOM_STEP),
                    },
                    gtk::Label {
                        set_label: "Scale",
                    },
                    #[name(zoom_scale)]
                    gtk::Scale {
                        set_orientation: gtk::Orientation::Horizontal,
                        set_adjustment: &gtk::Adjustment::new(
                            100.0,
                            ZOOM_MIN * 100.0,
                            ZOOM_MAX * 100.0,
                            5.0,
                            25.0,
                            0.0,
                        ),
                        set_digits: 0,
                        set_draw_value: true,
                        set_value_pos: gtk::PositionType::Right,
                        set_width_request: 110,
                        set_tooltip_text: Some("Window scale (scroll)"),
                        connect_value_changed[sender] => move |scale| {
                            sender.input(PinWindowInput::SetZoom(scale.value() / 100.0));
                        },
                    },
                    gtk::Button {
                        set_label: "+",
                        set_tooltip_text: Some("Zoom in"),
                        set_focus_on_click: false,
                        connect_clicked => PinWindowInput::ZoomBy(ZOOM_STEP),
                    },
                    gtk::Separator {
                        set_orientation: gtk::Orientation::Vertical,
                    },
                    gtk::Label {
                        set_label: "Opacity",
                    },
                    #[name(opacity_scale)]
                    gtk::Scale {
                        set_orientation: gtk::Orientation::Horizontal,
                        set_adjustment: &gtk::Adjustment::new(
                            100.0,
                            OPACITY_MIN * 100.0,
                            OPACITY_MAX * 100.0,
                            5.0,
                            10.0,
                            0.0,
                        ),
                        set_digits: 0,
                        set_draw_value: true,
                        set_value_pos: gtk::PositionType::Right,
                        set_width_request: 90,
                        set_tooltip_text: Some("Opacity (Shift+scroll)"),
                        connect_value_changed[sender] => move |scale| {
                            sender.input(PinWindowInput::SetOpacity(scale.value() / 100.0));
                        },
                    },
                },
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let pixbuf = init.pixbuf;
        let scale = APP_CONFIG.read().input_scale().unwrap_or(1.0);
        let (width, height) = pin_window_size(
            pixbuf.width(),
            pixbuf.height(),
            primary_monitor_size(),
            scale,
        );
        root.set_default_size(width, height);
        root.set_opacity(1.0);

        let mut model = PinWindow {
            closed: false,
            updating: false,
            base_width: width,
            base_height: height,
            zoom: 1.0,
            opacity: 1.0,
            pixbuf: pixbuf.clone(),
            picture: gtk::Picture::new(),
            zoom_scale: gtk::Scale::default(),
            opacity_scale: gtk::Scale::default(),
            niri_window_id: None,
        };
        let widgets = view_output!();
        model.picture = widgets.picture.clone();
        model.zoom_scale = widgets.zoom_scale.clone();
        model.opacity_scale = widgets.opacity_scale.clone();
        apply_picture_size(&model.picture, &model.pixbuf, width, height);

        relm4::main_application().add_window(&root);
        root.present();

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            PinWindowInput::UnlockUpdating => {
                self.updating = false;
            }
            PinWindowInput::Close => {
                if self.closed {
                    return;
                }
                self.closed = true;
                root.close();
                let _ = sender.output(PinWindowOutput::Closed);
                relm4::main_application().quit();
            }
            PinWindowInput::SetZoom(zoom) => {
                if self.updating {
                    return;
                }
                let zoom = clamp_zoom(zoom);
                if (self.zoom - zoom).abs() < 0.000_1 {
                    return;
                }
                self.zoom = zoom;
                self.sync_controls();
                self.apply_visuals(root);
                Self::queue_unlock(&sender);
            }
            PinWindowInput::ZoomBy(factor) => {
                if self.updating || !factor.is_finite() || factor <= 0.0 {
                    return;
                }
                self.zoom = clamp_zoom(self.zoom * factor);
                self.sync_controls();
                self.apply_visuals(root);
                Self::queue_unlock(&sender);
            }
            PinWindowInput::SetOpacity(opacity) => {
                if self.updating {
                    return;
                }
                let opacity = clamp_opacity(opacity);
                if (self.opacity - opacity).abs() < 0.000_1 {
                    return;
                }
                self.opacity = opacity;
                self.sync_controls();
                self.apply_visuals(root);
                Self::queue_unlock(&sender);
            }
            PinWindowInput::NudgeOpacity(delta) => {
                if self.updating {
                    return;
                }
                self.opacity = clamp_opacity(self.opacity + delta);
                self.sync_controls();
                self.apply_visuals(root);
                Self::queue_unlock(&sender);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_opacity, clamp_zoom, pin_window_size};

    #[test]
    fn uses_input_scale_and_keeps_aspect() {
        assert_eq!(pin_window_size(400, 200, None, 2.0), (200, 100));
    }

    #[test]
    fn caps_to_80_percent_of_monitor() {
        assert_eq!(
            pin_window_size(2000, 1000, Some((1000, 1000)), 1.0),
            (800, 400)
        );
    }

    #[test]
    fn rejects_non_positive_scale() {
        assert_eq!(pin_window_size(10, 10, None, 0.0), (10, 10));
    }

    #[test]
    fn clamp_zoom_respects_bounds() {
        assert_eq!(clamp_zoom(0.01), 0.25);
        assert_eq!(clamp_zoom(8.0), 4.0);
        assert_eq!(clamp_zoom(1.5), 1.5);
    }

    #[test]
    fn clamp_opacity_respects_bounds() {
        assert_eq!(clamp_opacity(0.0), 0.15);
        assert_eq!(clamp_opacity(1.5), 1.0);
        assert_eq!(clamp_opacity(0.5), 0.5);
    }

    #[test]
    fn pin_window_id_matches_title_only() {
        let json = br#"[{"id": 7, "title": "Satty", "is_focused": true},{"id": 9, "title": "Pin", "is_focused": false}]"#;
        assert_eq!(super::pin_window_id_from_json(json), Some(9));
    }

    #[test]
    fn pin_window_id_absent_when_no_pin() {
        let json = br#"[{"id": 7, "title": "Firefox", "is_focused": true}]"#;
        assert_eq!(super::pin_window_id_from_json(json), None);
    }
}
