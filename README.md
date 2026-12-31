# llama-swap-top

[![CI](https://github.com/h0ru5/llama-swap-top/actions/workflows/ci.yml/badge.svg)](https://github.com/h0ru5/llama-swap-top/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/h0ru5/llama-swap-top)](https://github.com/h0ru5/llama-swap-top/releases/latest)
[![License: MIT](https://img.shields.io/github/license/h0ru5/llama-swap-top)](LICENSE)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange)](Cargo.toml)

A terminal view of one or more [llama-swap](https://github.com/mostlygeek/llama-swap) servers. It shows which models are loaded, what is running right now, and what finished recently. It refreshes every second.

```
┌ gpu-box:8000 ──────────────────────────────────────────────────────────────────────────────────────────┐
│Loaded                                                                                                  │
│  glm-flash                          ready                                                              │
│Running requests                                                                                        │
│  glm-flash                   7m31s  #1 gen     in  17522 cache 8633   pp  250 t/s  out  5529 tg  18 t/s │
│  glm-flash                   1m18s  #0 prefill  64%  29440/45828 cache 8633   pp  290 t/s               │
│Recent                                                                                                  │
│  15:47:01 glm-flash                          200  12m45s  in  55983 cache   8633 out  2327  pp   307  tg   4.6 │
│  15:44:14 glm-flash                          499   5m00s  in      0 cache      0 out     0  pp     0  tg   0.0 │
└────────────────────────────────────────────────────────────────────────────────────────────────────────┘
┌ localhost:8000 ────────────────────────────────────────────────────────────────────────────────────────┐
│Loaded                                                                                                  │
│  comfyui                            ready     1 running, 0 queued  VRAM 6.9/25.3 GB free               │
│  d1-cpu                             ready                                                              │
│Running requests                                                                                        │
│  comfyui                          12s  /comfyui/prompt        10.0.0.2              0 KB               │
│  comfyui                         ltx-video-Q4_K_M 512x768 121f 8 steps  step 3/8 38% 3.90s/it eta 00:19 │
│Recent                                                                                                  │
│  16:08:19 d1-cpu                             200    0.3s  in    204  10.0.0.2                          │
│  15:07:33 comfyui                            200     47s  10.0.0.2                                     │
└────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

## What it shows

**Loaded** lists the models llama-swap has running. A ComfyUI instance also shows its queue and the free VRAM on its GPU. A vLLM model shows running and queued requests, generation speed over all running requests (`prefill` while no tokens come out), KV cache use, prefix cache hit rate (since the last poll and since start) and, with speculative decoding, the share of draft tokens accepted.

**Running requests** has one line per request in progress.

- For llama.cpp models the line shows the slot (`#0`, `#1`), how long the request has been running, and where it is. During prefill you see progress and prompt speed (pp). Once tokens come out you see the prompt size, cached tokens, tokens generated and generation speed (tg). A request that has no free slot yet shows `waiting`.
- For ComfyUI you get the running job's model, size, frame count and steps, and the sampler's progress with time per step and ETA. Between sampler runs it shows the last line ComfyUI logged, for example `Requested to load AutoencoderKL`.
- Other models get a plain line with time, path, client and bytes sent.

**Recent** lists finished requests, newest first. A status other than 200 is red. What else a row shows depends on the request type: chat requests show tokens and pp/tg speed, decision requests show input tokens, and image generation shows only the duration.

## Install

Download a binary for Linux, macOS or Windows from the [releases page](https://github.com/h0ru5/llama-swap-top/releases), or build it with Rust 1.88 or newer:

```sh
cargo install --git https://github.com/h0ru5/llama-swap-top
```

Or from a checkout: `cargo install --path .`

## Usage

```sh
llama-swap-top                                            # http://localhost:8000
llama-swap-top http://gpu-box:8000 http://localhost:8000  # several servers, one panel each
```

To skip typing the list each time, set `LLAMA_SWAP_TOP_SERVERS` (comma or space separated):

```sh
export LLAMA_SWAP_TOP_SERVERS="http://gpu-box:8000,http://localhost:8000"
```

Quit with `q`, `Esc` or `Ctrl-C`.

## Where the data comes from

From llama-swap:

- `/running` for loaded models
- `/api/events` for requests in progress. llama-swap-top reads the first snapshot and disconnects.
- `/api/metrics/activity` for recent requests

From each loaded backend:

- llama.cpp `/slots` for prefill progress and token counts. llama-swap-top works out tok/s from the change between two polls.
- Strata `/slots` when started with `--slots-endpoint 1`, same shape as llama.cpp's. Without it Strata requests keep the plain line under Running requests.
- vLLM `/metrics` (Prometheus counters). vLLM has no per-request progress, so its requests keep the plain line under Running requests.
- ComfyUI `/queue` for the running job, `/internal/logs/raw` for step progress, `/system_stats` for VRAM.

llama-swap-top calls the backends through llama-swap's `/upstream/<model>` route, so a backend bound to `127.0.0.1` on a remote host still works. If that fails, it tries the backend directly at the llama-swap host plus the port in the model's `proxy` setting.

llama-swap-top only polls models that `/running` reports as ready, but a model can unload between that check and the backend call. llama-swap then loads it again for the `/upstream` request. With swaps in an exclusive group, this can undo a swap that just happened.

## Limits

- For vLLM rows under Recent to show cache and pp/tg, start vLLM with `--enable-prompt-tokens-details --enable-per-request-metrics`. Without them vLLM sends no cached-token count and no timings, and llama-swap records 0.

- llama-swap and llama.cpp share no request ID. llama-swap-top pairs requests with slots by age, so the oldest request goes with the oldest slot task. A request that ends between two polls can sit on the wrong line for a second.
- ComfyUI only sends step progress over its websocket to the client that submitted the job. llama-swap-top reads the log buffer instead, which works for any sampler that prints a tqdm progress bar.
- The ComfyUI job summary guesses the model, size, frames and steps from common node inputs (`unet_name`, `ckpt_name`, `width`, `height`, `length`, `steps`, `ManualSigmas`). Unusual workflows may show `?` or leave parts out.
- ComfyUI jobs only appear under Recent if llama-swap records them in its activity log.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for the checks, the tests and how to report a bug.

## License

MIT, see [LICENSE](LICENSE).
