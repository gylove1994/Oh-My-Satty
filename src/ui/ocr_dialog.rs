//! Non-modal OCR result dialog: loading → editable plain text, Copy keeps it open.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use relm4::gtk::prelude::*;
use relm4::{
    Component, ComponentParts, ComponentSender, RelmWidgetExt,
    gtk::{self, glib},
};

use crate::clipboard;
use crate::configuration::APP_CONFIG;
use crate::notification::log_result;
use crate::ocr::{OcrError, UreqTransport, extract_plain_text, validate_settings};

#[derive(Debug)]
pub struct OcrDialogInit {
    pub image_png: Vec<u8>,
}

#[derive(Debug)]
pub enum OcrDialogInput {
    Copy,
    Close,
    RecognitionFinished {
        generation: u64,
        result: Result<String, String>,
    },
}

#[derive(Debug)]
pub enum OcrDialogOutput {
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogPhase {
    Loading,
    Ready,
    Guidance,
}

pub struct OcrDialog {
    phase: DialogPhase,
    buffer: gtk::TextBuffer,
    status_message: String,
    cancelled: Arc<AtomicBool>,
    generation: u64,
}

impl OcrDialog {
    fn start_recognition(&mut self, image_png: Vec<u8>, sender: ComponentSender<Self>) {
        let settings = APP_CONFIG.read().ocr().clone();
        if let Err(OcrError::NotConfigured) = validate_settings(&settings) {
            self.phase = DialogPhase::Guidance;
            self.status_message = OcrError::NotConfigured.to_string();
            self.buffer.set_text("");
            return;
        }

        self.phase = DialogPhase::Loading;
        self.status_message = "Recognizing text…".into();
        self.buffer.set_text("");
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.cancelled.store(false, Ordering::SeqCst);
        let cancelled = self.cancelled.clone();

        thread::spawn(move || {
            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            let result = extract_plain_text(&settings, &image_png, &UreqTransport)
                .map_err(|e| e.to_string());
            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            sender.input(OcrDialogInput::RecognitionFinished { generation, result });
        });
    }
}

#[relm4::component(pub)]
impl Component for OcrDialog {
    type Init = OcrDialogInit;
    type Input = OcrDialogInput;
    type Output = OcrDialogOutput;
    type CommandOutput = ();

    view! {
        #[root]
        #[name(window)]
        gtk::Window {
            set_title: Some("OCR"),
            set_default_width: 520,
            set_default_height: 420,
            set_modal: false,
            set_hide_on_close: true,
            connect_close_request[sender] => move |_| {
                sender.input(OcrDialogInput::Close);
                glib::Propagation::Stop
            },

            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 8,
                set_margin_all: 12,

                gtk::Label {
                    set_halign: gtk::Align::Start,
                    set_wrap: true,
                    #[watch]
                    set_visible: model.phase != DialogPhase::Ready,
                    #[watch]
                    set_label: &model.status_message,
                },

                gtk::Spinner {
                    #[watch]
                    set_spinning: model.phase == DialogPhase::Loading,
                    #[watch]
                    set_visible: model.phase == DialogPhase::Loading,
                    set_halign: gtk::Align::Center,
                },

                gtk::ScrolledWindow {
                    set_vexpand: true,
                    set_hexpand: true,
                    #[watch]
                    set_visible: model.phase == DialogPhase::Ready,

                    #[name(text_view)]
                    gtk::TextView {
                        set_buffer: Some(&model.buffer),
                        set_editable: true,
                        set_cursor_visible: true,
                        set_wrap_mode: gtk::WrapMode::WordChar,
                        set_monospace: true,
                    },
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 8,
                    set_halign: gtk::Align::End,

                    gtk::Button {
                        set_label: "Copy",
                        #[watch]
                        set_sensitive: model.phase == DialogPhase::Ready,
                        connect_clicked[sender] => move |_| {
                            sender.input(OcrDialogInput::Copy);
                        },
                    },
                    gtk::Button {
                        set_label: "Close",
                        connect_clicked[sender] => move |_| {
                            sender.input(OcrDialogInput::Close);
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
        let mut model = OcrDialog {
            phase: DialogPhase::Loading,
            buffer: gtk::TextBuffer::new(None),
            status_message: "Recognizing text…".into(),
            cancelled: Arc::new(AtomicBool::new(false)),
            generation: 0,
        };
        model.start_recognition(init.image_png, sender.clone());

        let widgets = view_output!();
        // Caller presents after setting transient-for (non-modal, parented window).

        ComponentParts { model, widgets }
    }

    fn update(&mut self, msg: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match msg {
            OcrDialogInput::Copy => {
                let (start, end) = self.buffer.bounds();
                let text = self.buffer.text(&start, &end, false);
                match clipboard::copy_text(text.as_str()) {
                    Ok(()) => log_result(
                        "OCR text copied to clipboard.",
                        !APP_CONFIG.read().disable_notifications(),
                    ),
                    Err(e) => log_result(
                        &format!("Error copying OCR text: {e}"),
                        !APP_CONFIG.read().disable_notifications(),
                    ),
                }
                // Keep dialog open and editable — Copy must not close.
            }
            OcrDialogInput::Close => {
                self.cancelled.store(true, Ordering::SeqCst);
                root.close();
                sender.output(OcrDialogOutput::Closed).ok();
            }
            OcrDialogInput::RecognitionFinished { generation, result } => {
                if generation != self.generation || self.cancelled.load(Ordering::SeqCst) {
                    return;
                }
                match result {
                    Ok(text) => {
                        self.phase = DialogPhase::Ready;
                        self.status_message.clear();
                        self.buffer.set_text(&text);
                    }
                    Err(message) => {
                        self.phase = DialogPhase::Guidance;
                        self.status_message = message;
                        self.buffer.set_text("");
                    }
                }
            }
        }
    }
}
