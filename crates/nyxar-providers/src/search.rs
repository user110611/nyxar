//! Web search. Most providers run it on their side, as a small request of its
//! own next to the chat: that way the history stays the same for all of them.
//! For the rest there is Exa, which lets programs search without a key.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::Usage;
use crate::limits::is_limit;

/// Takes searches from agents without a key, see <https://exa.ai/auth.md>.
const EXA: &str = "https://mcp.exa.ai/mcp";
/// How many pages to ask for where that is up to nyxar.
const RESULTS: usize = 6;

#[derive(Debug, Clone, Default)]
pub struct SearchRequest {
    /// The model of the chat. It searches when the cheap one cannot. Empty when
    /// the chat is with another provider.
    pub model: String,
    /// What to do with the query, for providers where a model searches.
    pub system: String,
    pub query: String,
    /// Answers that were of no use. They cost money all the same, also when
    /// the search fails or is given up in the end.
    pub wasted: Arc<Mutex<Vec<Found>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// May be empty.
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    /// An answer, or what the pages say.
    pub text: String,
    pub sources: Vec<Source>,
    /// The model that searched; empty when none took part.
    pub model: String,
    pub usage: Usage,
    /// How often it searched. With none the answer comes from memory.
    pub searches: u64,
    /// What the searches cost in dollars, without the tokens.
    pub fee: f64,
    /// All of it in dollars, when the provider says so.
    pub total: Option<f64>,
    /// Pages with the same search that the provider wants shown.
    pub pages: Vec<String>,
    /// Why there is no answer, in a reply that has a price nevertheless.
    pub problem: Option<String>,
}

impl Found {
    /// Adds a source, unless it is there already.
    pub(crate) fn add(&mut self, title: &Value, url: &Value) {
        let Some(url) = url.as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")) else { return };
        let title = title.as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        match self.sources.iter_mut().find(|s| s.url == url) {
            Some(s) if s.title.is_empty() => s.title = title,
            Some(_) => {}
            None => self.sources.push(Source { title, url: url.into() }),
        }
    }

    /// Notes the first of the reasons that is a text, if there is no answer.
    fn explain(&mut self, reasons: &[&Value]) {
        if self.text.trim().is_empty() {
            let why = reasons.iter().find_map(|v| v.as_str()).unwrap_or("no reason given");
            self.problem = Some(format!("{} gave no answer: {why}", self.model));
        }
    }
}

/// Asks the cheap model first, then the one of the chat, until one of them
/// really searched.
pub(crate) async fn try_models<F: Future<Output = Result<Found>>>(cheap: Option<&str>, req: &SearchRequest, ask: impl Fn(String) -> F) -> Result<Found> {
    let mut models: Vec<&str> = cheap.into_iter().chain([req.model.as_str()]).filter(|m| !m.is_empty()).collect();
    models.dedup();
    let mut error = anyhow!("no model to search with");
    for model in models {
        match ask(model.to_string()).await {
            Ok(found) if found.problem.is_none() && found.searches > 0 && !found.text.trim().is_empty() => return Ok(found),
            Ok(found) => {
                error = anyhow!(found.problem.clone().unwrap_or_else(|| format!("{model} answered without a web search")));
                req.wasted.lock().unwrap().push(found);
            }
            Err(e) => {
                let said = format!("{e:#}");
                error = e;
                // Another model of the same account would hit the same wall.
                if is_limit(&said) || ["401", "402"].iter().any(|s| said.contains(s)) {
                    break;
                }
            }
        }
    }
    Err(error)
}

/// The answer to a request, or an error with what the service said.
pub(crate) async fn read_json(who: &str, request: reqwest::RequestBuilder) -> Result<Value> {
    let resp = request.send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let error = &v["error"];
    if !status.is_success() || (!error.is_null() && v["status"] != "failed") {
        let said = error["message"].as_str().or(error.as_str()).or(v["message"].as_str()).unwrap_or(&text);
        // What the provider behind OpenRouter said.
        let raw = error["metadata"]["raw"].as_str().map(|r| format!(" {r}")).unwrap_or_default();
        bail!("{who} returned {status}: {}", format!("{said}{raw}").chars().take(300).collect::<String>());
    }
    Ok(v)
}

