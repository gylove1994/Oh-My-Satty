//! Non-modal OCR result dialog.

use relm4::gtk::{self, prelude::*};

/// Build a non-modal OCR dialog with an editable text buffer.
///
/// The window is transient for `parent` when provided, but never modal so
/// annotation can continue while the dialog is open.
pub fn create_ocr_dialog(
    parent: Option<&impl IsA<gtk::Window>>,
    initial_text: &str,
) -> gtk::Window {
    let dialog = gtk::Window::builder()
        .title("OCR")
        .modal(false)
        .default_width(520)
        .default_height(360)
        .build();

    if let Some(parent) = parent {
        dialog.set_transient_for(Some(parent));
    }

    let buffer = gtk::TextBuffer::new(None::<&gtk::TextTagTable>);
    buffer.set_text(initial_text);

    let text_view = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(8)
        .right_margin(8)
        .top_margin(8)
        .bottom_margin(8)
        .hexpand(true)
        .vexpand(true)
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .child(&text_view)
        .hexpand(true)
        .vexpand(true)
        .build();

    let close_button = gtk::Button::builder().label("Close").build();
    let close_dialog = dialog.clone();
    close_button.connect_clicked(move |_| {
        close_dialog.close();
    });

    let button_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    button_row.set_halign(gtk::Align::End);
    button_row.set_margin_top(8);
    button_row.append(&close_button);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.append(&scrolled);
    content.append(&button_row);

    dialog.set_child(Some(&content));
    dialog
}
