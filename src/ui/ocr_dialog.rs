use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use relm4::{
    Component, ComponentParts, ComponentSender, RelmWidgetExt,
    gtk::{self, prelude::*},
};
use tokio::sync::oneshot;

use crate::configuration::APP_CONFIG;
use crate::ocr::{OcrError, OcrSettings, ReqwestTransport, recognize_text};

pub enum OcrDialogInit {
    /// Open in loading state; recognition starts when [`OcrDialogInput::Start`] arrives
    /// (after the caller re-reads crop / encodes PNG).
    Pending {
        /// Parent annotation window so compositors (e.g. niri) treat this as a dialog and float it.
        parent: Option<gtk::Window>,
    },
}

#[derive(Debug)]
pub enum OcrDialogInput {
    /// Begin recognition with PNG bytes prepared immediately before send.
    Start {
        image_png: Vec<u8>,
    },
    RecognitionFinished(Result<String, String>),
    Copy,
    Close,
}

#[derive(Debug)]
pub enum OcrDialogOutput {
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DialogBody {
    Loading,
    Text(String),
    Error(String),
}

pub struct OcrDialog {
    body: DialogBody,
    cancelled: Arc<AtomicBool>,
    cancel_tx: Option<oneshot::Sender<()>>,
    window: gtk::Window,
    text_buffer: gtk::TextBuffer,
}

#[relm4::component(pub)]
impl Component for OcrDialog {
    type Init = OcrDialogInit;
    type Input = OcrDialogInput;
    type Output = OcrDialogOutput;
    type CommandOutput = ();

