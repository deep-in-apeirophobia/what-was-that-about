//! Turning [`Msg`] lists into what an ACP prompt takes (design section 4.5): system messages
//! become the system prompt, one user message becomes its content blocks, a longer
//! conversation becomes one labelled text block followed by the last message's blocks.
//! Images and audio go as blocks only when the agent accepts them, otherwise as stand-in
//! lines.

use base64::Engine as _;
use serde_json::{json, Value};

use super::Block;
use crate::llm::{Content, Msg, Part};

/// Appended to the prompt in JSON mode.
pub const JSON_SUFFIX: &str =
    "Reply with only the JSON object: no code fence, no commentary, and do not use any tools.";

/// First line of the earlier-conversation block.
pub const HISTORY_HEADER: &str =
    "Earlier conversation (for context; answer only the last message):";

/// Stand-ins for media the agent doesn't accept (same wording as the app's own).
pub const IMAGE_STAND_IN: &str = "[Attached image (not available to you)]";
pub const AUDIO_STAND_IN: &str = "[Voice message from the user (not available as text)]";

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
    let mut out = Out {
        opts,
        blocks: vec![],
        text: String::new(),
    };
    let rest: Vec<&Msg> = messages.iter().filter(|m| m.role != "system").collect();
    if let Some((last, earlier)) = rest.split_last() {
        let earlier: Vec<&&Msg> = earlier.iter().filter(|m| !is_blank(m)).collect();
        if !earlier.is_empty() {
            out.text.push_str(HISTORY_HEADER);
            for m in earlier {
                out.text.push('\n');
                out.text.push_str(label(&m.role));
                out.text.push(' ');
                out.content(&m.content, true);
                for c in &m.tool_calls {
                    out.text.push_str(&format!(
                        "\n(called the tool {} with {})",
                        c.name, c.arguments
                    ));
                }
            }
            out.flush();
        }
        out.content(&last.content, false);
        out.flush();
    }
    let mut blocks = out.blocks;
    if opts.json_mode {
        match blocks.last_mut() {
            Some(Block::Text(t)) => {
                t.push_str("\n\n");
                t.push_str(JSON_SUFFIX);
            }
            _ => blocks.push(Block::Text(JSON_SUFFIX.into())),
        }
    }
    Rendered {
        system: system_of(messages),
        blocks,
    }
}

/// The system messages joined, as [`render`] puts them in [`Rendered::system`].
pub fn system_of(messages: &[Msg]) -> Option<String> {
    let system: Vec<String> = messages
        .iter()
        .filter(|m| m.role == "system")
        .map(|m| m.content.text())
        .filter(|t| !t.trim().is_empty())
        .collect();
    (!system.is_empty()).then(|| system.join("\n\n"))
}

/// A block as ACP content (`{"type": "text", …}`).
pub fn block_json(b: &Block) -> Value {
    let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
    match b {
        Block::Text(t) => json!({ "type": "text", "text": t }),
        Block::Image { mime, data } => {
            json!({ "type": "image", "mimeType": mime, "data": b64(data) })
        }
        Block::Audio { mime, data } => {
            json!({ "type": "audio", "mimeType": mime, "data": b64(data) })
        }
    }
}

fn is_blank(m: &Msg) -> bool {
    m.content.is_empty() && m.tool_calls.is_empty()
}

fn label(role: &str) -> &'static str {
    match role {
        "assistant" => "[assistant]",
        "tool" => "[tool result]",
        _ => "[user]",
    }
}

struct Out {
    opts: RenderOptions,
    blocks: Vec<Block>,
    /// Text not yet put in a block.
    text: String,
}

impl Out {
    fn flush(&mut self) {
        if !self.text.is_empty() {
            self.blocks
                .push(Block::Text(std::mem::take(&mut self.text)));
        }
    }

    /// `inline`: the content is part of the history block, so text joins the running text;
    /// otherwise each text part is its own block.
    fn content(&mut self, c: &Content, inline: bool) {
        let parts = match c {
            Content::Text(t) => {
                self.text.push_str(t);
                return;
            }
            Content::Parts(p) => p,
        };
        for (i, p) in parts.iter().enumerate() {
            let media = match p {
                Part::Text { text } => {
                    if inline {
                        if i > 0 && !self.text.ends_with('\n') {
                            self.text.push('\n');
                        }
                        self.text.push_str(text);
                    } else {
                        self.flush();
                        self.text.push_str(text);
                    }
                    continue;
                }
                Part::ImageUrl { image_url } => if self.opts.image {
                    data_url(&image_url.url).map(|(mime, data)| Block::Image { mime, data })
                } else {
                    None
                }
                .ok_or(IMAGE_STAND_IN),
                Part::InputAudio { input_audio } => if self.opts.audio {
                    base64::engine::general_purpose::STANDARD
                        .decode(input_audio.data.as_bytes())
                        .ok()
                        .map(|data| Block::Audio {
                            mime: audio_mime(&input_audio.format),
                            data,
                        })
                } else {
                    None
                }
                .ok_or(AUDIO_STAND_IN),
            };
            match media {
                Ok(block) => {
                    self.flush();
                    self.blocks.push(block);
                }
                Err(stand_in) => {
                    if !inline {
                        self.flush();
                    } else if !self.text.is_empty() && !self.text.ends_with('\n') {
                        self.text.push('\n');
                    }
                    self.text.push_str(stand_in);
                }
            }
        }
    }
}

/// `data:<mime>;base64,<data>` → (mime, bytes).
fn data_url(url: &str) -> Option<(String, Vec<u8>)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .ok()?;
    Some((mime.to_string(), bytes))
}

