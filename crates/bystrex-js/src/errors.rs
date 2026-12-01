//! A JavaScript error as a plugin error: first line of the message and the file line number.

use rquickjs::CaughtError;

use crate::PluginError;

/// A JavaScript error with the line number in the plugin file.
pub(crate) fn caught(error: &CaughtError<'_>, file: &str) -> PluginError {
    let text = error.to_string();
    let line = line_in(&text, file);
    let message = text.lines().next().unwrap_or_default().to_owned();
    PluginError {
        file: file.to_owned(),
        line,
        message,
    }
}

/// Line number from the stack: `(<file>:<line>` or `<file>:<line>:`.
fn line_in(text: &str, file: &str) -> Option<u32> {
    let at = text.find(&format!("{file}:"))? + file.len() + 1;
    let digits: String = text[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}
