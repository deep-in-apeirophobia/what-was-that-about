//! Turning [`Msg`] lists into what an ACP prompt takes (design section 4.5): system messages
//! become the system prompt, one user message becomes its content blocks, a longer
//! conversation becomes one labelled text block followed by the last user message's blocks.
//! Images and audio go as blocks only when the agent accepts them, otherwise as stand-in
//! lines. Chunk A1 fills this in; the body below is a placeholder.

use super::Block;
use crate::llm::Msg;

/// Appended to the prompt in JSON mode.
pub const JSON_SUFFIX: &str =
    "Reply with only the JSON object: no code fence, no commentary, and do not use any tools.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderOptions {
    /// The agent accepts image blocks.
    pub image: bool,
    /// The agent accepts audio blocks.
    pub audio: bool,
    /// Add [`JSON_SUFFIX`].
    pub json_mode: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rendered {
    /// The system messages, joined; None when there are none.
    pub system: Option<String>,
    pub blocks: Vec<Block>,
}

pub fn render(messages: &[Msg], opts: RenderOptions) -> Rendered {
    // Placeholder (A1): plain text only.
    let text = |role: &str| {
        messages
            .iter()
            .filter(|m| (m.role == "system") == (role == "system"))
            .map(|m| m.content.text())
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let system = Some(text("system")).filter(|s| !s.is_empty());
    let mut prompt = text("user");
    if opts.json_mode {
        prompt.push_str("\n\n");
        prompt.push_str(JSON_SUFFIX);
    }
    Rendered {
        system,
        blocks: vec![Block::Text(prompt)],
    }
}
