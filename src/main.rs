use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use llama_swap_top::poll::{agent, poll};
use llama_swap_top::*;
use ratatui::crossterm::event::{self, Event};

const POLL: Duration = Duration::from_secs(1);

const HELP: &str = "\
Terminal view of one or more llama-swap servers.

Usage: llama-swap-top [URL]...

Without URLs, llama-swap-top reads LLAMA_SWAP_TOP_SERVERS (comma or space separated),
then falls back to http://localhost:8000.

Options:
  -h, --help     Print help
  -V, --version  Print version

Keys: q, Esc or Ctrl-C to quit";

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(flag) = args.iter().find(|a| a.starts_with('-')) {
        match flag.as_str() {
            "-h" | "--help" => println!("{HELP}"),
            "-V" | "--version" => println!("llama-swap-top {}", env!("CARGO_PKG_VERSION")),
            _ => {
                eprintln!("llama-swap-top: unknown option {flag}\n\n{HELP}");
                std::process::exit(2);
            }
        }
        return Ok(());
    }
    let bases = server_list(args, std::env::var("LLAMA_SWAP_TOP_SERVERS").ok());
    let states: Arc<Mutex<Vec<ServerState>>> = Arc::new(Mutex::new(
        bases
            .iter()
            .map(|b| ServerState::new(b.trim_start_matches("http://")))
            .collect(),
    ));

    for (i, base) in bases.into_iter().enumerate() {
        let states = states.clone();
        std::thread::spawn(move || {
            let agent = agent();
            let mut st = states.lock().unwrap()[i].clone();
            let mut last = Instant::now();
            loop {
                let dt = last.elapsed().as_secs_f64();
                last = Instant::now();
                st.error = poll(&agent, &base, &mut st, dt).err();
                states.lock().unwrap()[i] = st.clone();
                std::thread::sleep(POLL.saturating_sub(last.elapsed()));
            }
        });
    }

    let mut term = ratatui::init();
    let res = (|| loop {
        let snap = states.lock().unwrap().clone();
        term.draw(|f| render(f, &snap))?;
        if event::poll(Duration::from_millis(250))?
            && let Event::Key(k) = event::read()?
            && is_quit(&k)
        {
            return Ok(());
        }
    })();
    ratatui::restore();
    res
}
