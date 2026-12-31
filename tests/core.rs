use llama_swap_top::*;

fn fx(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn running_models_are_classified_by_cmd() {
    let r = parse_running(&fx("running_local.json")).unwrap();
    let names: Vec<_> = r.iter().map(|m| (m.model.as_str(), m.kind)).collect();
    assert_eq!(
        names,
        vec![
            ("comfyui_4060ti", Kind::Comfy),
            ("comfyui_auto", Kind::Comfy),
            ("d1-cpu", Kind::Llama)
        ]
    );
    assert_eq!(r[0].state, "ready");
}

#[test]
fn strata_counts_as_llama() {
    let r = parse_running(
        r#"{"running":[{"model":"nc","state":"ready","cmd":"/x/strata-nemochonk --port 1","proxy":"http://localhost:1"}]}"#,
    )
    .unwrap();
    assert_eq!(r[0].kind, Kind::Llama);
}

#[test]
fn inflight_snapshot_is_read_from_sse_stream() {
    let reqs = parse_inflight_snapshot(&fx("events.txt")).unwrap();
    assert_eq!(reqs.len(), 5);
    assert_eq!(reqs[0].model, "glm-flash");
    assert_eq!(reqs[0].elapsed_ms, 599548);
    assert_eq!(reqs[0].remote_ip, "10.0.0.3");
    assert_eq!(reqs[0].req_path, "/v1/chat/completions");
}

#[test]
fn inflight_snapshot_missing_gives_none() {
    assert!(
        parse_inflight_snapshot(
            "event:message\ndata:{\"type\":\"pauseChanged\",\"data\":\"{}\"}\n\n"
        )
        .is_none()
    );
}

#[test]
fn activity_entries_carry_token_rates() {
    let a = parse_activity(&fx("activity.json")).unwrap();
    assert_eq!(a.len(), 3);
    assert_eq!(a[0].model, "glm-flash");
    assert_eq!(a[0].duration_ms, 69028);
    assert_eq!(a[0].tokens.input_tokens, 8859);
    assert_eq!(a[0].tokens.output_tokens, 120);
    assert_eq!(a[0].tokens.cache_tokens, 8633);
    assert!((a[0].tokens.prompt_per_second - 146.9).abs() < 0.1);
    assert_eq!(a[2].resp_status_code, 499);
    assert!((a[0].tokens.tokens_per_second - 15.7).abs() < 0.1);
}

#[test]
fn slots_parse_progress_and_decoded() {
    let s = parse_slots(&fx("slots.json")).unwrap();
    assert_eq!(s.len(), 2);
    assert!(s[0].is_processing);
    assert_eq!(s[0].id_task, 144285);
    assert_eq!(s[0].n_prompt_tokens, 57313);
    assert_eq!(s[0].n_prompt_tokens_processed, 47350);
    assert_eq!(s[0].n_prompt_tokens_cache, 8633);
    assert_eq!(s[0].n_decoded(), 1328);
}

fn slot(task: i64, processed: u64, decoded: u64) -> Slot {
    Slot {
        id: 0,
        is_processing: true,
        id_task: task,
        n_prompt_tokens: 1000,
        n_prompt_tokens_processed: processed,
        n_prompt_tokens_cache: 0,
        next_token: vec![NextToken { n_decoded: decoded }],
    }
}

#[test]
fn slot_rates_from_two_samples_of_same_task() {
    let (pp, tg) = slot_rates(&slot(1, 100, 0), &slot(1, 600, 0), 2.0);
    assert_eq!(pp, Some(250.0));
    assert_eq!(tg, None); // no decode progress yet
    let (pp, tg) = slot_rates(&slot(1, 1000, 10), &slot(1, 1000, 40), 2.0);
    assert_eq!(pp, None);
    assert_eq!(tg, Some(15.0));
}

#[test]
fn slot_rates_reset_when_task_changes() {
    assert_eq!(
        slot_rates(&slot(1, 100, 5), &slot(2, 600, 50), 1.0),
        (None, None)
    );
}

#[test]
fn durations_are_compact() {
    assert_eq!(fmt_dur(850), "0.8s");
    assert_eq!(fmt_dur(12_400), "12s");
    assert_eq!(fmt_dur(599_548), "9m59s");
    assert_eq!(fmt_dur(3_725_000), "1h02m");
}

#[test]
fn backend_url_uses_server_host_with_proxy_port() {
    assert_eq!(
        backend_url("http://10.0.0.2:8000", "http://localhost:10007"),
        Some("http://10.0.0.2:10007".to_string())
    );
    assert_eq!(
        backend_url("http://localhost:8000", "http://127.0.0.1:10004/"),
        Some("http://localhost:10004".to_string())
    );
    assert_eq!(backend_url("http://a:8000", ""), None);
}

#[test]
fn comfy_queue_counts_running_and_pending() {
    let q = r#"{"queue_running": [[1,"x",{}]], "queue_pending": [[2,"y",{}],[3,"z",{}]]}"#;
    let q = parse_comfy_queue(q).unwrap();
    assert_eq!((q.running, q.pending), (1, 2));
    assert!(q.job.is_none()); // empty graph, nothing to summarize
}

#[test]
fn server_state_keeps_slot_rates_between_polls() {
    let mut st = ServerState::new("x");
    st.apply_slots("m", vec![slot(1, 100, 0)], 1.0);
    assert_eq!(st.slots["m"][0].pp, None);
    st.apply_slots("m", vec![slot(1, 400, 0)], 1.5);
    assert_eq!(st.slots["m"][0].pp, Some(200.0));
    // decode starts: pp stops moving, tg appears; last pp is kept for display
    st.apply_slots("m", vec![slot(1, 400, 30)], 2.0);
    assert_eq!(st.slots["m"][0].tg, Some(15.0));
    assert_eq!(st.slots["m"][0].pp, Some(200.0));
    // new task: rates reset
    st.apply_slots("m", vec![slot(2, 50, 0)], 1.0);
    assert_eq!((st.slots["m"][0].pp, st.slots["m"][0].tg), (None, None));
}

fn screen(st: &[ServerState], w: u16, h: u16) -> String {
    use ratatui::{Terminal, backend::TestBackend};
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| render(f, st)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

#[test]
fn render_shows_loaded_running_slots_and_recent() {
    let mut st = ServerState::new("10.0.0.2:8000");
    st.running = parse_running(&fx("running_local.json")).unwrap();
    st.inflight = parse_inflight_snapshot(&fx("events.txt")).unwrap();
    st.activity = parse_activity(&fx("activity.json")).unwrap();
    st.comfy.insert(
        "comfyui_auto".into(),
        ComfyView {
            queue: ComfyQueue {
                running: 1,
                pending: 2,
                job: None,
            },
            ..Default::default()
        },
    );
    st.apply_slots("glm-flash", vec![slot(1, 100, 0)], 1.0);
    st.apply_slots("glm-flash", vec![slot(1, 600, 0)], 2.0);
    let s = screen(&[st, ServerState::new("localhost:8000")], 140, 40);
    for want in [
        "10.0.0.2:8000",
        "localhost:8000",
        "d1-cpu",
        "comfyui_auto",
        "1 running, 2 queued",
        "9m59s",    // inflight elapsed
        "10.0.0.3", // inflight source
        "60%",      // slot prefill progress 600/1000
        "250 t/s",  // live pp
        "1m09s",    // recent duration
        "147",      // recent pp t/s
        "499",      // status code of timed-out request
    ] {
        assert!(s.contains(want), "missing {want:?} in:\n{s}");
    }
}

#[test]
fn render_shows_fetch_error() {
    let mut st = ServerState::new("x:8000");
    st.error = Some("connection refused".into());
    assert!(screen(&[st], 80, 10).contains("connection refused"));
}

#[test]
fn decoding_slot_shows_generation_not_prefill() {
    let mut st = ServerState::new("x");
    st.apply_slots("m", vec![slot(1, 940, 658)], 1.0);
    let s = screen(&[st], 160, 10);
    assert!(line_with(&s, "#0").contains("gen"), "{s}");
    assert!(!s.contains("prefill"), "{s}");
}

#[test]
fn comfy_queue_summarizes_running_job() {
    let q = parse_comfy_queue(&fx("comfy_queue.json")).unwrap();
    let job = q.job.unwrap();
    assert_eq!(job.model, "ltx-video-Q4_K_M");
    assert_eq!((job.width, job.height), (512, 768));
    assert_eq!(job.frames, Some(121));
    assert_eq!(job.steps, Some(8)); // ManualSigmas: 9 sigmas = 8 steps
    assert_eq!(job.summary(), "ltx-video-Q4_K_M 512x768 121f 8 steps");
}

#[test]
fn comfy_job_steps_come_from_sampler_input() {
    let q = r#"{"queue_running":[[1,"id",{
        "1":{"class_type":"CheckpointLoaderSimple","inputs":{"ckpt_name":"sdxl/juggernaut.safetensors"}},
        "2":{"class_type":"EmptyLatentImage","inputs":{"width":1024,"height":1024,"batch_size":1}},
        "3":{"class_type":"KSampler","inputs":{"steps":30,"model":["1",0]}}}]],"queue_pending":[]}"#;
    let job = parse_comfy_queue(q).unwrap().job.unwrap();
    assert_eq!(job.summary(), "juggernaut 1024x1024 30 steps");
}

