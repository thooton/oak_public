// Benchmark hooks, all off unless their environment variable is set:
//
// - `OAK_API_BASE`: where API requests go instead of https://api.anthropic.com
//   (a recording proxy, for instance: `http://127.0.0.1:5701`).
// - `OAK_BENCH_LOG`: a file that gets one JSON line per timeline event
//   (requests, tools, saves, summaries, turns), timed in Unix milliseconds.
// - `OAK_SHARED_CLIENT=0`: a new HTTP client (so a new connection and TLS
//   handshake) for every request, for comparing that with the client OAK
//   keeps alive.

pub use oak_sys::bench::api_base;
