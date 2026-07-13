//! Native multimodal messages (LANGUAGE §5.49) — a chat message can carry text,
//! images, audio, and file attachments, exactly like modern agent APIs. The
//! framework *resolves* modalities a text model wasn't trained on, using the
//! config-registry seams (§5.43) as synergies: audio → native Whisper transcript,
//! image → native caption/OCR, file → its text — so a plain text model can still
//! "see" an image and "hear" audio. Speech-to-speech pairs this with `speak`.
//!
//! Values are plain structs (no new `Value` variant): `Content{kind, src, text}`
//! and `Message{role, parts}`, so attribute access and display work for free.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{PromptVal, StructVal, Value};

/// Build a `Content` struct (a typed part of a message).
fn content(kind: &str, src: &str, text: &str) -> Value {
    let fields: BTreeMap<String, Value> = [
        ("kind".to_string(), Value::str(kind)),
        ("src".to_string(), Value::str(src)),
        ("text".to_string(), Value::str(text)),
    ]
    .into_iter()
    .collect();
    Value::Struct(Rc::new(StructVal {
        ty: "Content".to_string(),
        fields: RefCell::new(fields),
    }))
}

impl Interp {
    /// Multimodal builtins (§5.49). Returns None for names it doesn't handle so
    /// the caller can continue dispatch.
    pub(crate) fn multimodal_builtin(
        &mut self,
        ctx: &Ctx,
        name: &str,
        args: &[Value],
        span: Span,
    ) -> Option<ExecResult<Value>> {
        match name {
            // Content constructors.
            "image" => Some(Ok(content("image", &arg_str(args, 0), ""))),
            "audio" => Some(Ok(content("audio", &arg_str(args, 0), ""))),
            "attachment" | "attach" => Some(Ok(content("file", &arg_str(args, 0), ""))),
            "content_text" => Some(Ok(content("text", "", &arg_str(args, 0)))),
            // A message: role + a list of parts (strings or Content structs).
            "message" => {
                let role = arg_str(args, 0);
                let parts = match args.get(1) {
                    Some(Value::List(l)) => Value::list(l.borrow().clone()),
                    Some(v) => Value::list(vec![v.clone()]),
                    None => Value::list(Vec::new()),
                };
                let fields: BTreeMap<String, Value> = [
                    ("role".to_string(), Value::str(role)),
                    ("parts".to_string(), parts),
                ]
                .into_iter()
                .collect();
                Some(Ok(Value::Struct(Rc::new(StructVal {
                    ty: "Message".to_string(),
                    fields: RefCell::new(fields),
                }))))
            }
            // Resolve a list of messages into a text `Prompt` (§5.14), transcribing
            // audio and captioning/OCR-ing images along the way.
            "compose" => Some(self.compose_messages(ctx, args.first(), span)),
            _ => None,
        }
    }

    /// Turn a list of `Message`s (or a bare string) into a composed `Prompt`,
    /// resolving every non-text modality to text via the config seams.
    fn compose_messages(
        &mut self,
        ctx: &Ctx,
        arg: Option<&Value>,
        span: Span,
    ) -> ExecResult<Value> {
        let mut lines: Vec<(String, String)> = Vec::new();
        match arg {
            Some(Value::List(msgs)) => {
                for m in msgs.borrow().iter() {
                    // A Prompt (e.g. from a template) merges its own role-lines,
                    // so a system/developer builder composes without flattening.
                    if let Value::Prompt(p) = m {
                        lines.extend(p.lines.iter().cloned());
                        continue;
                    }
                    if let Value::Struct(s) = m {
                        if s.ty == "Message" {
                            let role = s
                                .fields
                                .borrow()
                                .get("role")
                                .map(Value::text)
                                .unwrap_or_else(|| "user".into());
                            let parts = s
                                .fields
                                .borrow()
                                .get("parts")
                                .cloned()
                                .unwrap_or(Value::None);
                            if let Value::List(ps) = parts {
                                for part in ps.borrow().iter() {
                                    let text = self.resolve_part(ctx, span, part)?;
                                    if !text.is_empty() {
                                        lines.push((role.clone(), text));
                                    }
                                }
                            }
                            continue;
                        }
                    }
                    // A non-Message element is treated as a user text line.
                    lines.push(("user".to_string(), m.text()));
                }
            }
            Some(Value::Str(s)) => lines.push(("user".to_string(), (**s).clone())),
            Some(other) => lines.push(("user".to_string(), other.text())),
            None => {}
        }
        let _ = span;
        let _ = ctx;
        Ok(Value::Prompt(Rc::new(PromptVal { lines })))
    }