    view! {
        #[root]
        gtk::Window {
            set_title: Some("OCR"),
            set_default_width: 520,
            set_default_height: 360,
            set_modal: false,
            set_hide_on_close: true,
            set_destroy_with_parent: true,

            connect_close_request[sender, cancelled = model.cancelled.clone()] => move |_| {
                cancelled.store(true, Ordering::SeqCst);
                sender.input(OcrDialogInput::Close);
                gtk::glib::Propagation::Proceed
            },

            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 8,
                set_margin_all: 12,

                gtk::Label {
                    set_halign: gtk::Align::Start,
                    set_label: "Extracted text",
                    add_css_class: "title-4",
                },

                #[name(stack)]
                gtk::Stack {
                    set_vexpand: true,

                    #[name(loading_page)]
                    gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_valign: gtk::Align::Center,
                        set_halign: gtk::Align::Center,
                        set_spacing: 8,

                        gtk::Spinner {
                            set_spinning: true,
                            set_width_request: 32,
                            set_height_request: 32,
                        },
                        gtk::Label {
                            set_label: "Running OCR…",
                        },
                    },

                    #[name(text_page)]
                    gtk::ScrolledWindow {
                        set_vexpand: true,
                        set_hexpand: true,
                        set_min_content_height: 200,

                        #[name(text_view)]
                        gtk::TextView {
                            set_buffer: Some(&model.text_buffer),
                            set_editable: true,
                            set_wrap_mode: gtk::WrapMode::WordChar,
                            set_monospace: true,
                            set_left_margin: 6,
                            set_right_margin: 6,
                            set_top_margin: 6,
                            set_bottom_margin: 6,
                        },
                    },

                    #[name(error_page)]
                    gtk::ScrolledWindow {
                        set_vexpand: true,
                        set_hexpand: true,

                        #[name(error_label)]
                        gtk::Label {
                            set_wrap: true,
                            set_xalign: 0.0,
                            set_selectable: true,
                            set_margin_all: 6,
                            add_css_class: "error",
                        },
                    },
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 8,
                    set_halign: gtk::Align::End,

                    #[name(copy_button)]
                    gtk::Button {
                        set_label: "Copy",
                        connect_clicked => OcrDialogInput::Copy,
                    },
                    gtk::Button {
                        set_label: "Close",
                        connect_clicked => OcrDialogInput::Close,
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
        let _ = sender;
        let cancelled = Arc::new(AtomicBool::new(false));
        let text_buffer = gtk::TextBuffer::new(None::<&gtk::TextTagTable>);
        let mut model = OcrDialog {
            body: DialogBody::Loading,
            cancelled,
            cancel_tx: None,
            window: root.clone(),
            text_buffer,
        };
        let widgets = view_output!();

        match init {
            OcrDialogInit::Pending { parent } => {
                if let Some(parent) = parent {
                    root.set_transient_for(Some(&parent));
                }
                // Fast path: show not-configured guidance immediately without waiting for encode.
                let settings = APP_CONFIG.read().ocr().clone();
                if let Err(err) = crate::ocr::resolve_settings(&settings) {
                    model.body = DialogBody::Error(err.dialog_message());
                }
            }
        }

        // Register with GtkApplication so Wayland app_id matches the main window.
        relm4::main_application().add_window(&root);

        sync_body_widgets(&widgets, &model.body);
        root.present();

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, _root: &Self::Root) {
        match message {
            OcrDialogInput::Start { image_png } => {
                if self.cancelled.load(Ordering::SeqCst) {
                    return;
                }
                // Already showing not-configured (or another terminal state).
                if !matches!(self.body, DialogBody::Loading) {
                    return;
                }

                let settings = APP_CONFIG.read().ocr().clone();
                match start_recognition(settings, image_png, self.cancelled.clone(), sender.clone())
                {
                    StartOutcome::NotConfigured(msg) => {
                        self.body = DialogBody::Error(msg);
                    }
                    StartOutcome::Started(cancel_tx) => {
                        self.cancel_tx = Some(cancel_tx);
                    }
                }
            }
            OcrDialogInput::RecognitionFinished(result) => {
                if self.cancelled.load(Ordering::SeqCst) {
                    return;
                }
                self.cancel_tx = None;
                self.body = match result {
                    Ok(text) => {
                        self.text_buffer.set_text(&text);
                        DialogBody::Text(text)
                    }
                    Err(msg) => DialogBody::Error(msg),
                };
            }
            OcrDialogInput::Copy => {
                if matches!(self.body, DialogBody::Text(_)) {
                    let (start, end) = self.text_buffer.bounds();
                    let text = self.text_buffer.text(&start, &end, false);
                    copy_text_to_clipboard(text.as_str());
                }
            }
            OcrDialogInput::Close => {
                if self.cancelled.swap(true, Ordering::SeqCst) {
                    // Already closing (button + window close-request can both fire).
                    return;
                }
                // Cancel in-flight HTTP; intentional cancel is not shown as an error.
                if let Some(cancel_tx) = self.cancel_tx.take() {
                    let _ = cancel_tx.send(());
                }
                self.window.close();
                let _ = sender.output(OcrDialogOutput::Closed);
            }
        }
    }

    fn pre_view() {
        sync_body_widgets(widgets, &model.body);
    }
}

enum StartOutcome {
    NotConfigured(String),
    Started(oneshot::Sender<()>),
}

fn start_recognition(
    settings: OcrSettings,
    image_png: Vec<u8>,
    cancelled: Arc<AtomicBool>,
    sender: ComponentSender<OcrDialog>,
) -> StartOutcome {
    // Fast path: validate before spawning so the dialog can show guidance immediately.
    if let Err(err) = crate::ocr::resolve_settings(&settings) {
        return StartOutcome::NotConfigured(err.dialog_message());
    }

    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

    relm4::spawn(async move {
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        let transport = ReqwestTransport::new();
        let result = recognize_text(&image_png, &settings, &transport, async move {
            let _ = cancel_rx.await;
        })
        .await;

        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        // Intentional cancel after dismiss must not surface as an error.
        if matches!(result, Err(OcrError::Cancelled)) {
            return;
        }
        let mapped = result.map_err(|e: OcrError| e.dialog_message());
        sender.input(OcrDialogInput::RecognitionFinished(mapped));
    });

    StartOutcome::Started(cancel_tx)
}

fn sync_body_widgets(widgets: &OcrDialogWidgets, body: &DialogBody) {
    match body {
        DialogBody::Loading => {
            widgets.stack.set_visible_child(&widgets.loading_page);
            widgets.copy_button.set_sensitive(false);
        }
        DialogBody::Text(_) => {
            widgets.stack.set_visible_child(&widgets.text_page);
            widgets.copy_button.set_sensitive(true);
        }
        DialogBody::Error(msg) => {
            widgets.stack.set_visible_child(&widgets.error_page);
            widgets.error_label.set_text(msg);
            widgets.copy_button.set_sensitive(false);
        }
    }
}

fn copy_text_to_clipboard(text: &str) {
    if let Some(cmd) = APP_CONFIG.read().copy_command().cloned() {
        match std::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            Ok(mut child) => {
                if let Some(stdin) = child.stdin.as_mut() {
                    use std::io::Write;
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
            }
            Err(e) => eprintln!("OCR copy-command failed: {e}"),
        }
        return;
    }

    if let Some(display) = gtk::gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}