fn logs(msgs: &[&str]) -> String {
    let e: Vec<_> = msgs
        .iter()
        .map(|m| serde_json::json!({"t": "2026-11-18T15:07:00", "m": m}))
        .collect();
    serde_json::json!({ "entries": e, "size": {} }).to_string()
}

#[test]
fn comfy_phase_reads_tqdm_progress() {
    let l = logs(&[
        "\x1b[32m[INFO]\x1b[0m got prompt\n",
        "\r 38%|███▊      | 3/8 [00:12<00:19,  3.90s/it]",
    ]);
    assert_eq!(
        comfy_phase(&l).unwrap().as_deref(),
        Some("step 3/8 38% 3.90s/it eta 00:19")
    );
}

#[test]
fn comfy_phase_falls_back_to_last_log_message() {
    assert_eq!(
        comfy_phase(&fx("comfy_logs.json")).unwrap().as_deref(),
        Some("Prompt executed in 47.28 seconds")
    );
    let l = logs(&[
        "\r100%|██████████| 8/8 [00:31<00:00,  3.86s/it]",
        "\n",
        "\x1b[32m[INFO]\x1b[0m Requested to load AutoencoderKL\n",
    ]);
    assert_eq!(
        comfy_phase(&l).unwrap().as_deref(),
        Some("Requested to load AutoencoderKL")
    );
    assert_eq!(comfy_phase(&logs(&[])).unwrap(), None);
}