/// The same for a model that may not take all of the body: what it refuses by
/// name is left out.
pub(crate) async fn read_json_from_model(who: &str, mut body: Value, request: impl Fn(&Value) -> reqwest::RequestBuilder) -> Result<Value> {
    loop {
        let e = match read_json(who, request(&body)).await {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let said = e.to_string();
        let refused = ["returned 400", "returned 404"].iter().any(|s| said.contains(s));
        let field = ["reasoning", "tool_choice"].into_iter().find(|f| refused && said.contains(f) && body.get(f).is_some());
        let Some(field) = field else { return Err(e) };
        body.as_object_mut().map(|b| b.remove(field));
    }
}

/// The body of a search with the Responses API of OpenAI.
pub(crate) fn responses_body(model: &str, req: &SearchRequest) -> Value {
    json!({
        "model": model,
        "instructions": req.system,
        "input": [{"role": "user", "content": req.query}],
        // Without this the API takes the user to be in the US.
        "tools": [{"type": "web_search", "user_location": {"type": "approximate"}}],
        "tool_choice": "required",
        "include": ["web_search_call.action.sources"],
        "reasoning": {"effort": "low"},
        "store": false,
    })
}

/// Reads the finished `items` of an answer of the Responses API, and the
/// `response` around them.
pub(crate) fn from_responses(items: &[Value], response: &Value, model: &str) -> Found {
    let mut found = Found { model: model.into(), usage: crate::chatgpt::usage_of(&response["usage"]), ..Default::default() };
    for part in items.iter().filter(|i| i["type"] == "message").filter_map(|i| i["content"].as_array()).flatten() {
        found.text += part["text"].as_str().unwrap_or_default();
        for a in part["annotations"].as_array().into_iter().flatten().filter(|a| a["type"] == "url_citation") {
            found.add(&a["title"], &a["url"]);
        }
    }
    let calls = || items.iter().filter(|i| i["type"] == "web_search_call" && i["status"] != "failed");
    for s in calls().filter_map(|c| c["action"]["sources"].as_array()).flatten() {
        found.add(&Value::Null, &s["url"]);
    }
    // Opening a page is such a call too, but not a search.
    let searched = calls().filter(|c| c["action"]["type"].as_str().is_none_or(|t| t == "search")).count() as u64;
    found.searches = response["tool_usage"]["web_search"]["num_requests"].as_u64().unwrap_or(searched).max(searched.min(1));
    found.explain(&[&response["error"]["message"], &response["incomplete_details"]["reason"]]);
    found
}

/// For Google's own API, next to the one that speaks like OpenAI.
pub(crate) fn gemini_body(req: &SearchRequest) -> Value {
    json!({
        "systemInstruction": {"parts": [{"text": req.system}]},
        "contents": [{"role": "user", "parts": [{"text": req.query}]}],
        "tools": [{"google_search": {}}],
        "store": false,
    })
}

pub(crate) fn from_gemini(v: &Value, model: &str) -> Result<Found> {
    let answer = &v["candidates"][0];
    let n = |name: &str| v["usageMetadata"][name].as_u64().unwrap_or(0);
    let cached = n("cachedContentTokenCount").min(n("promptTokenCount"));
    let usage = Usage {
        input_tokens: n("promptTokenCount") - cached + n("toolUsePromptTokenCount"),
        output_tokens: n("candidatesTokenCount") + n("thoughtsTokenCount"),
        cache_read_tokens: cached,
        cache_write_tokens: 0,
    };
    let mut found = Found { model: model.into(), usage, ..Default::default() };
    for part in answer["content"]["parts"].as_array().into_iter().flatten().filter(|p| p["thought"] != true) {
        found.text += part["text"].as_str().unwrap_or_default();
    }
    let about = &answer["groundingMetadata"];
    for chunk in about["groundingChunks"].as_array().into_iter().flatten() {
        found.add(&chunk["web"]["title"], &chunk["web"]["uri"]);
    }
    let queries: Vec<&str> = about["webSearchQueries"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|q| !q.is_empty()).collect();
    // No fee: the first 5000 searches of a month are free.
    found.searches = if found.sources.is_empty() { 0 } else { queries.len().max(1) as u64 };
    for q in queries.into_iter().take(5) {
        found.pages.push(reqwest::Url::parse_with_params("https://www.google.com/search", [("q", q)])?.into());
    }
    found.explain(&[&v["promptFeedback"]["blockReason"], &answer["finishMessage"], &answer["finishReason"]]);
    Ok(found)
}

/// OpenRouter searches for any model that can call tools.
pub(crate) fn openrouter_body(model: &str, req: &SearchRequest) -> Value {
    let tool = "openrouter:web_search";
    json!({
        "model": model,
        "messages": [{"role": "system", "content": req.system}, {"role": "user", "content": req.query}],
        "tools": [{"type": tool, "parameters": {"engine": "exa", "max_results": RESULTS, "max_uses": 1}}],
        "tool_choice": {"type": tool},
        "max_tokens": 4000,
    })
}

pub(crate) fn from_openrouter(v: &Value, model: &str) -> Found {
    let choice = &v["choices"][0];
    let message = &choice["message"];
    let mut found = Found {
        text: message["content"].as_str().unwrap_or_default().into(),
        model: model.into(),
        usage: crate::openai::usage_of(&v["usage"]),
        total: v["usage"]["cost"].as_f64(),
        ..Default::default()
    };
    for a in message["annotations"].as_array().into_iter().flatten().filter(|a| a["type"] == "url_citation") {
        found.add(&a["url_citation"]["title"], &a["url_citation"]["url"]);
    }
    let counted = v["usage"]["server_tool_use_details"]["web_search_requests"].as_u64().unwrap_or(0);
    found.searches = counted.max(u64::from(!found.sources.is_empty()));
    // The price of a search with the engine `exa`, which is a part of the total.
    found.fee = (found.searches as f64 * 0.007).min(found.total.unwrap_or(f64::MAX));
    found.explain(&[&choice["error"]["message"], &choice["finish_reason"]]);
    found
}

/// A search that takes no model and gives back pages: the body to send.
pub(crate) fn pages_body(deepseek: bool, query: &str) -> Value {
    match deepseek {
        true => json!({"query": query, "count": RESULTS}),
        false => json!({"search_engine": "search-prime", "search_query": query, "count": RESULTS}),
    }
}

/// The pages that DeepSeek or Z.ai found, for `price` dollars.
pub(crate) fn from_pages(v: &Value, price: f64) -> Result<Found> {
    let mut found = Found { searches: 1, ..Default::default() };
    let Some(pages) = v["results"].as_array().or(v["search_result"].as_array()) else {
        bail!("no results in the answer: {}", v["message"].as_str().or(v["msg"].as_str()).unwrap_or("no reason given"));
    };
    for p in pages {
        let url = if p["url"].is_string() { &p["url"] } else { &p["link"] };
        let said = ["summary", "content", "snippet"].iter().filter_map(|k| p[*k].as_str()).find(|t| !t.trim().is_empty()).unwrap_or_default();
        let date = ["date", "publish_date"].iter().find_map(|k| p[*k].as_str()).filter(|d| !d.is_empty());
        let date = date.map(|d| format!("Published: {d}\n")).unwrap_or_default();
        found.text += &format!("Title: {}\nURL: {}\n{date}{}\n\n---\n\n", p["title"].as_str().unwrap_or_default(), url.as_str().unwrap_or_default(), said.trim());
        found.add(&p["title"], url);
    }
    // Neither takes money for a search that found nothing.
    found.fee = if found.sources.is_empty() { 0.0 } else { price };
    Ok(found)
}

/// Searches without a model. Exa gets the query, and the key in
/// `EXA_API_KEY` if there is one: without it there are few searches a day.
pub async fn search_exa(query: &str) -> Result<Found> {
    let key = std::env::var("EXA_API_KEY").ok().filter(|k| !k.trim().is_empty());
    search_exa_at(EXA, key.as_deref(), query).await
}

async fn search_exa_at(url: &str, key: Option<&str>, query: &str) -> Result<Found> {
    let arguments = json!({"query": query, "objective": query, "numResults": RESULTS});
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "web_search_exa", "arguments": arguments}});
    let mut request = reqwest::Client::new().post(url).header("Accept", "application/json, text/event-stream").json(&body);
    if let Some(key) = key {
        request = request.header("x-api-key", key.trim());
    }
    let resp = request.timeout(Duration::from_secs(40)).send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    let found = match status.is_success() {
        true => from_exa(&text),
        false => Err(anyhow!("Exa returned {status}: {}", text.chars().take(300).collect::<String>())),
    };
    found.map_err(|e| {
        let used_up = status.as_u16() == 429 || e.to_string().to_lowercase().contains("rate limit");
        if used_up && key.is_none() {
            anyhow!("The free searches without a key are used up. Connect Claude, OpenAI, ChatGPT or OpenRouter with /login, or put a free key from https://dashboard.exa.ai/mcp-key into the variable EXA_API_KEY.")
        } else {
            e
        }
    })
}

