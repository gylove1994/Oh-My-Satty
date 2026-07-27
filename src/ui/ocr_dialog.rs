use relm4::{
    ComponentParts, ComponentSender, RelmWidgetExt, SimpleComponent,
    gtk::{self, prelude::*},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrDialogViewState {
    Loading,
    Ready,
    Error,
}

pub struct OcrDialog {
    view_state: OcrDialogViewState,
    status_text: String,
    buffer: gtk::TextBuffer,
}

#[derive(Debug)]
pub enum OcrDialogInput {
    SetText(String),
    SetError(String),
    CopyClicked,
    CloseRequested,
}

#[derive(Debug)]
pub enum OcrDialogOutput {
    Closed,
    CopyText(String),
}

#[relm4::component(pub)]
impl SimpleComponent for OcrDialog {
    type Init = ();
    type Input = OcrDialogInput;
    type Output = OcrDialogOutput;

    view! {
        #[root]
        gtk::Window {
            set_title: Some("OCR"),
            set_default_width: 480,
            set_default_height: 360,
            set_modal: false,
            set_destroy_with_parent: true,

            connect_close_request[sender] => move |_| {
                // Parent cancels in-flight OCR and drops this controller (destroys window).
                sender.input(OcrDialogInput::CloseRequested);
                gtk::glib::Propagation::Stop
            },

            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 8,
                set_margin_all: 12,

                gtk::Label {
                    set_halign: gtk::Align::Start,
                    #[watch]
                    set_label: &model.status_text,
                    set_wrap: true,
                },

                gtk::Spinner {
                    #[watch]
                    set_spinning: model.view_state == OcrDialogViewState::Loading,
                    #[watch]
                    set_visible: model.view_state == OcrDialogViewState::Loading,
                    set_halign: gtk::Align::Center,
                    set_margin_top: 8,
                    set_margin_bottom: 8,
                },

                gtk::ScrolledWindow {
                    set_vexpand: true,
                    set_hexpand: true,
                    #[watch]
                    set_visible: model.view_state != OcrDialogViewState::Loading,

                    #[local_ref]
                    text_view -> gtk::TextView {
                        set_buffer: Some(&model.buffer),
                        set_editable: true,
                        set_wrap_mode: gtk::WrapMode::WordChar,
                        set_monospace: true,
                        #[watch]
                        set_sensitive: model.view_state == OcrDialogViewState::Ready,
                    },
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 8,
                    set_halign: gtk::Align::End,

                    gtk::Button {
                        set_label: "Copy",
                        #[watch]
                        set_sensitive: model.view_state == OcrDialogViewState::Ready,
                        connect_clicked => OcrDialogInput::CopyClicked,
                    },
                    gtk::Button {
                        set_label: "Close",
                        connect_clicked => OcrDialogInput::CloseRequested,
                    },
                },
            },
        }
    }

    fn init(
        _: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let buffer = gtk::TextBuffer::new(None);
        let model = Self {
            view_state: OcrDialogViewState::Loading,
            status_text: "Recognizing text…".into(),
            buffer,
        };

        let text_view = gtk::TextView::new();
        let widgets = view_output!();
        let _ = root;
        let _ = sender;
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            OcrDialogInput::SetText(text) => {
                self.view_state = OcrDialogViewState::Ready;
                if text.is_empty() {
                    self.status_text = "No text found.".into();
                    self.buffer.set_text("");
                } else {
                    self.status_text = "Recognition complete. Edit and copy as needed.".into();
                    self.buffer.set_text(&text);
                }
            }
            OcrDialogInput::SetError(message) => {
                self.view_state = OcrDialogViewState::Error;
                self.status_text = message;
                self.buffer.set_text("");
            }
            OcrDialogInput::CopyClicked => {
                let (start, end) = self.buffer.bounds();
                let text = self.buffer.text(&start, &end, false).to_string();
                let _ = sender.output(OcrDialogOutput::CopyText(text));
            }
            OcrDialogInput::CloseRequested => {
                let _ = sender.output(OcrDialogOutput::Closed);
            }
        }
    }
}
