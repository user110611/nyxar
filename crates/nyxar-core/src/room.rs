//! Keeps a conversation inside the context window of its model.

use anyhow::Result;
use nyxar_providers::{ChatRequest, ChatResponse, StopReason, WindowFrom, answer_tokens, context_window, is_too_long, own_window, user_text, window_and_source};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::agent::{Agent, AgentEvent, Checkpoint};
use crate::prompt::COMPACT_PROMPT;
use crate::tools::ToolOutput;

/// The conversation is compacted when this much of the window is taken, in percent.
const FULL: u64 = 85;
/// About what a picture takes.
const IMAGE: u64 = 1_600;
/// Room for a summary, where the window is large enough.
const SUMMARY: u64 = 8_000;
/// How many times in a row compacting may make room for one step only.
const MOST_IN_A_ROW: usize = 3;
const CUT: &str = "\n… [cut to fit the context; look at smaller parts if you need the rest] …\n";

/// From how many tokens on a conversation is compacted.
pub fn full_at(window: u64) -> u64 {
    (u128::from(window) * u128::from(FULL) / 100) as u64
}

/// About how many tokens a text has. Rather too many than too few.
fn weigh_text(s: &str) -> u64 {
    let (mut plain, mut other, mut dense) = (0, 0, 0);
    for c in s.chars() {
        match c {
            '\0'..='\x7f' => plain += 1,
            // Chinese, Japanese and Korean have a token or so for each character.
            '\u{2e80}'.. => dense += 1,
            _ => other += 1,
        }
    }
    plain * 2 / 7 + other / 2 + dense + 1
}

pub(crate) fn weigh(v: &Value) -> u64 {
    match v {
        Value::String(s) => weigh_text(s),
        Value::Array(a) => a.iter().map(weigh).sum(),
        Value::Object(o) if o.get("type").is_some_and(|t| t == "image") => IMAGE,
        // The answer once more, in the words of OpenAI.
        Value::Object(o) if o.get("type").is_some_and(|t| t == "openai_items") => 0,
        // Signatures and the like are long, but no text for the model.
        Value::Object(o) => o.iter().filter(|(k, _)| !["signature", "encrypted_content", "data"].contains(&k.as_str())).map(|(_, v)| weigh(v) + 1).sum(),
        _ => 1,
    }
}

/// Takes out the middle of a text that has more tokens than that.
pub(crate) fn clip(s: &str, tokens: u64) -> String {
    let weight = weigh_text(s);
    if weight <= tokens {
        return s.to_string();
    }
    let chars = s.chars().count();
    let half = (chars as u64 * tokens / weight / 2) as usize;
    let head: String = s.chars().take(half).collect();
    let tail: String = s.chars().skip(chars - half).collect();
    head + CUT + &tail
}

/// The conversation as a text of no more than `budget` tokens, for a model
/// that cannot take all of it.
fn transcript(messages: &[Value], budget: u64) -> String {
    let tell = |most: u64| {
        let mut out = String::new();
        for m in messages {
            let who = if m["role"] == "assistant" { "Assistant" } else { "User" };
            let text = m["content"].as_str().map(|s| vec![json!({"type": "text", "text": s})]);
            for b in text.as_ref().or(m["content"].as_array()).into_iter().flatten() {
                let (what, said) = match b["type"].as_str() {
                    Some("text") => (who.to_string(), b["text"].as_str().unwrap_or_default().to_string()),
                    Some("tool_use") => (format!("Assistant calls {}", b["name"].as_str().unwrap_or_default()), b["input"].to_string()),
                    Some("tool_result") => ("Result".into(), b["content"].as_str().map_or_else(|| b["content"].to_string(), String::from)),
                    Some("image") => (who.to_string(), "[image]".into()),
                    _ => continue,
                };
                out.push_str(&format!("{what}: {}\n\n", clip(&said, most)));
            }
        }
        out
    };
    let mut text = String::new();
    // Long parts lose their middle before whole parts are lost.
    for most in [4_000, 1_500, 500, 150] {
        text = tell(most);
        if weigh_text(&text) <= budget {
            return text;
        }
    }
    clip(&text, budget)
}

/// What one turn has done to make room.
#[derive(Default)]
pub(crate) struct Effort {
    /// Compacting does not help.
    given_up: bool,
    /// Steps since the last time, and how often it was just one.
    steps: usize,
    in_a_row: usize,
    /// How often it did not work, and how many steps to leave it alone now.
    failed: usize,
    pause: usize,
}

