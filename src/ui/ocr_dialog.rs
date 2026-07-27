//! Non-modal OCR result dialog (loading → editable text / error).

use std::rc::Rc;

use relm4::gtk::{self, prelude::*};

/// Widgets for the OCR dialog; kept alive while the dialog is open.
pub struct OcrDialogWidgets {
    pub window: gtk::Window,
    spinner: gtk::Spinner,
    loading_label: gtk::Label,
    error_label: gtk::Label,
    scrolled: gtk::ScrolledWindow,
    text_view: gtk::TextView,
}

impl OcrDialogWidgets {
    pub fn present(parent: Option<&impl IsA<gtk::Window>>) -> Rc<Self> {
        let window = gtk::Window::builder()
            .title("OCR")
            .default_width(480)
            .default_height(360)
            .modal(false)
            .destroy_with_parent(true)
            .hide_on_close(true)
            .build();

        if let Some(parent) = parent {
            window.set_transient_for(Some(parent));
        }

        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(12);
        root.set_margin_end(12);

        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_size_request(-1, 48);

        let loading_label = gtk::Label::new(Some("Recognizing text…"));
        loading_label.set_halign(gtk::Align::Center);

        let error_label = gtk::Label::new(None);
        error_label.set_wrap(true);
        error_label.set_xalign(0.0);
        error_label.set_selectable(true);
        error_label.add_css_class("error");
        error_label.set_visible(false);

        let text_view = gtk::TextView::new();
        text_view.set_editable(true);
        text_view.set_wrap_mode(gtk::WrapMode::WordChar);
        text_view.set_left_margin(6);
        text_view.set_right_margin(6);
        text_view.set_top_margin(6);
        text_view.set_bottom_margin(6);

        let scrolled = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .child(&text_view)
            .build();
        scrolled.set_visible(false);

        let button_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        button_row.set_halign(gtk::Align::End);
        let close_button = gtk::Button::with_label("Close");
        button_row.append(&close_button);

        root.append(&spinner);
        root.append(&loading_label);
        root.append(&error_label);
        root.append(&scrolled);
        root.append(&button_row);
        window.set_child(Some(&root));

        let widgets = Rc::new(Self {
            window: window.clone(),
            spinner,
            loading_label,
            error_label,
            scrolled,
            text_view,
        });

        {
            let w = widgets.clone();
            close_button.connect_clicked(move |_| {
                w.window.close();
            });
        }

        widgets.window.present();
        widgets
    }

    pub fn set_loading(&self) {
        self.spinner.set_spinning(true);
        self.spinner.set_visible(true);
        self.loading_label.set_visible(true);
        self.error_label.set_visible(false);
        self.scrolled.set_visible(false);
        self.text_view.buffer().set_text("");
    }

    pub fn set_text(&self, text: &str) {
        self.spinner.set_spinning(false);
        self.spinner.set_visible(false);
        self.loading_label.set_visible(false);
        self.error_label.set_visible(false);
        self.scrolled.set_visible(true);
        self.text_view.buffer().set_text(text);
    }

    pub fn set_error(&self, message: &str) {
        self.spinner.set_spinning(false);
        self.spinner.set_visible(false);
        self.loading_label.set_visible(false);
        self.error_label.set_label(message);
        self.error_label.set_visible(true);
        self.scrolled.set_visible(false);
        self.text_view.buffer().set_text("");
    }
}
