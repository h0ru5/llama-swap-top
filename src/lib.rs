pub mod poll;

use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Llama,
    Comfy,
    Vllm,
    Other,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Running {
    pub model: String,
    pub state: String,
    #[serde(default)]
    cmd: String,
    #[serde(default)]
    pub proxy: String,
    #[serde(skip, default = "other")]
    pub kind: Kind,
}
fn other() -> Kind {
    Kind::Other
}

#[derive(Debug, Clone, Deserialize)]
pub struct Inflight {
    pub id: String,
    pub model: String,
    pub req_path: String,
    #[serde(default)]
    pub remote_ip: String,
    #[serde(default)]
    pub resp_bytes: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Tokens {
    pub cache_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub prompt_per_second: f64,
    pub tokens_per_second: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Activity {
    #[serde(default)]
    pub task: String,
    pub timestamp: String,
    pub src: String,
    pub model: String,
    pub resp_status_code: u16,
    pub duration_ms: u64,
    #[serde(default)]
    pub tokens: Tokens,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NextToken {
    pub n_decoded: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Slot {
    pub id: u32,
    pub is_processing: bool,
    pub id_task: i64,
    pub n_prompt_tokens: u64,
    pub n_prompt_tokens_processed: u64,
    pub n_prompt_tokens_cache: u64,
    pub next_token: Vec<NextToken>,
}

impl Slot {
    pub fn n_decoded(&self) -> u64 {
        self.next_token.first().map_or(0, |t| t.n_decoded)
    }
}

pub fn parse_running(s: &str) -> serde_json::Result<Vec<Running>> {
    #[derive(Deserialize)]
    struct R {
        running: Vec<Running>,
    }
    let mut r: R = serde_json::from_str(s)?;
    for m in &mut r.running {
        // Strata started with --slots-endpoint 1 serves a llama.cpp-shaped /slots; without it /slots 404s and the plain row stays.
        m.kind = if m.cmd.contains("llama-server") || m.cmd.contains("strata") {
            Kind::Llama
        } else if m.cmd.contains("ComfyUI") {
            Kind::Comfy
        } else if m.cmd.contains("vllm") {
            Kind::Vllm
        } else {
            Kind::Other
        };
    }
    Ok(r.running)
}

/// Finds the first `inflight` snapshot in a llama-swap /api/events SSE body.
pub fn parse_inflight_snapshot(sse: &str) -> Option<Vec<Inflight>> {
    #[derive(Deserialize)]
    struct Ev {
        #[serde(rename = "type")]
        kind: String,
        data: String,
    }
    #[derive(Deserialize)]
    struct Snap {
        operation: String,
        #[serde(default)]
        requests: Vec<Inflight>,
    }
    sse.lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter_map(|d| serde_json::from_str::<Ev>(d).ok())
        .filter(|e| e.kind == "inflight")
        .filter_map(|e| serde_json::from_str::<Snap>(&e.data).ok())
        .find(|s| s.operation == "snapshot")
        .map(|s| s.requests)
}

pub fn parse_activity(s: &str) -> serde_json::Result<Vec<Activity>> {
    #[derive(Deserialize)]
    struct A {
        data: Vec<Activity>,
    }
    Ok(serde_json::from_str::<A>(s)?.data)
}

pub fn parse_slots(s: &str) -> serde_json::Result<Vec<Slot>> {
    serde_json::from_str(s)
}

/// Prefill and decode tok/s between two samples of one slot. None when nothing moved or the task changed.
pub fn slot_rates(prev: &Slot, cur: &Slot, dt: f64) -> (Option<f64>, Option<f64>) {
    if prev.id_task != cur.id_task || dt <= 0.0 {
        return (None, None);
    }
    let rate = |a: u64, b: u64| (b > a).then(|| (b - a) as f64 / dt);
    (
        rate(
            prev.n_prompt_tokens_processed,
            cur.n_prompt_tokens_processed,
        ),
        rate(prev.n_decoded(), cur.n_decoded()),
    )
}

pub fn fmt_dur(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=9 => format!("{:.1}s", ms as f64 / 1000.0),
        10..=59 => format!("{s}s"),
        60..=3599 => format!("{}m{:02}s", s / 60, s % 60),
        _ => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
    }
}

/// Direct URL of a backend: the server's host with the proxy's port.
/// Fallback for when llama-swap's /upstream/<model> route fails.
pub fn backend_url(server: &str, proxy: &str) -> Option<String> {
    let port = proxy.trim_end_matches('/').rsplit_once(':')?.1;
    let (scheme, rest) = server.split_once("://")?;
    let host = rest.rsplit_once(':').map_or(rest, |(h, _)| h);
    Some(format!("{scheme}://{host}:{port}"))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ComfyJob {
    pub model: String,
    pub width: u64,
    pub height: u64,
    pub frames: Option<u64>,
    pub steps: Option<u64>,
}

impl ComfyJob {
    pub fn summary(&self) -> String {
        let mut parts = vec![self.model.clone()];
        if self.width > 0 {
            parts.push(format!("{}x{}", self.width, self.height));
        }
        parts.extend(self.frames.map(|f| format!("{f}f")));
        parts.extend(self.steps.map(|s| format!("{s} steps")));
        parts.join(" ")
    }
}

#[derive(Debug, Clone, Default)]
pub struct ComfyQueue {
    pub running: usize,
    pub pending: usize,
    pub job: Option<ComfyJob>,
}

#[derive(Debug, Clone, Default)]
pub struct ComfyView {
    pub queue: ComfyQueue,
    /// Live progress or last log line while a job runs.
    pub phase: Option<String>,
    /// (free, total) bytes of the first GPU.
    pub vram: Option<(u64, u64)>,
}

pub fn parse_comfy_queue(s: &str) -> serde_json::Result<ComfyQueue> {
    #[derive(Deserialize)]
    struct Q {
        queue_running: Vec<serde_json::Value>,
        queue_pending: Vec<serde_json::Value>,
    }
    let q: Q = serde_json::from_str(s)?;
    // Queue items are [number, prompt_id, graph, extra_data, outputs].
    let job = q
        .queue_running
        .first()
        .and_then(|item| item.get(2))
        .and_then(summarize_graph);
    Ok(ComfyQueue {
        running: q.queue_running.len(),
        pending: q.queue_pending.len(),
        job,
    })
}

/// Best-effort summary of a ComfyUI API graph: main model, size, frames, steps.
fn summarize_graph(graph: &serde_json::Value) -> Option<ComfyJob> {
    let nodes: Vec<(&str, &serde_json::Map<String, serde_json::Value>)> = graph
        .as_object()?
        .values()
        .filter_map(|n| {
            Some((
                n.get("class_type")?.as_str()?,
                n.get("inputs")?.as_object()?,
            ))
        })
        .collect();
    if nodes.is_empty() {
        return None;
    }
    let input = |key: &str| nodes.iter().find_map(|(_, i)| i.get(key));
    let num = |key: &str| input(key).and_then(|v| v.as_u64());
    let model = ["unet_name", "ckpt_name"]
        .iter()
        .find_map(|k| input(k)?.as_str())
        .map(|m| {
            let base = m.rsplit('/').next().unwrap_or(m);
            base.rsplit_once('.')
                .map_or(base, |(stem, _)| stem)
                .to_string()
        })
        .unwrap_or_else(|| "?".into());
    // Prefer the latent's size: it is what gets sampled.
    let size = nodes
        .iter()
        .filter(|(_, i)| i.contains_key("width") && i.contains_key("height"))
        .max_by_key(|(c, _)| c.contains("Latent"))
        .map(|(_, i)| {
            (
                i["width"].as_u64().unwrap_or(0),
                i["height"].as_u64().unwrap_or(0),
            )
        });
    let steps = num("steps").or_else(|| {
        let sig = nodes
            .iter()
            .find(|(c, _)| *c == "ManualSigmas")?
            .1
            .get("sigmas")?
            .as_str()?;
        Some(sig.split(',').count() as u64 - 1)
    });
    let (width, height) = size.unwrap_or((0, 0));
    Some(ComfyJob {
        model,
        width,
        height,
        frames: num("length").or_else(|| num("frames_number")),
        steps,
    })
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            it.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            out.push(c);
        }
    }
    out
}

/// "38%|███▊ | 3/8 [00:12<00:19,  3.90s/it]" -> "step 3/8 38% 3.90s/it eta 00:19"
fn tqdm(line: &str) -> Option<String> {
    let (pct, rest) = line.split_once('%')?;
    let pct: u32 = pct.trim().parse().ok()?;
    let (steps, bracket) = rest.rsplit('|').next()?.trim().split_once(" [")?;
    let (times, rate) = bracket.split_once(',')?;
    let eta = times.split_once('<')?.1;
    Some(format!(
        "step {steps} {pct}% {} eta {eta}",
        rate.trim().trim_end_matches(']')
    ))
}

/// Current ComfyUI activity from /internal/logs/raw: tqdm progress if sampling, else the last log message.
pub fn comfy_phase(logs: &str) -> serde_json::Result<Option<String>> {
    #[derive(Deserialize)]
    struct E {
        m: String,
    }
    #[derive(Deserialize)]
    struct L {
        entries: Vec<E>,
    }
    let l: L = serde_json::from_str(logs)?;
    Ok(l.entries
        .iter()
        .rev()
        .map(|e| strip_ansi(&e.m))
        .find(|m| !m.trim().is_empty())
        .map(|m| {
            let m = m.trim();
            let m = m
                .strip_prefix('[')
                .and_then(|r| r.split_once("] "))
                .map_or(m, |(_, msg)| msg);
            tqdm(m).unwrap_or_else(|| m.to_string())
        }))
}

pub fn parse_vram(stats: &str) -> serde_json::Result<Option<(u64, u64)>> {
    let v: serde_json::Value = serde_json::from_str(stats)?;
    let d = &v["devices"][0];
    Ok(d["vram_free"].as_u64().zip(d["vram_total"].as_u64()))
}

/// Prometheus text format, summed per metric name across label sets (engines, reasons).
/// Exact names only, so `foo_total` never mixes with `foo_per_pos_total`.
pub fn parse_prom(s: &str) -> HashMap<String, f64> {
    let mut m = HashMap::new();
    for l in s.lines().filter(|l| !l.starts_with('#')) {
        let name = l.split(['{', ' ']).next().unwrap_or("");
        if let Some(v) = l.rsplit(' ').next().and_then(|v| v.parse::<f64>().ok()) {
            *m.entry(name.to_string()).or_insert(0.0) += v;
        }
    }
    m
}

/// Live vLLM state from /metrics. Counters are kept to diff against the next poll.
#[derive(Debug, Clone, Default)]
pub struct VllmView {
    pub m: HashMap<String, f64>,
    /// Generated tokens per second over all running requests.
    pub tg: Option<f64>,
    /// Prefix cache hit rate (0..1) of the prompts that arrived since the last poll.
    pub hit_now: Option<f64>,
}

impl VllmView {
    fn get(&self, k: &str) -> f64 {
        self.m.get(&format!("vllm:{k}")).copied().unwrap_or(0.0)
    }
    pub fn running(&self) -> u64 {
        self.get("num_requests_running") as u64
    }
    pub fn waiting(&self) -> u64 {
        self.get("num_requests_waiting") as u64
    }
    /// KV cache use, 0..1. ponytail: summed over engines, wrong with data parallel > 1.
    pub fn kv(&self) -> f64 {
        self.get("kv_cache_usage_perc")
    }
    /// Prefix cache hit rate since the server started.
    pub fn hit_total(&self) -> Option<f64> {
        let q = self.get("prefix_cache_queries_total");
        (q > 0.0).then(|| self.get("prefix_cache_hits_total") / q)
    }
    /// Share of speculative draft tokens accepted since the server started.
    pub fn draft_acc(&self) -> Option<f64> {
        let d = self.get("spec_decode_num_draft_tokens_total");
        (d > 0.0).then(|| self.get("spec_decode_num_accepted_tokens_total") / d)
    }
}

#[derive(Debug, Clone)]
pub struct SlotView {
    pub slot: Slot,
    pub pp: Option<f64>,
    pub tg: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct ServerState {
    pub name: String,
    pub error: Option<String>,
    pub running: Vec<Running>,
    pub inflight: Vec<Inflight>,
    pub activity: Vec<Activity>,
    pub slots: HashMap<String, Vec<SlotView>>,
    pub comfy: HashMap<String, ComfyView>,
    pub vllm: HashMap<String, VllmView>,
}

impl ServerState {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Store a new slot sample; `dt` is seconds since the previous sample.
    /// A rate that stops moving keeps its last value until the task changes.
    pub fn apply_slots(&mut self, model: &str, slots: Vec<Slot>, dt: f64) {
        let prev = self.slots.remove(model).unwrap_or_default();
        let views = slots
            .into_iter()
            .map(|slot| {
                let old = prev
                    .iter()
                    .find(|v| v.slot.id == slot.id && v.slot.id_task == slot.id_task);
                let (pp, tg) = old.map_or((None, None), |o| {
                    let (pp, tg) = slot_rates(&o.slot, &slot, dt);
                    (pp.or(o.pp), tg.or(o.tg))
                });
                SlotView { slot, pp, tg }
            })
            .collect();
        self.slots.insert(model.into(), views);
    }

    /// Store a new /metrics sample; `dt` is seconds since the previous one.
    pub fn apply_vllm(&mut self, model: &str, m: HashMap<String, f64>, dt: f64) {
        let prev = self.vllm.remove(model);
        let mut v = VllmView {
            m,
            ..Default::default()
        };
        if let Some(p) = prev.filter(|_| dt > 0.0) {
            let d = |k: &str| v.get(k) - p.get(k);
            let out = d("generation_tokens_total");
            let (q, hits) = (
                d("prefix_cache_queries_total"),
                d("prefix_cache_hits_total"),
            );
            // A counter that went down means vLLM restarted: no rate this round.
            v.tg = (out >= 0.0 && v.running() > 0).then_some(out / dt);
            v.hit_now = if q > 0.0 { Some(hits / q) } else { p.hit_now };
        }
        self.vllm.insert(model.into(), v);
    }
}

fn rate(r: Option<f64>) -> String {
    r.map_or("-".into(), |r| format!("{r:.0} t/s"))
}

fn head(s: &str) -> Line<'static> {
    Line::from(s.to_string().bold().fg(Color::Cyan))
}

fn server_lines(st: &ServerState) -> Vec<Line<'static>> {
    let dim = Style::new().fg(Color::DarkGray);
    let mut out = vec![];
    if let Some(e) = &st.error {
        out.push(Line::from(format!("error: {e}").red()));
    }

    out.push(head("Loaded"));
    if st.running.is_empty() {
        out.push(Line::styled("  (none)", dim));
    }
    for m in &st.running {
        let mut spans = vec![
            Span::raw(format!("  {:<34} ", m.model)),
            Span::styled(format!("{:<9}", m.state), dim),
        ];
        if let Some(c) = st.comfy.get(&m.model) {
            spans.push(Span::raw(format!(
                " {} running, {} queued",
                c.queue.running, c.queue.pending
            )));
            if let Some((free, total)) = c.vram {
                spans.push(Span::styled(
                    format!(
                        "  VRAM {:.1}/{:.1} GB free",
                        free as f64 / 1e9,
                        total as f64 / 1e9
                    ),
                    dim,
                ));
            }
        }
        if let Some(v) = st.vllm.get(&m.model) {
            let pct = |r: Option<f64>| r.map_or("-".into(), |r| format!("{:.0}%", r * 100.0));
            spans.push(Span::raw(format!(
                " {} running, {} queued  tg {:>7}",
                v.running(),
                v.waiting(),
                match v.tg {
                    Some(t) if t > 0.0 => format!("{t:.0} t/s"),
                    Some(_) => "prefill".into(),
                    None => "-".into(),
                }
            )));
            let mut extra = format!(
                "  KV {:.0}%  cache hit {} now, {} total",
                v.kv() * 100.0,
                pct(v.hit_now),
                pct(v.hit_total())
            );
            if v.draft_acc().is_some() {
                extra += &format!("  draft acc {}", pct(v.draft_acc()));
            }
            spans.push(Span::styled(extra, dim));
        }
        out.push(Line::from(spans));
    }

    out.push(head("Running requests"));
    if st.inflight.is_empty() && !st.slots.values().flatten().any(|v| v.slot.is_processing) {
        out.push(Line::styled("  (idle)", dim));
    }
    // Requests of models without slot data (ComfyUI, ...) keep the plain row.
    for r in st
        .inflight
        .iter()
        .filter(|r| !st.slots.contains_key(&r.model))
    {
        out.push(Line::raw(format!(
            "  {:<31} {:>7}  {:<22} {:<15} {:>7} KB",
            r.model,
            fmt_dur(r.elapsed_ms),
            r.req_path,
            r.remote_ip,
            r.resp_bytes / 1024
        )));
    }

    let mut models: Vec<_> = st.slots.keys().collect();
    models.sort();
    for m in models {
        // llama-swap and llama.cpp share no request id. Pair them by age: the oldest
        // request owns the oldest task (id_task only grows). Requests left over wait for a slot.
        // ponytail: wrong pairing possible when a short request finishes between the two polls.
        let mut reqs: Vec<_> = st.inflight.iter().filter(|r| &r.model == m).collect();
        reqs.sort_by_key(|r| std::cmp::Reverse(r.elapsed_ms));
        let mut slots: Vec<_> = st.slots[m]
            .iter()
            .filter(|v| v.slot.is_processing)
            .collect();
        slots.sort_by_key(|v| v.slot.id_task);
        for i in 0..reqs.len().max(slots.len()) {
            let r = reqs.get(i);
            let elapsed = r.map_or(String::new(), |r| fmt_dur(r.elapsed_ms));
            let ip = r.map_or("", |r| r.remote_ip.as_str());
            let body = match slots.get(i) {
                None => "waiting".to_string(),
                Some(v) => {
                    let s = &v.slot;
                    let done = s.n_prompt_tokens_processed + s.n_prompt_tokens_cache;
                    if s.n_decoded() > 0 {
                        format!(
                            "#{} gen     in {:>6} cache {:<6} pp {:>8}  out {:>5} tg {:>7}",
                            s.id,
                            s.n_prompt_tokens,
                            s.n_prompt_tokens_cache,
                            rate(v.pp),
                            s.n_decoded(),
                            rate(v.tg)
                        )
                    } else {
                        let pct = (done * 100)
                            .checked_div(s.n_prompt_tokens)
                            .unwrap_or(0)
                            .min(100);
                        format!(
                            "#{} prefill {:>3}% {:>6}/{:<6} cache {:<6} pp {:>8}",
                            s.id,
                            pct,
                            done,
                            s.n_prompt_tokens,
                            s.n_prompt_tokens_cache,
                            rate(v.pp)
                        )
                    }
                }
            };
            out.push(Line::raw(format!(
                "  {m:<31} {elapsed:>7}  {body:<82} {ip}"
            )));
        }
    }

    let mut comfy: Vec<_> = st.comfy.iter().collect();
    comfy.sort_by_key(|(m, _)| *m);
    for (m, c) in comfy {
        if let Some(job) = &c.queue.job {
            out.push(Line::raw(format!(
                "  {:<31} {}  {}",
                m,
                job.summary(),
                c.phase.as_deref().unwrap_or("")
            )));
        }
    }

    out.push(head("Recent"));
    for a in &st.activity {
        let t = &a.tokens;
        let src = a.src.trim_start_matches("ip:");
        let status = Span::styled(
            format!("{:>3}", a.resp_status_code),
            if a.resp_status_code == 200 {
                dim
            } else {
                Style::new().fg(Color::Red)
            },
        );
        out.push(Line::from(vec![
            Span::styled(format!("  {} ", a.timestamp.get(11..19).unwrap_or("")), dim),
            Span::raw(format!("{:<34} ", a.model)),
            status,
            Span::raw(match a.task.as_str() {
                "decision" => format!(
                    " {:>7}  in {:>6}  {}",
                    fmt_dur(a.duration_ms),
                    t.input_tokens.max(0),
                    src
                ),
                "image_generation" => format!(" {:>7}  {}", fmt_dur(a.duration_ms), src),
                _ => format!(
                    " {:>7}  in {:>6} cache {:>6} out {:>5}  pp {:>5.0}  tg {:>5.1}  {}",
                    fmt_dur(a.duration_ms),
                    t.input_tokens.max(0),
                    t.cache_tokens.max(0),
                    t.output_tokens.max(0),
                    t.prompt_per_second.max(0.0),
                    t.tokens_per_second.max(0.0),
                    src
                ),
            }),
        ]));
    }
    out
}

pub fn render(f: &mut Frame, servers: &[ServerState]) {
    let areas = Layout::vertical(servers.iter().map(|_| Constraint::Fill(1))).split(f.area());
    for (st, area) in servers.iter().zip(areas.iter()) {
        let block = Block::bordered()
            .title(Line::from(format!(" {} ", st.name)).add_modifier(Modifier::BOLD));
        f.render_widget(Paragraph::new(server_lines(st)).block(block), *area);
    }
}

/// q, Esc and Ctrl-C quit. Raw mode delivers Ctrl-C as a key, not as SIGINT.
pub fn is_quit(k: &ratatui::crossterm::event::KeyEvent) -> bool {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    matches!(k.code, KeyCode::Char('q') | KeyCode::Esc)
        || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL))
}

/// Servers to watch: command line args, else SWAPTOP_SERVERS (comma or space separated), else localhost.
pub fn server_list(args: Vec<String>, env: Option<String>) -> Vec<String> {
    // Paths are appended to the URL, so "http://host:8000/" must lose its slash.
    let trim = |s: &str| s.trim_end_matches('/').to_string();
    if !args.is_empty() {
        return args.iter().map(|s| trim(s)).collect();
    }
    let from_env: Vec<String> = env
        .unwrap_or_default()
        .split([',', ' '])
        .filter(|s| !s.is_empty())
        .map(trim)
        .collect();
    if from_env.is_empty() {
        vec!["http://localhost:8000".into()]
    } else {
        from_env
    }
}