#[test]
fn comfy_vram_from_system_stats() {
    assert_eq!(
        parse_vram(&fx("comfy_stats.json")).unwrap(),
        Some((6902518228, 25282543616))
    );
}

fn line_with<'a>(s: &'a str, needle: &str) -> &'a str {
    s.lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle:?} in:\n{s}"))
}

#[test]
fn recent_rows_depend_on_task() {
    let mut st = ServerState::new("localhost:8000");
    st.activity = parse_activity(&fx("activity_local.json")).unwrap();
    let s = screen(&[st], 160, 40);
    let decision = line_with(&s, "d1-cpu");
    assert!(decision.contains(" in "), "{decision}");
    assert!(!decision.contains(" tg "), "{decision}");
    assert!(!decision.contains("cache"), "{decision}");
    let image = line_with(&s, "comfyui_auto");
    assert!(image.contains("47s"), "{image}");
    assert!(!image.contains(" in "), "{image}");
}

#[test]
fn render_shows_comfy_job_progress_and_vram() {
    let mut st = ServerState::new("localhost:8000");
    st.running = parse_running(&fx("running_local.json")).unwrap();
    st.comfy.insert(
        "comfyui_auto".into(),
        ComfyView {
            queue: parse_comfy_queue(&fx("comfy_queue.json")).unwrap(),
            phase: Some("step 3/8 38% 3.90s/it eta 00:19".into()),
            vram: Some((6918050260, 25282543616)),
        },
    );
    let s = screen(&[st], 160, 30);
    assert!(
        line_with(&s, "comfyui_auto").contains("VRAM 6.9/25.3 GB free"),
        "{s}"
    );
    let job = line_with(&s, "512x768");
    assert!(
        job.contains("ltx-video-Q4_K_M") && job.contains("step 3/8 38%"),
        "{job}"
    );
}

