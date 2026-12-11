//! Scripted runs for recordings. A development build reads steps from the file that
//! `FLUXMAIL_NATIVE_DEMO` names, one per line, and runs them once the first thread list loads.
//! `native/scripts/capture.sh` uses this to drive the app without a mouse or keyboard.
//!
//! Steps: `wait <ms>`, `open <row>`, `next`, `previous`, `archive`, `trash`, `star`, `read`,
//! `undo`, `mailbox <view>`, `appearance <light|dark|system>` and `quit`. Blank lines and lines
//! starting with `#` are skipped.

use std::time::Duration;

use anyhow::{Context as _, Result, bail};

use crate::model::Mailbox;

#[derive(Clone, Debug)]
pub enum Step {
    Wait(Duration),
    Open(usize),
    Next,
    Previous,
    Archive,
    Trash,
    Star,
    Read,
    Undo,
    Mailbox(Mailbox),
    Appearance(String),
    Quit,
}

/// The steps to run, if this is a development build started with `FLUXMAIL_NATIVE_DEMO`.
pub fn steps_from_env() -> Result<Option<Vec<Step>>> {
    if !cfg!(debug_assertions) {
        return Ok(None);
    }
    let Some(path) = std::env::var_os("FLUXMAIL_NATIVE_DEMO") else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path).context("could not read the demo steps")?;
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(parse)
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

fn parse(line: &str) -> Result<Step> {
    let (name, argument) = line.split_once(' ').unwrap_or((line, ""));
    let argument = argument.trim();
    Ok(match name {
        "wait" => Step::Wait(Duration::from_millis(argument.parse()?)),
        "open" => Step::Open(argument.parse()?),
        "next" => Step::Next,
        "previous" => Step::Previous,
        "archive" => Step::Archive,
        "trash" => Step::Trash,
        "star" => Step::Star,
        "read" => Step::Read,
        "undo" => Step::Undo,
        "mailbox" => Step::Mailbox(
            Mailbox::ALL
                .into_iter()
                .find(|mailbox| mailbox.view() == argument)
                .with_context(|| format!("unknown mailbox {argument}"))?,
        ),
        "appearance" if matches!(argument, "light" | "dark" | "system") => {
            Step::Appearance(argument.to_string())
        }
        "quit" => Step::Quit,
        _ => bail!("unknown demo step: {line}"),
    })
}