    /// Resolve one message part to text. A string is text; a `Content` struct is
    /// resolved by kind through the seams (audio→transcript, image→caption/OCR,
    /// file→contents). Never crashes: an unresolved modality becomes a labelled
    /// placeholder so composition is always observable (§5.40).
    fn resolve_part(&mut self, ctx: &Ctx, span: Span, part: &Value) -> ExecResult<String> {
        match part {
            Value::Str(s) => Ok((**s).clone()),
            Value::Struct(s) if s.ty == "Content" => {
                let kind = s
                    .fields
                    .borrow()
                    .get("kind")
                    .map(Value::text)
                    .unwrap_or_default();
                let src = s
                    .fields
                    .borrow()
                    .get("src")
                    .map(Value::text)
                    .unwrap_or_default();
                let text = s
                    .fields
                    .borrow()
                    .get("text")
                    .map(Value::text)
                    .unwrap_or_default();
                match kind.as_str() {
                    "text" => Ok(text),
                    "audio" => {
                        // Native Whisper transcript (the synergy: a text model
                        // "hears" the audio).
                        self.check_effect_op(ctx, span, "model.invoke")?;
                        let input = crate::prelude::model_input_route(
                            self,
                            ctx,
                            span,
                            Some(&Value::str(src.clone())),
                            "audio",
                            "transcribe",
                        )?;
                        crate::prelude::authorize_configured_model(
                            self,
                            ctx,
                            span,
                            "transcribe",
                            "stt",
                        )?;
                        match self.transcribe_seam(
                            input.provider_path(),
                            input.backend_path(),
                        ) {
                            Ok(Some(text)) => Ok(format!("[audio transcript] {text}")),
                            Ok(None) => self.err_at(ctx, span, "SttError", &format!("no native STT model configured for audio {src} — configure [models] stt or register an @provides(\"transcribe\") provider (multimodal composition never fabricates a transcript)")),
                            Err(error) => self.model_err_at(ctx, span, &error),
                        }
                    }
                    "image" => {
                        // Native caption (the synergy: a text model "sees" the image).
                        self.check_effect_op(ctx, span, "model.invoke")?;
                        let input = crate::prelude::model_input_route(
                            self,
                            ctx,
                            span,
                            Some(&Value::str(src.clone())),
                            "image",
                            "caption",
                        )?;
                        crate::prelude::authorize_configured_model(
                            self, ctx, span, "caption", "vision",
                        )?;
                        match self.caption_seam(input.provider_path(), input.backend_path()) {
                            Ok(Some(caption)) => Ok(format!("[image description] {caption}")),
                            Ok(None) => self.err_at(ctx, span, "VisionError", &format!("no native vision model configured for image {src} — configure [models] vision or register an @provides(\"caption\") provider (multimodal composition never fabricates a description)")),
                            Err(error) => self.model_err_at(ctx, span, &error),
                        }
                    }
                    "file" => {
                        let input = crate::prelude::model_input_path(
                            self,
                            ctx,
                            span,
                            Some(&Value::str(src.clone())),
                            "file",
                        )?;
                        match input.read_to_string() {
                            Ok(body) => Ok(format!("[file {src}]\n{body}")),
                            Err(error) => self.model_err_at(ctx, span, &error),
                        }
                    }
                    other => Ok(format!("[{other}: {src}]")),
                }
            }
            other => Ok(other.text()),
        }
    }
}

fn arg_str(args: &[Value], i: usize) -> String {
    args.get(i).map(Value::text).unwrap_or_default()
}