fn from_exa(text: &str) -> Result<Found> {
    let events = text.lines().filter_map(|l| l.strip_prefix("data:")).chain([text]);
    let v = events.filter_map(|d| serde_json::from_str::<Value>(d).ok()).find(|v| v["result"].is_object() || v["error"].is_object());
    let Some(v) = v else { bail!("Exa gave an answer that nyxar does not understand") };
    let parts = v["result"]["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str());
    let said = parts.collect::<Vec<_>>().join("\n\n");
    if v["error"].is_object() || v["result"]["isError"] == true {
        let why = v["error"]["message"].as_str().unwrap_or(&said);
        bail!("Exa: {}", why.chars().take(300).collect::<String>());
    }
    let mut found = Found { searches: 1, ..Default::default() };
    let mut title = "";
    for line in said.lines() {
        if let Some(t) = line.strip_prefix("Title: ") {
            title = t;
        } else if let Some(u) = line.strip_prefix("URL: ") {
            found.add(&title.into(), &u.trim().into());
        }
    }
    found.text = said;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(f: &Found) -> Vec<(&str, &str)> {
        f.sources.iter().map(|s| (s.title.as_str(), s.url.as_str())).collect()
    }

    #[test]
    fn reads_what_openai_found() {
        let items = [
            json!({"type": "web_search_call", "status": "completed", "action": {"type": "search", "query": "q", "sources": [{"type": "url", "url": "https://a.example/"}, {"type": "url", "url": "https://b.example/"}, {"type": "oai-weather"}]}}),
            json!({"type": "web_search_call", "status": "completed", "action": {"type": "open_page", "url": "https://a.example/"}}),
            json!({"type": "message", "content": [{"type": "output_text", "text": "It is 7.", "annotations": [{"type": "url_citation", "url": "https://a.example/", "title": "A  page"}]}]}),
        ];
        let response = json!({"usage": {"input_tokens": 100, "input_tokens_details": {"cached_tokens": 40}, "output_tokens": 5}});
        let f = from_responses(&items, &response, "m");
        assert_eq!((f.text.as_str(), f.searches, f.usage.input_tokens, f.usage.cache_read_tokens), ("It is 7.", 1, 60, 40));
        assert_eq!(urls(&f), [("A page", "https://a.example/"), ("", "https://b.example/")]);
        // The bill counts when it is there.
        let f = from_responses(&items, &json!({"tool_usage": {"web_search": {"num_requests": 3}}}), "m");
        assert_eq!(f.searches, 3);
        assert_eq!(from_responses(&items[2..], &json!({}), "m").searches, 0);
        let f = from_responses(&items[..2], &json!({"incomplete_details": {"reason": "max_output_tokens"}}), "m");
        assert!(f.problem.unwrap().ends_with("max_output_tokens") && f.searches == 1);
    }

    #[test]
    fn reads_what_gemini_found() {
        let v = json!({
            "candidates": [{
                "content": {"parts": [{"text": "hm", "thought": true}, {"text": "It is "}, {"text": "7."}]},
                "groundingMetadata": {
                    "webSearchQueries": ["rust & cargo"],
                    "groundingChunks": [{"web": {"uri": "https://vertexaisearch.example/x", "title": "a.example"}}]
                }
            }],
            "usageMetadata": {"promptTokenCount": 10, "toolUsePromptTokenCount": 90, "candidatesTokenCount": 4, "thoughtsTokenCount": 6}
        });
        let f = from_gemini(&v, "g").unwrap();
        assert_eq!((f.text.as_str(), f.searches, f.usage.input_tokens, f.usage.output_tokens), ("It is 7.", 1, 100, 10));
        assert_eq!(f.pages, ["https://www.google.com/search?q=rust+%26+cargo"]);
        assert_eq!(urls(&f), [("a.example", "https://vertexaisearch.example/x")]);
        // Without sources the answer came from memory.
        assert_eq!(from_gemini(&json!({"candidates": [{"content": {"parts": [{"text": "7"}]}}]}), "g").unwrap().searches, 0);
        assert!(from_gemini(&json!({"promptFeedback": {"blockReason": "SAFETY"}}), "g").unwrap().problem.unwrap().ends_with("SAFETY"));
    }

    #[test]
    fn reads_what_openrouter_found() {
        let v = json!({
            "choices": [{"message": {"content": "It is 7.", "annotations": [{"type": "url_citation", "url_citation": {"url": "https://a.example/", "title": "A"}}, {"type": "file"}]}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 2, "cost": 0.0075, "server_tool_use_details": {"web_search_requests": 1}}
        });
        let f = from_openrouter(&v, "m");
        assert_eq!((f.text.as_str(), f.searches, f.total, f.fee), ("It is 7.", 1, Some(0.0075), 0.007));
        assert_eq!(urls(&f), [("A", "https://a.example/")]);
    }

    #[test]
    fn reads_lists_of_pages() {
        let f = from_pages(&json!({"results": [{"title": "A", "url": "https://a.example/", "snippet": "short", "summary": "long", "date": "2027-01-01"}]}), 0.5).unwrap();
        assert_eq!(f.text, "Title: A\nURL: https://a.example/\nPublished: 2027-01-01\nlong\n\n---\n\n");
        assert_eq!((urls(&f), f.fee), (vec![("A", "https://a.example/")], 0.5));
        let f = from_pages(&json!({"search_result": [{"title": "B", "link": "https://b.example/", "content": "text"}]}), 0.5).unwrap();
        assert_eq!(urls(&f), [("B", "https://b.example/")]);
        assert_eq!(from_pages(&json!({"results": []}), 0.5).unwrap().fee, 0.0);
        // No list is not the same as an empty one.
        assert!(from_pages(&json!({"code": 1113, "message": "no balance"}), 0.5).unwrap_err().to_string().ends_with("no balance"));
    }

    #[test]
    fn reads_what_exa_found() {
        let said = "Title: A\nURL: https://a.example/\nPublished: N/A\nHighlights:\nIt is 7.\n\n---\n\nTitle: B\nURL: https://b.example/";
        let event = |v: Value| format!("event: message\ndata: {v}\n\n");
        let f = from_exa(&event(json!({"result": {"content": [{"type": "text", "text": said}]}}))).unwrap();
        assert_eq!((urls(&f), f.text.as_str()), (vec![("A", "https://a.example/"), ("B", "https://b.example/")], said));
        assert_eq!(from_exa(&json!({"error": {"message": "busy"}}).to_string()).unwrap_err().to_string(), "Exa: busy");
        assert_eq!(from_exa(&event(json!({"result": {"isError": true, "content": [{"text": "no"}]}}))).unwrap_err().to_string(), "Exa: no");
        assert!(from_exa("<html>").is_err());
    }

    #[tokio::test]
    async fn exa_says_how_to_go_on_without_free_searches() {
        let (url, seen) = crate::chatgpt::tests::server(|head, _| {
            let said = if head.contains("x-api-key: mine") { "Title: A\nURL: https://a.example/" } else { "You've hit Exa's free MCP rate limit." };
            (200, json!({"result": {"isError": !head.contains("mine"), "content": [{"text": said}]}}).to_string())
        })
        .await;
        let e = search_exa_at(&url, None, "q").await.unwrap_err().to_string();
        assert!(e.contains("EXA_API_KEY") && e.contains("/login"), "{e}");
        assert_eq!(search_exa_at(&url, Some("mine"), "q").await.unwrap().sources.len(), 1);
        assert!(seen.lock().unwrap()[0].1.contains("\"query\":\"q\""));
    }

    #[tokio::test]
    async fn the_model_of_the_chat_helps_out() {
        let ask = |model: String| async move {
            match model.as_str() {
                "cheap" => bail!("x returned 404 Not Found: no such model"),
                "lazy" => Ok(Found { text: "from memory".into(), ..Default::default() }),
                "broke" => bail!("x returned 402 Payment Required"),
                _ => Ok(Found { text: model, searches: 1, ..Default::default() }),
            }
        };
        let of = |model: &str| SearchRequest { model: model.into(), ..Default::default() };
        let (chat, lazy) = (of("chat"), of("lazy"));
        assert_eq!(try_models(Some("cheap"), &chat, ask).await.unwrap().text, "chat");
        assert!(chat.wasted.lock().unwrap().is_empty());
        assert_eq!(try_models(Some("lazy"), &chat, ask).await.unwrap().text, "chat");
        assert!(try_models(None, &lazy, ask).await.unwrap_err().to_string().contains("without a web search"));
        // What did not help is paid for too.
        assert_eq!((chat.wasted.lock().unwrap().len(), lazy.wasted.lock().unwrap().len()), (1, 1));
        assert!(try_models(Some("broke"), &chat, ask).await.unwrap_err().to_string().contains("402"));
    }

    #[tokio::test]
    async fn a_model_gets_only_what_it_takes() {
        let (url, seen) = crate::chatgpt::tests::server(|_, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            for field in ["reasoning", "tool_choice"] {
                if v.get(field).is_some() {
                    return (400, json!({"error": {"message": "Provider returned error", "metadata": {"raw": format!("Unsupported parameter: '{field}'")}}}).to_string());
                }
            }
            if v["model"] == "gone" { (404, json!({"error": {"message": "no such model"}}).to_string()) } else { (200, "{\"ok\":1}".into()) }
        })
        .await;
        let http = reqwest::Client::new();
        let ask = |model: &str| read_json_from_model("x", json!({"model": model, "reasoning": {}, "tool_choice": "required"}), |b| http.post(&url).json(b));
        assert_eq!(ask("m").await.unwrap()["ok"], 1);
        assert_eq!(seen.lock().unwrap().len(), 3);
        assert!(ask("gone").await.unwrap_err().to_string().contains("no such model"));
    }
}