impl Effort {
    pub(crate) fn step(&mut self) {
        self.steps += 1;
        self.pause = self.pause.saturating_sub(1);
    }

    /// The provider does not take the conversation as it is: no time to wait.
    pub(crate) fn refused(&mut self) {
        self.pause = 0;
    }
}

impl Agent {
    /// About how many tokens the next request takes.
    pub fn used(&self) -> u64 {
        let rest = |from: usize| self.messages.get(from..).unwrap_or_default().iter().map(weigh).sum::<u64>();
        match self.context_tokens {
            0 if self.messages.is_empty() => 0,
            0 => self.basis() + rest(0),
            n => n + rest(self.counted),
        }
    }

    /// The part of a request that no summary can shorten.
    fn basis(&self) -> u64 {
        let tools = self.tool_specs();
        weigh_text(&self.system()) + tools.iter().map(|t| weigh_text(&t.name) + weigh_text(&t.description) + weigh(&t.input_schema)).sum::<u64>()
    }

    pub(crate) fn is_full(&self, more: u64) -> bool {
        self.used() + more > full_at(self.window())
    }

    /// How long the next answer may be: no longer than the room that is left.
    pub(crate) fn answer_room(&self) -> u32 {
        let window = self.window();
        let left = window.saturating_sub(self.used()).max(window / 10).max(256);
        answer_tokens(&self.model, self.max_tokens).min(left.try_into().unwrap_or(u32::MAX))
    }

    /// Asks the server how much the model holds, and says once when that is
    /// less than the user thinks or needs.
    pub(crate) async fn check_window(&mut self, tx: &mpsc::UnboundedSender<AgentEvent>) {
        self.provider.prepare(&self.model).await;
        let (window, from) = window_and_source(self.provider.id(), &self.model);
        let set = own_window(&self.model);
        let now = Some((self.model.clone(), window, set));
        if from == WindowFrom::Guess || self.told == now {
            return;
        }
        self.told = now;
        let basis = self.basis();
        if basis > window / 2 {
            let _ = tx.send(AgentEvent::Warning(format!(
                "{} holds {window} tokens, and the instructions and tools of nyxar alone take about {basis}. Give it more: see /context.",
                self.model
            )));
        } else if from == WindowFrom::Server && set.is_some_and(|set| set > window) {
            let _ = tx.send(AgentEvent::Warning(format!("The server gives {} only {window} tokens of context, less than set in nyxar. The smaller number counts.", self.model)));
        }
    }

    fn window(&self) -> u64 {
        context_window(self.provider.id(), &self.model)
    }

    /// Cuts the results of one step that together would take up too much: the
    /// long ones, as far as it takes. The short ones stay whole.
    pub(crate) fn fit_results(&self, outs: &mut [ToolOutput]) {
        let window = self.window();
        let mut left = (window / 4).max(window.saturating_sub(self.used()) / 2);
        let mut by_size: Vec<_> = outs.iter_mut().map(|o| (weigh_text(&o.content), o)).collect();
        by_size.sort_by_key(|(weight, _)| *weight);
        let mut more = by_size.len() as u64;
        for (weight, out) in by_size {
            let share = (left / more).max(200);
            if weight > share {
                out.content = clip(&out.content, share);
            }
            left = left.saturating_sub(weight.min(share));
            more -= 1;
        }
    }

    /// Compacts the conversation because it has to be. `current` is the message
    /// that is being worked on, if that has begun. Returns whether it worked.
    pub(crate) async fn make_room(&mut self, current: Option<&Value>, effort: &mut Effort, tx: &mpsc::UnboundedSender<AgentEvent>) -> bool {
        let history: u64 = self.messages.iter().map(weigh).sum();
        // A summary would be no shorter.
        if effort.given_up || effort.pause > 0 || history < self.window() / 10 {
            return false;
        }
        effort.in_a_row = if effort.steps <= 1 && current.is_some() { effort.in_a_row + 1 } else { 0 };
        effort.steps = 0;
        if effort.in_a_row > MOST_IN_A_ROW {
            effort.given_up = true;
            let _ = tx.send(AgentEvent::Warning("The context of this model is too small for this task. Give it more with /context, or pick another model.".into()));
            return false;
        }
        let _ = tx.send(AgentEvent::Warning("Context is almost full; compacting first.".into()));
        if let Err(e) = self.shorten(current, tx).await {
            // It may have been a moment without a network. Each time it waits
            // longer, so that a broken provider does not cost a request a step.
            effort.failed += 1;
            effort.pause = 1 << effort.failed.min(6);
            let _ = tx.send(AgentEvent::Warning(format!("Compact failed: {e:#}")));
            return false;
        }
        true
    }

