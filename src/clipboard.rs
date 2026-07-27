//! Shared clipboard helpers used by image/filepath copy and OCR dialog Copy.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Result, anyhow};
use relm4::gtk::gdk::DisplayManager;
use relm4::gtk::prelude::*;

use crate::configuration::APP_CONFIG;

/// Copy UTF-8 text using configured `copy-command`, or the GTK clipboard as fallback.
pub fn copy_text(text: &str) -> Result<()> {
    if let Some(command) = APP_CONFIG.read().copy_command() {
        copy_bytes_to_external_process(text.as_bytes(), command)
    } else {
        copy_text_to_gtk_clipboard(text)
    }
}

fn copy_text_to_gtk_clipboard(text: &str) -> Result<()> {
    let display = DisplayManager::get()
        .default_display()
        .ok_or_else(|| anyhow!("Cannot open default display for clipboard."))?;
    display.clipboard().set_text(text);
    Ok(())
}

fn copy_bytes_to_external_process(bytes: &[u8], command: &str) -> Result<()> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;

    let child_stdin = child
        .stdin
        .as_mut()
        .ok_or_else(|| anyhow!("Failed to open stdin for '{command}'"))?;
    child_stdin.write_all(bytes)?;

    if !child.wait()?.success() {
        return Err(anyhow!("Writing to process '{command}' failed."));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::copy_bytes_to_external_process;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn copy_bytes_to_external_process_writes_stdin() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("satty-copy-test-{nanos}"));
        let command = format!("cat > {}", path.display());
        copy_bytes_to_external_process(b"hello-ocr", &command).unwrap();
        let got = fs::read_to_string(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(got, "hello-ocr");
    }
}
