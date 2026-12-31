//! HTTP side: fetches llama-swap and backend endpoints into a `ServerState`.

use crate::*;
use std::io::{BufRead, BufReader};
use std::time::Duration;

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .into()
}

fn get(agent: &ureq::Agent, url: &str) -> Result<String, ureq::Error> {
    agent.get(url).call()?.body_mut().read_to_string()
}

/// /api/events is an endless SSE stream; read until the inflight snapshot, then drop it.
fn inflight(agent: &ureq::Agent, base: &str) -> Result<Vec<Inflight>, String> {
    let mut resp = agent
        .get(format!("{base}/api/events"))
        .call()
        .map_err(|e| e.to_string())?;
    let reader = BufReader::new(resp.body_mut().as_reader());
    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if let Some(reqs) = parse_inflight_snapshot(&line) {
            return Ok(reqs);
        }
    }
    Err("event stream ended without inflight snapshot".into())
}

/// GET a backend path via llama-swap's /upstream/<model>, else directly on the proxy port.
fn backend_get(agent: &ureq::Agent, base: &str, m: &Running, path: &str) -> Option<String> {
    get(agent, &format!("{base}/upstream/{}{path}", m.model))
        .ok()
        .or_else(|| get(agent, &format!("{}{path}", backend_url(base, &m.proxy)?)).ok())
}

/// Refresh `st` from one llama-swap server; `dt` is seconds since the previous poll.
pub fn poll(agent: &ureq::Agent, base: &str, st: &mut ServerState, dt: f64) -> Result<(), String> {
    let e = |e: ureq::Error| e.to_string();
    st.running = parse_running(&get(agent, &format!("{base}/running")).map_err(e)?)
        .map_err(|e| e.to_string())?;
    st.inflight = inflight(agent, base)?;
    st.activity = parse_activity(&get(agent, &format!("{base}/api/metrics/activity")).map_err(e)?)
        .map_err(|e| e.to_string())?;

    st.slots
        .retain(|m, _| st.running.iter().any(|r| &r.model == m));
    st.comfy.clear();
    st.vllm
        .retain(|m, _| st.running.iter().any(|r| &r.model == m));
    for m in st.running.clone().iter().filter(|m| m.state == "ready") {
        // Backend errors are not fatal: the model may be unloading right now.
        match m.kind {
            Kind::Llama => {
                match backend_get(agent, base, m, "/slots").and_then(|s| parse_slots(&s).ok()) {
                    Some(slots) => st.apply_slots(&m.model, slots, dt),
                    None => drop(st.slots.remove(&m.model)),
                }
            }
            Kind::Comfy => {
                let fetch = |path: &str| backend_get(agent, base, m, path);
                let Some(queue) = fetch("/queue").and_then(|s| parse_comfy_queue(&s).ok()) else {
                    continue;
                };
                // ponytail: re-reads the whole log buffer (~20 KB) each second while a job runs; fine on LAN.
                let phase = if queue.running > 0 {
                    fetch("/internal/logs/raw").and_then(|s| comfy_phase(&s).ok().flatten())
                } else {
                    None
                };
                let vram = fetch("/system_stats").and_then(|s| parse_vram(&s).ok().flatten());
                st.comfy
                    .insert(m.model.clone(), ComfyView { queue, phase, vram });
            }
            Kind::Vllm => match backend_get(agent, base, m, "/metrics") {
                Some(s) => st.apply_vllm(&m.model, parse_prom(&s), dt),
                None => drop(st.vllm.remove(&m.model)),
            },
            Kind::Other => {}
        }
    }
    Ok(())
}