    /// Replaces the history with a summary written by the model.
    pub async fn compact(&mut self, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<()> {
        if self.messages.is_empty() {
            return Ok(());
        }
        self.provider.prepare(&self.model).await;
        self.shorten(None, tx).await
    }

    async fn shorten(&mut self, current: Option<&Value>, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<()> {
        self.close_dangling_calls(&mpsc::unbounded_channel().0);
        let summary = self.summary(tx).await?;
        let window = self.window();
        let begun = if current.is_some() {
            "\n\nThe user's latest message stands below once more. The work on it has begun: go on from where the summary ends, do not start over."
        } else {
            ""
        };
        let mut history = std::mem::take(&mut self.messages);
        self.messages = vec![
            user_text(&format!("This session continues from an earlier conversation. Summary:\n\n{}{begun}", clip(&summary, window / 6))),
            json!({"role": "assistant", "content": [{"type": "text", "text": "Understood. I have the context and will continue from here."}]}),
        ];
        let turn = self.checkpoints.pop();
        self.checkpoints.clear();
        if let Some(message) = current {
            // The turn can still be taken back: its files, and the history that
            // knows nothing of it.
            self.checkpoints.extend(turn.map(|c| {
                history.truncate(c.message_index);
                Checkpoint { message_index: self.messages.len(), before: c.before.or_else(|| Some((history, message.clone()))), ..c }
            }));
            self.messages.push(fit_message(message, window / 4));
        }
        self.context_tokens = 0;
        let _ = tx.send(AgentEvent::HistoryReplaced(self.messages.clone()));
        let _ = tx.send(AgentEvent::Context(self.used()));
        let _ = tx.send(AgentEvent::Notice("Conversation compacted.".into()));
        Ok(())
    }

    /// Lets the model sum up the conversation: behind the conversation itself,
    /// which the provider has in its cache, or from a shortened text of it when
    /// there is no room for that.
    async fn summary(&mut self, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<String> {
        let window = self.window();
        let short = if window < 100_000 { format!(" Use at most {} words.", window / 25) } else { String::new() };
        let ask = format!("{COMPACT_PROMPT}{short}");
        let taken = self.used();
        if taken + SUMMARY.min(window / 8) <= window {
            let mut req = self.request(self.system(), self.tool_specs());
            let task = json!({"type": "text", "text": format!("{ask}\nDo not call any tools.")});
            // Some models take no two messages of the user in a row.
            match req.messages.last_mut().filter(|m| m["role"] == "user").and_then(|m| m["content"].as_array_mut()) {
                Some(content) => content.push(task),
                None => req.messages.push(json!({"role": "user", "content": [task]})),
            }
            match self.ask_for_summary(req, tx).await {
                Ok(r) if matches!(r.stop_reason, StopReason::EndTurn) && r.tool_calls().is_empty() && !r.text().trim().is_empty() => return Ok(r.text()),
                // It went on with the work, or had no room to finish. Below
                // it has no tools, and more room.
                Ok(_) => {}
                Err(e) if is_too_long(&format!("{e:#}")) => {}
                Err(e) => return Err(e),
            }
        }
        // A refusal may have shown that the window is smaller.
        let window = self.window().min(taken.max(2_000));
        let text = transcript(&self.messages, window / 2);
        let req = ChatRequest {
            model: self.model.clone(),
            system: "You sum up coding sessions.".into(),
            messages: vec![user_text(&format!("<conversation>\n{text}</conversation>\n\n{ask}"))],
            tools: Vec::new(),
            max_tokens: answer_tokens(&self.model, self.max_tokens).min((window / 4).try_into().unwrap_or(u32::MAX)),
            effort: String::new(),
            temperature: self.temperature,
        };
        let reply = self.ask_for_summary(req, tx).await?;
        if let StopReason::Refusal(why) = &reply.stop_reason {
            anyhow::bail!("the model declined ({why})");
        }
        anyhow::ensure!(!reply.text().trim().is_empty(), "the model returned an empty summary");
        Ok(reply.text())
    }

    async fn ask_for_summary(&mut self, mut req: ChatRequest, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<ChatResponse> {
        req.effort = "medium".into();
        // The summary itself is not for the screen, but a wait is.
        let (quiet, mut said) = mpsc::unbounded_channel();
        let out = tx.clone();
        let pass = tokio::spawn(async move {
            while let Some(e) = said.recv().await {
                if matches!(e, AgentEvent::Waiting { .. } | AgentEvent::Warning(_)) {
                    let _ = out.send(e);
                }
            }
        });
        let reply = self.call_model(req, &quiet).await;
        drop(quiet);
        let _ = pass.await;
        let reply = reply?;
        // What the request took says nothing about the conversation when only
        // its text was sent.
        let (was, counted) = (self.context_tokens, self.counted);
        self.record_usage(&reply, tx);
        (self.context_tokens, self.counted) = (was, counted);
        Ok(reply)
    }
}

/// A message whose texts take no more than `most` tokens together.
fn fit_message(message: &Value, most: u64) -> Value {
    let mut m = message.clone();
    if weigh(&m) > most
        && let Some(blocks) = m["content"].as_array_mut()
    {
        let share = most / blocks.len().max(1) as u64;
        for b in blocks.iter_mut().filter(|b| b["type"] == "text") {
            b["text"] = clip(b["text"].as_str().unwrap_or_default(), share).into();
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use nyxar_providers::{ModelInfo, Provider, StreamEvent, Usage};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    /// Answers from a script and keeps what it was asked. A number is what the
    /// request took; a text in its place is a refusal.
    struct Script {
        steps: Mutex<Vec<Result<(u64, Value), &'static str>>>,
        seen: Mutex<Vec<ChatRequest>>,
    }

    #[async_trait]
    impl Provider for Script {
        fn id(&self) -> &str {
            "test"
        }
        async fn chat(&self, req: &ChatRequest, _: &mpsc::UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            self.seen.lock().unwrap().push(req.clone());
            let (taken, block) = self.steps.lock().unwrap().remove(0).map_err(|e| anyhow::anyhow!(e))?;
            let content = block.as_array().cloned().unwrap_or_else(|| vec![block]);
            let stop_reason = if content.iter().any(|b| b["type"] == "tool_use") { StopReason::ToolUse } else { StopReason::EndTurn };
            Ok(ChatResponse { content, stop_reason, usage: Usage { input_tokens: taken, ..Default::default() }, model: req.model.clone() })
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>> {
            Ok(vec![])
        }
    }

    fn say(text: &str) -> Value {
        json!({"type": "text", "text": text})
    }

    fn agent(model: &str, steps: Vec<Result<(u64, Value), &'static str>>) -> (Agent, Arc<Script>) {
        // The same for every test, since they share it.
        let own = [("room-mid", 40_000), ("room-tiny", 9_000), ("room-none", 2_400)];
        nyxar_providers::set_limits(&own.iter().map(|(m, n)| (m.to_string(), *n)).collect::<BTreeMap<_, _>>(), &BTreeMap::new());
        let script = Arc::new(Script { steps: Mutex::new(steps), seen: Mutex::default() });
        (Agent::new(script.clone(), "test", model, std::env::temp_dir()), script)
    }

    async fn run(a: &mut Agent, prompt: &str) -> Vec<AgentEvent> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        a.run(user_text(prompt), tx).await;
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn warnings(events: &[AgentEvent]) -> Vec<&str> {
        events.iter().filter_map(|e| if let AgentEvent::Warning(w) | AgentEvent::Error(w) = e { Some(w.as_str()) } else { None }).collect()
    }

    #[test]
    fn weighs_and_clips() {
        assert_eq!(full_at(1_000_000), 850_000);
        assert_eq!((weigh_text(&"word ".repeat(700)), weigh_text(&"я".repeat(100)), weigh_text(&"語".repeat(100))), (1001, 51, 101));
        let picture = json!([{"type": "image", "source": {"data": "x".repeat(1_000_000)}}, {"type": "thinking", "thinking": "", "signature": "y".repeat(9_000)}]);
        assert!(weigh(&picture) < 2_000);
        let twice = json!([{"type": "text", "text": "word ".repeat(700)}, {"type": "openai_items", "items": [{"type": "message", "content": "word ".repeat(700)}]}]);
        assert!(weigh(&twice) < 1_100);
        assert_eq!(clip("short", 10), "short");
        let long = format!("start {} end", "x".repeat(70_000));
        let cut = clip(&long, 1_000);
        assert!(cut.starts_with("start") && cut.ends_with("end") && cut.contains("cut to fit") && weigh_text(&cut) < 1_050);

        let talk: Vec<Value> = (0..200)
            .flat_map(|i| {
                let call = json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t", "name": "bash", "input": {"command": format!("step {i}")}}]});
                [call, json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "line\n".repeat(900)}]})]
            })
            .collect();
        for budget in [1_000, 20_000, 60_000] {
            let text = transcript(&talk, budget);
            assert!(weigh_text(&text) <= budget + 50, "{budget}: {}", weigh_text(&text));
            assert!(text.starts_with("Assistant calls bash: {\"command\":\"step 0\"}") && text.contains("step 199"));
        }
    }

    #[tokio::test]
    async fn makes_room_in_the_middle_of_a_turn() {
        let dir = std::env::temp_dir().join(format!("nyxar-room-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("big.txt"), "some words in a line\n".repeat(3_000)).unwrap();
        let (mut a, script) = agent(
            "room-mid",
            vec![
                Ok((5_000, json!({"type": "tool_use", "id": "w", "name": "write_file", "input": {"path": "new.txt", "content": "x"}}))),
                Ok((24_600, json!({"type": "tool_use", "id": "r", "name": "read_file", "input": {"path": "big.txt"}}))),
                Ok((36_000, say("wrote new.txt, read big.txt"))),
                Ok((7_000, say("done"))),
            ],
        );
        a.cwd = dir.clone();
        a.mode.set(crate::PermissionMode::AcceptEdits);
        let events = run(&mut a, "do it").await;
        assert_eq!(warnings(&events), ["Context is almost full; compacting first."]);

        let seen = script.seen.lock().unwrap();
        assert_eq!(seen.len(), 4);
        // What a tool says takes up no more than a quarter of the window.
        let result = &seen[2].messages[4]["content"];
        assert!(weigh(&result[0]["content"]) < 10_100 && result[0]["content"].as_str().unwrap().contains("cut to fit"));
        // The task stands in the same message, and the tools are the same as before.
        assert!(result[1]["text"].as_str().unwrap().starts_with("Summarize the conversation"));
        assert_eq!(seen[2].tools.len(), seen[1].tools.len());
        // An answer does not ask for more room than is left.
        assert!(u64::from(seen[1].max_tokens) <= 35_000 && u64::from(seen[2].max_tokens) < 6_000, "{} {}", seen[1].max_tokens, seen[2].max_tokens);
        let after = &seen[3].messages;
        assert_eq!((after.len(), &after[2]), (3, &user_text("do it")));
        let summary = after[0]["content"][0]["text"].as_str().unwrap();
        assert!(summary.contains("wrote new.txt, read big.txt") && summary.contains("do not start over"));
        let left = events.iter().find_map(|e| if let AgentEvent::Context(n) = e { Some(*n) } else { None }).unwrap();
        assert!((500..10_000).contains(&left), "{left}");

        // The turn can still be taken back as a whole.
        assert!(dir.join("new.txt").exists());
        let (tx, _rx) = mpsc::unbounded_channel();
        assert_eq!((a.checkpoints.len(), a.rewind(0, &tx).unwrap().as_str()), (1, "do it"));
        // No summary is left that says the file is there.
        assert!(!dir.join("new.txt").exists() && a.messages.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_long_results_are_cut() {
        let (a, _) = agent("room-mid", vec![]);
        let fitted = |sizes: &[usize]| {
            let mut outs: Vec<_> = sizes.iter().map(|n| ToolOutput::ok("line\n".repeat(*n), "")).collect();
            a.fit_results(&mut outs);
            outs.iter().map(|o| weigh_text(&o.content)).collect::<Vec<_>>()
        };
        // Half of 40,000 tokens. What the short ones leave is for the long one.
        assert_eq!(fitted(&[9_000, 10, 10, 10, 10, 10, 10, 10])[0], 12_858);
        let both = fitted(&[20_000, 700, 20_000]);
        assert!(both[1] == 1_001 && both.iter().sum::<u64>() < 20_200 && both[0].abs_diff(both[2]) < 5, "{both:?}");
    }

    #[tokio::test]
    async fn a_failed_or_wrong_summary_does_no_harm() {
        let call = || json!({"type": "tool_use", "id": "t", "name": "glob", "input": {"pattern": "no-such-file-*"}});
        let (mut a, script) = agent(
            "room-mid",
            vec![
                Ok((34_100, call())),
                Err("test returned 500: oops"),
                Ok((34_200, call())),
                Ok((34_300, call())),
                // It goes on with the work, so its text comes from a second request.
                Ok((34_400, json!([say("Let me look at that first."), call()]))),
                Ok((8_000, say("the real summary"))),
                Ok((9_000, say("done"))),
            ],
        );
        let long = "word ".repeat(8_000);
        let events = run(&mut a, &long).await;
        assert_eq!(warnings(&events), ["Context is almost full; compacting first.", "Compact failed: test returned 500: oops", "Context is almost full; compacting first."]);
        let seen = script.seen.lock().unwrap().clone();
        assert!(seen.len() == 7 && seen[5].tools.is_empty());
        let summary = seen[6].messages[0].to_string();
        // A long message goes back into the input as it was sent.
        assert_eq!(a.sent(0), Some(&user_text(&long)));
        assert_ne!(seen[6].messages[2], user_text(&long));
        assert!(summary.contains("the real summary") && !summary.contains("Let me look"));
    }

    #[tokio::test]
    async fn a_small_spare_model_does_not_shorten_the_conversation() {
        let (mut a, script) = agent("room-spared", vec![Err("test returned 401: bad key"), Err("test returned 400: This model's maximum context length is 2000 tokens.")]);
        a.messages = (0..10).flat_map(|_| [user_text(&"question ".repeat(3_000)), json!({"role": "assistant", "content": [say("answer")]})]).collect();
        a.fallback = Some((script.clone(), "small".into()));
        let events = run(&mut a, "hi").await;
        assert_eq!(warnings(&events), ["test returned 401: bad key. Retrying on small.", "test returned 401: bad key"]);
        assert_eq!((script.seen.lock().unwrap().len(), a.messages.len()), (2, 21));
    }

    #[tokio::test]
    async fn learns_from_a_refusal_how_much_fits() {
        let refused = "test returned 400: This model's maximum context length is 16000 tokens. However, your messages resulted in 50000 tokens.";
        let (mut a, script) = agent("room-refused", vec![Err(refused), Ok((9_000, say("it was long"))), Ok((6_000, say("hello")))]);
        // A resumed conversation: nobody has counted it yet.
        a.messages = (0..40).flat_map(|i| [user_text(&format!("question {i}")), json!({"role": "assistant", "content": [say(&"answer ".repeat(600))]})]).collect();
        assert!(a.used() > 45_000);
        let events = run(&mut a, "and now?").await;
        assert_eq!(warnings(&events), ["Context is almost full; compacting first."]);
        let seen = script.seen.lock().unwrap().clone();
        // The conversation itself would not fit, so its text goes in, without tools.
        assert!(seen[1].tools.is_empty() && seen[1].messages.len() == 1);
        assert!(weigh(&seen[1].messages[0]) < 8_500 && seen[1].max_tokens <= 4_000);
        assert_eq!(seen[2].messages.last(), Some(&user_text("and now?")));
        assert_eq!(context_window("test", "room-refused"), 16_000);

        // Nothing to shorten: the refusal goes to the user.
        let (mut a, script) = agent("room-nothing", vec![Err("test returned 400: prompt is too long")]);
        assert_eq!(warnings(&run(&mut a, "hi").await), ["test returned 400: prompt is too long"]);
        assert_eq!(script.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_window_that_is_too_small_ends_in_a_hint() {
        let call = || Ok((8_000, json!({"type": "tool_use", "id": "t", "name": "glob", "input": {"pattern": "no-such-file-*"}})));
        let long = "word ".repeat(1_500);
        let mut steps = Vec::new();
        for _ in 0..6 {
            steps.extend([call(), Ok((8_000, say("summary")))]);
        }
        steps.extend([Ok((8_000, say("end"))), Ok((8_000, say("end")))]);
        let (mut a, script) = agent("room-tiny", steps);
        let events = run(&mut a, &long).await;
        let said = warnings(&events);
        assert!(said.last().unwrap().starts_with("The context of this model is too small"), "{said:?}");
        // It does not go on compacting for ever.
        assert!(said.iter().filter(|w| w.starts_with("Context is almost")).count() <= MOST_IN_A_ROW, "{said:?}");
        assert!(script.seen.lock().unwrap().len() < 14);

        // Said once, and not with every message.
        let (mut a, _) = agent("room-none", vec![Ok((1_500, say("a"))), Ok((1_600, say("b")))]);
        let mut events = run(&mut a, "hi").await;
        events.extend(run(&mut a, "hi").await);
        let said = warnings(&events);
        assert!(said.len() == 1 && said[0].starts_with("room-none holds 2400 tokens, and the instructions and tools of nyxar alone take about"), "{said:?}");
    }
}
