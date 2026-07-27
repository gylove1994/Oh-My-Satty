use relm4::{
    ComponentParts, ComponentSender, RelmWidgetExt, SimpleComponent,
    gtk::{self, prelude::*},
};

#[derive(Debug, Clone)]
pub enum OcrDialogState {
    Loading,
    Text(String),
    Error(String),
}

pub struct OcrDialog {
    state: OcrDialogState,
    title: String,
    buffer: gtk::TextBuffer,
}

#[derive(Debug)]
pub enum OcrDialogInput {
    SetState(OcrDialogState),
    Close,
}

#[derive(Debug)]
pub enum OcrDialogOutput {
    Closed,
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
            set_hide_on_close: true,

            connect_close_request[sender] => move |_| {
                sender.input(OcrDialogInput::Close);
                gtk::glib::Propagation::Proceed
            },

            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 8,
                set_margin_all: 12,

                gtk::Label {
                    #[watch]
                    set_label: &model.title,
                    set_halign: gtk::Align::Start,
                    set_wrap: true,
                },

                gtk::Spinner {
                    #[watch]
                    set_spinning: matches!(model.state, OcrDialogState::Loading),
                    #[watch]
                    set_visible: matches!(model.state, OcrDialogState::Loading),
                    set_halign: gtk::Align::Center,
                    set_margin_top: 24,
                    set_margin_bottom: 24,
                },

                gtk::ScrolledWindow {
                    set_vexpand: true,
                    set_hexpand: true,
                    #[watch]
                    set_visible: !matches!(model.state, OcrDialogState::Loading),

                    #[name(text_view)]
                    gtk::TextView {
                        set_wrap_mode: gtk::WrapMode::WordChar,
                        set_monospace: true,
                        set_buffer: Some(&model.buffer),
                        #[watch]
                        set_editable: matches!(model.state, OcrDialogState::Text(_)),
                        #[watch]
                        set_cursor_visible: matches!(model.state, OcrDialogState::Text(_)),
                    }
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_halign: gtk::Align::End,
                    set_spacing: 8,

                    gtk::Button {
                        set_label: "Close",
                        connect_clicked => OcrDialogInput::Close,
                    },
                }
            }
        }
    }

    fn init(
        _: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = OcrDialog {
            state: OcrDialogState::Loading,
            title: "Recognizing text…".into(),
            buffer: gtk::TextBuffer::new(None::<&gtk::TextTagTable>),
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            OcrDialogInput::SetState(state) => {
                self.title = match &state {
                    OcrDialogState::Loading => "Recognizing text…".into(),
                    OcrDialogState::Text(_) => "OCR result (editable)".into(),
                    OcrDialogState::Error(_) => "OCR".into(),
                };
                match &state {
                    OcrDialogState::Loading => self.buffer.set_text(""),
                    OcrDialogState::Text(text) | OcrDialogState::Error(text) => {
                        self.buffer.set_text(text);
                    }
                }
                self.state = state;
            }
            OcrDialogInput::Close => {
                let _ = sender.output(OcrDialogOutput::Closed);
            }
        }
    }
}