fn req(model: &str, elapsed_ms: u64, ip: &str) -> Inflight {
    Inflight {
        id: "1".into(),
        model: model.into(),
        req_path: "/v1/chat/completions".into(),
        remote_ip: ip.into(),
        resp_bytes: 1_057_000,
        elapsed_ms,
    }
}

#[test]
fn llama_requests_merge_with_slots_oldest_first() {
    let mut st = ServerState::new("x");
    st.inflight = vec![
        req("m", 1_700, "10.0.0.2"),
        req("m", 253_000, "10.0.0.1"),
        req("m", 500, "10.0.0.3"),
    ];
    let mut decoding = slot(5, 900, 2920);
    decoding.id = 1;
    st.apply_slots("m", vec![slot(9, 600, 0), decoding], 1.0);
    let s = screen(&[st], 160, 20);
    assert!(!s.contains(" KB"), "byte rows should be merged away:\n{s}");
    // oldest request (4m13s) owns the oldest task (5), which is decoding
    let old = line_with(&s, "4m13s");
    assert!(
        old.contains("10.0.0.1") && old.contains("out  2920"),
        "{old}"
    );
    assert!(!old.contains("prefill"), "{old}");
    let new = line_with(&s, "1.7s");
    assert!(
        new.contains("10.0.0.2") && new.contains("prefill  60%"),
        "{new}"
    );
    // no slot left for the third request
    assert!(line_with(&s, "0.5s").contains("waiting"), "{s}");
}

#[test]
fn quit_keys_are_q_esc_and_ctrl_c() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let k = |c, m| is_quit(&KeyEvent::new(c, m));
    assert!(k(KeyCode::Char('q'), KeyModifiers::NONE));
    assert!(k(KeyCode::Esc, KeyModifiers::NONE));
    assert!(k(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!k(KeyCode::Char('c'), KeyModifiers::NONE));
}

#[test]
fn servers_come_from_args_then_env_then_localhost() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(
        server_list(s(&["http://a:8000"]), Some("http://b:8000".into())),
        s(&["http://a:8000"])
    );
    assert_eq!(
        server_list(s(&["http://a:8000/"]), None),
        s(&["http://a:8000"])
    );
    assert_eq!(
        server_list(vec![], Some("http://b:8000, http://c:8000".into())),
        s(&["http://b:8000", "http://c:8000"])
    );
    assert_eq!(
        server_list(vec![], Some(" ".into())),
        s(&["http://localhost:8000"])
    );
    assert_eq!(server_list(vec![], None), s(&["http://localhost:8000"]));
}

#[test]
fn vllm_metrics_give_live_rates_and_cache_hits() {
    let m = parse_prom(&fx("vllm_metrics.txt"));
    assert_eq!(m["vllm:generation_tokens_total"], 9508.0);
    // per-position counters must not leak into the plain total
    assert_eq!(m["vllm:spec_decode_num_accepted_tokens_total"], 5032.0);

    let mut st = ServerState::new("ai-box:8000");
    st.running = parse_running(
        r#"{"running":[{"model":"nemochonk","state":"ready","cmd":"/x/.venv/bin/vllm serve /m","proxy":"http://localhost:10008"}]}"#,
    )
    .unwrap();
    assert_eq!(st.running[0].kind, Kind::Vllm);
    st.apply_vllm("nemochonk", m.clone(), 1.0);
    let mut next = m;
    next.insert("vllm:num_requests_running".into(), 1.0);
    *next.get_mut("vllm:generation_tokens_total").unwrap() += 60.0;
    *next.get_mut("vllm:prefix_cache_queries_total").unwrap() += 1000.0;
    *next.get_mut("vllm:prefix_cache_hits_total").unwrap() += 750.0;
    st.apply_vllm("nemochonk", next, 2.0);
    let v = &st.vllm["nemochonk"];
    assert_eq!(v.tg, Some(30.0));
    assert_eq!(v.hit_now, Some(0.75));

    let s = screen(&[st], 160, 10);
    for want in [
        "1 running, 0 queued",
        "tg  30 t/s",
        "cache hit 75% now, 62% total",
        "draft acc 37%",
    ] {
        assert!(s.contains(want), "missing {want:?} in:\n{s}");
    }
}