fn audio_mime(format: &str) -> String {
    match format {
        "mp3" => "audio/mpeg".into(),
        f => format!("audio/{f}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G'];

    fn texts(blocks: &[Block]) -> Vec<&str> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Text(t) => t.as_str(),
                Block::Image { .. } => "<image>",
                Block::Audio { .. } => "<audio>",
            })
            .collect()
    }

    #[test]
    fn system_and_one_user_message() {
        let r = render(
            &[
                Msg::system("Be brief."),
                Msg::system("Use English."),
                Msg::user("Hi"),
            ],
            RenderOptions::default(),
        );
        assert_eq!(r.system.as_deref(), Some("Be brief.\n\nUse English."));
        assert_eq!(r.blocks, [Block::Text("Hi".into())]);
        let r = render(&[Msg::user("Hi")], RenderOptions::default());
        assert_eq!(r.system, None);
    }

    #[test]
    fn json_mode_adds_one_line() {
        let opts = RenderOptions {
            json_mode: true,
            ..Default::default()
        };
        let r = render(&[Msg::system("s"), Msg::user("Analyze this")], opts);
        assert_eq!(
            r.blocks,
            [Block::Text(format!("Analyze this\n\n{JSON_SUFFIX}"))]
        );
        // after an image the suffix is its own block
        let r = render(
            &[Msg::user_parts(vec![
                Part::text("Look"),
                Part::image("image/png", PNG),
            ])],
            RenderOptions {
                image: true,
                json_mode: true,
                ..Default::default()
            },
        );
        assert_eq!(texts(&r.blocks), ["Look", "<image>", JSON_SUFFIX]);
    }

    #[test]
    fn images_and_audio_or_their_stand_ins() {
        let msg = Msg::user_parts(vec![
            Part::text("What is this?"),
            Part::image("image/png", PNG),
            Part::wav(b"RIFF"),
        ]);
        let all = RenderOptions {
            image: true,
            audio: true,
            json_mode: false,
        };
        let r = render(std::slice::from_ref(&msg), all);
        assert_eq!(texts(&r.blocks), ["What is this?", "<image>", "<audio>"]);
        assert_eq!(
            r.blocks[1],
            Block::Image {
                mime: "image/png".into(),
                data: PNG.to_vec()
            }
        );
        assert_eq!(
            r.blocks[2],
            Block::Audio {
                mime: "audio/wav".into(),
                data: b"RIFF".to_vec()
            }
        );
        let r = render(&[msg], RenderOptions::default());
        assert_eq!(
            texts(&r.blocks),
            ["What is this?", IMAGE_STAND_IN, AUDIO_STAND_IN]
        );
    }

    #[test]
    fn history_becomes_one_labelled_block() {
        let msgs = [
            Msg::system("sys"),
            Msg::user("First question"),
            Msg::assistant("First answer"),
            Msg::user("Second question"),
        ];
        let r = render(&msgs, RenderOptions::default());
        assert_eq!(
            texts(&r.blocks),
            [
                "Earlier conversation (for context; answer only the last message):\n\
                 [user] First question\n[assistant] First answer",
                "Second question"
            ]
        );
        assert_eq!(r.system.as_deref(), Some("sys"));
    }

    #[test]
    fn media_in_history_sits_after_its_user_line() {
        let msgs = [
            Msg::user_parts(vec![Part::text("See this"), Part::image("image/png", PNG)]),
            Msg::assistant("A cat."),
            Msg::user_parts(vec![Part::text("And this?"), Part::image("image/png", PNG)]),
            Msg::assistant("A dog."),
            Msg::user("Which is cuter?"),
        ];
        let opts = RenderOptions {
            image: true,
            ..Default::default()
        };
        let r = render(&msgs, opts);
        assert_eq!(
            texts(&r.blocks),
            [
                "Earlier conversation (for context; answer only the last message):\n[user] See this",
                "<image>",
                "\n[assistant] A cat.\n[user] And this?",
                "<image>",
                "\n[assistant] A dog.",
                "Which is cuter?",
            ]
        );
        // no images: stand-ins inline, one block
        let r = render(&msgs, RenderOptions::default());
        assert_eq!(r.blocks.len(), 2);
        let Block::Text(h) = &r.blocks[0] else {
            panic!()
        };
        assert_eq!(h.matches(IMAGE_STAND_IN).count(), 2);
        assert!(h.contains("[user] See this\n[Attached image"));
    }

    #[test]
    fn json_repair_exchange() {
        // complete_json's second try: the bad reply and the request to fix it
        let msgs = [
            Msg::system("Reply in JSON."),
            Msg::user("Analyze"),
            Msg::assistant("Sure! {\"a\": "),
            Msg::user("That was not valid JSON. Reply again."),
        ];
        let r = render(
            &msgs,
            RenderOptions {
                json_mode: true,
                ..Default::default()
            },
        );
        assert_eq!(r.blocks.len(), 2);
        assert!(texts(&r.blocks)[0].ends_with("[user] Analyze\n[assistant] Sure! {\"a\": "));
        assert!(texts(&r.blocks)[1].ends_with(JSON_SUFFIX));
    }

    #[test]
    fn blocks_as_acp_content() {
        assert_eq!(
            block_json(&Block::Text("x".into())),
            json!({ "type": "text", "text": "x" })
        );
        assert_eq!(
            block_json(&Block::Image {
                mime: "image/png".into(),
                data: PNG.to_vec()
            }),
            json!({ "type": "image", "mimeType": "image/png", "data": "iVBORw==" })
        );
    }
}
