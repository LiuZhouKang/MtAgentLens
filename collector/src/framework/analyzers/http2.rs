// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Passive HTTP/2 + gRPC shadow parsing over captured TLS plaintext (ADR-0024).
//!
//! # Why a shadow connection
//!
//! `h2` has no public frame parser, but it is decoupled from TCP/TLS through
//! `AsyncRead + AsyncWrite`. Captured plaintext is therefore pushed into a
//! private in-memory pipe and driven through `h2::server::handshake` (for the
//! client→server bytes) or `h2::client::handshake` (for the server→client
//! bytes). Everything the shadow connection writes (SETTINGS ACK, WINDOW_UPDATE,
//! PING ACK, the dummy request HEADERS used to give the client role a stream to
//! attach responses to) is discarded: the real connection is never touched.
//!
//! The two directions are driven synchronously inside [`Http2State::push_event`]
//! with a no-op waker. That keeps parsing deterministic (facts for a feed are
//! complete before the next event is handled) and avoids spawning tasks that
//! outlive the analyzer.
//!
//! # What is parsed and what is not
//!
//! Parsed facts: request/response headers (`:method`, `:path`, `:authority`,
//! `:status`, `content-type`), DATA byte counts and bodies (bounded), trailers,
//! RST_STREAM, SSE payloads (handed to the existing `SSEProcessor` as
//! synthetic single-stream `ssl` events) and gRPC length-prefixed messages
//! (metadata only: message count/lengths, `grpc-status`/`grpc-message`).
//!
//! Explicitly **not** parsed: HTTP/3 over QUIC (unsupported), TLS records
//! (this stage only ever sees plaintext), and protocol *violations* — the
//! shadow endpoint does not see the real peer's SETTINGS, so h2 is used only to
//! extract facts (ADR-0024 §2).
//!
//! # Resource bounds
//!
//! Every per-connection structure is bounded by [`Http2Limits`]: connection
//! count, tracked streams, header-list size, frame size, DATA retained per
//! stream/connection, pipe backlog and shadow outbound backlog. Overflow emits
//! an `http2` diagnostic/drop counter event instead of growing without bound.
//!
//! The response-side shadow keeps one dummy local stream per observed request
//! id so that real response HEADERS frames land on an open local stream. That
//! is a *lifetime* quantity on a long-lived connection, so the open-stream map
//! is bounded separately (`max_open_shadow_streams`, oldest-first eviction with
//! a `shadow_stream_evicted` diagnostic) and the lifetime pre-open count has its
//! own hard bound (`max_preopened_streams`, `stream_preopen_cumulative_limit`
//! diagnostic). Peer RST_STREAM releases the corresponding dummy slot
//! immediately, and completed response streams release theirs when the body
//! ends; a sequential long connection therefore keeps pairing far past 100
//! streams without leaking the peer's concurrent-stream budget.
//!
//! Current lifetime bound: 8192 request streams per connection. Past that,
//! response facts for later ids stop being projected while raw bytes stay
//! intact and the limit is diagnosed — never a silent stall.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bytes::Bytes;
use futures::stream::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::event::HTTPEvent;
use super::{Analyzer, AnalyzerError};
use crate::framework::core::Event;
use crate::framework::normalize::payload_bytes;
use crate::framework::runners::EventStream;

/// HTTP/2 connection preface (RFC 9113 §3.4). Client→server only.
pub(crate) const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// `SETTINGS` frame type; the first frame of a server→client stream.
const FRAME_TYPE_SETTINGS: u8 = 0x4;
/// Anything larger than this at the start of a capture is not accepted as a
/// frame for classification purposes (frames over the spec limit are rejected
/// by h2 later, with a diagnostic).
const MAX_CLASSIFY_FRAME_BYTES: usize = 1 << 20;
/// Guards the synchronous pump against a pathological peer that never lets the
/// connection reach a quiescent state.
const MAX_PUMP_ITERATIONS: usize = 10_000;
/// Lengths kept per gRPC side for the event projection. The message *count* is
/// always kept; the list is bounded so a long stream cannot inflate one event.
const MAX_GRPC_LENGTHS: usize = 64;

/// True when the plaintext begins like HTTP/2: the connection preface (or a
/// prefix of it) or an h2 frame header.
///
/// Used both for connection classification in this module and by
/// [`super::http_parser::HTTPParser::is_http_data`] to make sure H2 bytes are
/// never interpreted as HTTP/1.x lines.
pub fn looks_like_http2_start(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if H2_PREFACE.starts_with(bytes) || bytes.starts_with(H2_PREFACE) {
        return true;
    }
    looks_like_h2_frame(bytes)
}

/// Conservative frame-header check: only well-known frame types with the
/// stream-id constraint RFC 9113 mandates. Unknown extension frame types are
/// deliberately not accepted here so that arbitrary binary/text captures are
/// not silently claimed as HTTP/2.
fn looks_like_h2_frame(bytes: &[u8]) -> bool {
    if bytes.len() < 9 {
        return false;
    }
    let length = ((bytes[0] as usize) << 16) | ((bytes[1] as usize) << 8) | bytes[2] as usize;
    if length > MAX_CLASSIFY_FRAME_BYTES {
        return false;
    }
    let frame_type = bytes[3];
    let stream_id = u32::from_be_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]) & 0x7fff_ffff;
    match frame_type {
        0x0 | 0x1 | 0x2 | 0x3 | 0x5 | 0x9 => stream_id != 0,
        FRAME_TYPE_SETTINGS | 0x6 | 0x7 => stream_id == 0,
        0x8 => true,
        _ => false,
    }
}

/// Direction of one captured plaintext chunk, inferred from the uprobe
/// function name (`SSL_write` is client→server for a traced client process).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Direction {
    ClientToServer,
    ServerToClient,
}

impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Self::ClientToServer => "client_to_server",
            Self::ServerToClient => "server_to_client",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::ClientToServer => "write",
            Self::ServerToClient => "read",
        }
    }
}

/// Bounded configuration for the shadow parser.
#[derive(Clone, Debug)]
pub struct Http2Limits {
    /// Maximum number of connections kept in the state map.
    pub max_connections: usize,
    /// Maximum streams *tracked simultaneously* per connection (projection
    /// state). Completed streams are removed, so this is a concurrency bound,
    /// not a lifetime bound.
    pub max_streams_per_connection: usize,
    /// Maximum pending dummy local streams the client role keeps open at once.
    /// The map is bounded; overflow evicts the oldest stream id with an
    /// `shadow_stream_evicted` diagnostic instead of growing or stalling.
    pub max_open_shadow_streams: usize,
    /// Maximum cumulative dummy local streams the client role will open on one
    /// connection. h2 client stream ids are sequential, so this is the hard
    /// lifetime bound for pairing responses on a single very long connection.
    pub max_preopened_streams: usize,
    /// Maximum completed request streams whose `SendResponse` handle is kept so
    /// a *later* peer RST_STREAM is still observed. A long-lived connection can
    /// finish thousands of request bodies without the peer resetting them, so
    /// this observer map is bounded and oldest-first eviction is counted in the
    /// connection summary (`reset_observer_evicted` diagnostic when non-zero).
    pub max_reset_observers: usize,
    /// `SETTINGS_MAX_HEADER_LIST_SIZE` advertised by the shadow endpoint.
    pub max_header_list_size: u32,
    /// Largest frame the shadow endpoint accepts from the captured stream.
    pub max_frame_size: u32,
    /// Shadow receive windows. Generous so a real peer that advertised a large
    /// window is never flow-control-killed before we can release capacity.
    pub initial_stream_window: u32,
    pub initial_connection_window: u32,
    /// HPACK dynamic table size of the shadow endpoint.
    pub header_table_size: u32,
    /// Bytes of DATA retained per stream for the body/SSE/gRPC projection.
    pub max_data_retain_per_stream: usize,
    /// Bytes of DATA retained across one connection.
    pub max_data_retain_per_connection: usize,
    /// Bytes of request body retained for MCP-over-HTTP request inspection.
    pub max_request_body_bytes: usize,
    /// Bytes of response body retained for the HTTP event projection.
    pub max_response_body_bytes: usize,
    /// Largest gRPC Length-Prefixed-Message accepted (metadata only: larger
    /// messages are counted then dropped).
    pub max_grpc_message_bytes: usize,
    /// Inbound plaintext backlog allowed before the connection is dropped.
    pub max_pipe_inbound_bytes: usize,
    /// Shadow outbound bytes buffered before they are discarded.
    pub max_pipe_outbound_bytes: usize,
    /// Events held while the transport is still unclassified.
    pub max_pending_classification_bytes: usize,
}

impl Default for Http2Limits {
    fn default() -> Self {
        Self {
            max_connections: 64,
            max_streams_per_connection: 100,
            max_open_shadow_streams: 128,
            max_preopened_streams: 8192,
            max_reset_observers: 512,
            max_header_list_size: 64 * 1024,
            max_frame_size: 1 << 20,
            initial_stream_window: 4 << 20,
            initial_connection_window: 16 << 20,
            header_table_size: 8 * 1024,
            max_data_retain_per_stream: 2 << 20,
            max_data_retain_per_connection: 8 << 20,
            max_request_body_bytes: 256 * 1024,
            max_response_body_bytes: 2 << 20,
            max_grpc_message_bytes: 4 << 20,
            max_pipe_inbound_bytes: 16 << 20,
            max_pipe_outbound_bytes: 1 << 20,
            max_pending_classification_bytes: 64 * 1024,
        }
    }
}

// ---------------------------------------------------------------------------
// In-memory pipe
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct PipeState {
    inbound: VecDeque<u8>,
    outbound: Vec<u8>,
    closed: bool,
    outbound_dropped: u64,
}

/// One end of a private pipe. `h2` sees the `AsyncRead + AsyncWrite` view; the
/// analyzer feeds captured plaintext into `inbound` and throws `outbound` away.
#[derive(Clone, Debug)]
struct ShadowIo {
    state: Arc<Mutex<PipeState>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ShadowIo {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(PipeState {
                inbound: VecDeque::new(),
                outbound: Vec::new(),
                closed: false,
                outbound_dropped: 0,
            })),
        }
    }

    /// Queue captured plaintext for h2. `Err` means the backlog cap was hit and
    /// the caller must drop the shadow connection (with a diagnostic).
    fn feed(&self, bytes: &[u8], max_inbound: usize) -> Result<(), &'static str> {
        let mut state = lock(&self.state);
        if state.closed {
            return Err("shadow connection already closed");
        }
        if state.inbound.len().saturating_add(bytes.len()) > max_inbound {
            return Err("shadow inbound backlog exceeded");
        }
        state.inbound.extend(bytes);
        Ok(())
    }

    fn pending_inbound(&self) -> usize {
        lock(&self.state).inbound.len()
    }

    /// Discard everything h2 wrote. Returns the number of bytes discarded.
    fn drain_outbound(&self, max_outbound: usize) -> u64 {
        let mut state = lock(&self.state);
        let dropped = state.outbound.len() as u64;
        state.outbound.clear();
        if dropped > max_outbound as u64 {
            state.outbound_dropped = state.outbound_dropped.saturating_add(dropped);
        }
        dropped
    }

    fn close_input(&self) {
        lock(&self.state).closed = true;
    }

    fn outbound_dropped(&self) -> u64 {
        lock(&self.state).outbound_dropped
    }
}

impl AsyncRead for ShadowIo {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = lock(&self.state);
        if state.inbound.is_empty() {
            if state.closed {
                return Poll::Ready(Ok(()));
            }
            return Poll::Pending;
        }
        let take = state.inbound.len().min(buf.remaining());
        state.inbound.make_contiguous();
        let (head, _) = state.inbound.as_slices();
        buf.put_slice(&head[..take]);
        state.inbound.drain(..take);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for ShadowIo {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut state = lock(&self.state);
        // Bound the shadow outbound buffer: it is always discarded, so there is
        // no reason to keep more than one pump window of it.
        if state.outbound.len().saturating_add(buf.len()) > 1 << 20 {
            state.outbound.clear();
            state.outbound_dropped = state.outbound_dropped.saturating_add(buf.len() as u64);
        } else {
            state.outbound.extend_from_slice(buf);
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

// ---------------------------------------------------------------------------
// Facts emitted by the shadow connections
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Fact {
    direction: Direction,
    stream_id: u32,
    body: FactBody,
}

#[derive(Clone, Debug)]
enum FactBody {
    RequestHeaders {
        method: String,
        path: String,
        scheme: Option<String>,
        authority: Option<String>,
        headers: Vec<(String, String)>,
    },
    ResponseHeaders {
        status: u16,
        headers: Vec<(String, String)>,
    },
    Data {
        bytes: Vec<u8>,
        len: usize,
        retained: bool,
    },
    Trailers {
        headers: Vec<(String, String)>,
    },
    StreamEnd,
    StreamReset {
        code: Option<u32>,
    },
    StreamError {
        detail: String,
    },
    Limit {
        code: &'static str,
        detail: String,
    },
    ConnectionError {
        detail: String,
    },
}

fn header_pairs(headers: &http::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).trim().to_string(),
            )
        })
        .collect()
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(field, _)| field.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

// ---------------------------------------------------------------------------
// Server role: client -> server plaintext
// ---------------------------------------------------------------------------

type BoxServerHandshake = Pin<
    Box<dyn Future<Output = Result<h2::server::Connection<ShadowIo, Bytes>, h2::Error>> + Send>,
>;

struct ServerStreamState {
    respond: h2::server::SendResponse<Bytes>,
    body: h2::RecvStream,
    retained: usize,
}

struct ServerShadow {
    io: ShadowIo,
    limits: Http2Limits,
    handshake: Option<BoxServerHandshake>,
    conn: Option<h2::server::Connection<ShadowIo, Bytes>>,
    streams: HashMap<u32, ServerStreamState>,
    /// Completed request streams kept only so a later peer RST_STREAM can be
    /// observed (the shadow server never responds, so the stream stays open on
    /// our side until the peer closes it).
    pending_resets: HashMap<u32, h2::server::SendResponse<Bytes>>,
    pending_reset_order: VecDeque<u32>,
    reset_observers_evicted: u64,
    failed: bool,
    closing: bool,
}

impl ServerShadow {
    fn new(io: ShadowIo, limits: &Http2Limits) -> Self {
        // Completed request streams stay half-open on our side on purpose: the
        // shadow server never sends a response, so it keeps the response handle
        // to observe a peer RST_STREAM that can arrive much later (real G1: RST
        // ~300 ms after the request body ended). Those handles count against the
        // shadow endpoint's own concurrent-stream limit, so advertise enough
        // capacity for active + RST-observing streams. This SETTINGS value is
        // only ever written to the discarded pipe; the real peer never sees it.
        let shadow_concurrency = limits
            .max_streams_per_connection
            .saturating_add(limits.max_reset_observers) as u32;
        let mut builder = h2::server::Builder::new();
        builder
            .max_frame_size(limits.max_frame_size)
            .max_header_list_size(limits.max_header_list_size)
            .initial_window_size(limits.initial_stream_window)
            .initial_connection_window_size(limits.initial_connection_window)
            .max_concurrent_streams(shadow_concurrency)
            .header_table_size(limits.header_table_size);
        let handshake = builder.handshake(io.clone());
        Self {
            io,
            limits: limits.clone(),
            handshake: Some(Box::pin(handshake)),
            conn: None,
            streams: HashMap::new(),
            pending_resets: HashMap::new(),
            pending_reset_order: VecDeque::new(),
            reset_observers_evicted: 0,
            failed: false,
            closing: false,
        }
    }

    /// Keep the response handle of a completed request stream so a peer
    /// RST_STREAM arriving later is still observed. Bounded, oldest-first.
    fn remember_reset_observer(
        &mut self,
        stream_id: u32,
        respond: h2::server::SendResponse<Bytes>,
    ) {
        if self.pending_resets.len() >= self.limits.max_reset_observers
            && let Some(oldest) = self.pending_reset_order.pop_front()
        {
            self.pending_resets.remove(&oldest);
            self.reset_observers_evicted = self.reset_observers_evicted.saturating_add(1);
        }
        self.pending_resets.insert(stream_id, respond);
        self.pending_reset_order.push_back(stream_id);
    }

    fn feed(&mut self, bytes: &[u8], facts: &mut Vec<Fact>) {
        if self.failed {
            return;
        }
        if let Err(detail) = self.io.feed(bytes, self.limits.max_pipe_inbound_bytes) {
            self.failed = true;
            facts.push(Fact {
                direction: Direction::ClientToServer,
                stream_id: 0,
                body: FactBody::Limit {
                    code: "pipe_backlog",
                    detail: detail.to_string(),
                },
            });
            return;
        }
        self.pump(facts);
    }

    fn pump(&mut self, facts: &mut Vec<Fact>) {
        if self.failed {
            return;
        }
        let waker = futures::task::noop_waker();
        let mut cx = Context::from_waker(&waker);
        let mut iterations = 0;
        loop {
            iterations += 1;
            if iterations > MAX_PUMP_ITERATIONS {
                self.failed = true;
                facts.push(limit_fact(
                    Direction::ClientToServer,
                    0,
                    "pump_iterations",
                    "HTTP/2 request shadow did not become quiescent",
                ));
                return;
            }
            let mut progress = false;

            if let Some(handshake) = self.handshake.as_mut() {
                match handshake.as_mut().poll(&mut cx) {
                    Poll::Ready(Ok(conn)) => {
                        self.handshake = None;
                        self.conn = Some(conn);
                        progress = true;
                    }
                    Poll::Ready(Err(error)) => {
                        self.handshake = None;
                        self.failed = true;
                        facts.push(Fact {
                            direction: Direction::ClientToServer,
                            stream_id: 0,
                            body: FactBody::ConnectionError {
                                detail: format!("h2 server handshake failed: {error}"),
                            },
                        });
                        return;
                    }
                    Poll::Pending => {}
                }
            }

            self.io.drain_outbound(self.limits.max_pipe_outbound_bytes);

            if let Some(conn) = self.conn.as_mut() {
                loop {
                    match conn.poll_accept(&mut cx) {
                        Poll::Ready(Some(Ok((request, respond)))) => {
                            let stream_id = respond.stream_id().as_u32();
                            let (parts, body) = request.into_parts();
                            let method = parts.method.as_str().to_string();
                            let path = parts
                                .uri
                                .path_and_query()
                                .map(|value| value.as_str().to_string())
                                .unwrap_or_else(|| "/".to_string());
                            let scheme = parts.uri.scheme_str().map(str::to_string);
                            let authority = parts
                                .uri
                                .authority()
                                .map(|value| value.as_str().to_string());
                            let headers = header_pairs(&parts.headers);
                            facts.push(Fact {
                                direction: Direction::ClientToServer,
                                stream_id,
                                body: FactBody::RequestHeaders {
                                    method,
                                    path,
                                    scheme,
                                    authority,
                                    headers,
                                },
                            });
                            self.streams.insert(
                                stream_id,
                                ServerStreamState {
                                    respond,
                                    body,
                                    retained: 0,
                                },
                            );
                            progress = true;
                        }
                        Poll::Ready(Some(Err(error))) => {
                            self.failed = true;
                            self.conn = None;
                            facts.push(Fact {
                                direction: Direction::ClientToServer,
                                stream_id: 0,
                                body: FactBody::ConnectionError {
                                    detail: format!("h2 request shadow connection error: {error}"),
                                },
                            });
                            return;
                        }
                        Poll::Ready(None) => {
                            self.conn = None;
                            break;
                        }
                        Poll::Pending => break,
                    }
                }
            }

            self.io.drain_outbound(self.limits.max_pipe_outbound_bytes);

            let mut finished: Vec<(u32, Option<FactBody>)> = Vec::new();
            for (stream_id, stream) in self.streams.iter_mut() {
                match stream.respond.poll_reset(&mut cx) {
                    Poll::Ready(Ok(reason)) => {
                        finished.push((
                            *stream_id,
                            Some(FactBody::StreamReset {
                                code: Some(u32::from(reason)),
                            }),
                        ));
                        progress = true;
                        continue;
                    }
                    Poll::Ready(Err(_)) => {
                        finished.push((*stream_id, Some(FactBody::StreamEnd)));
                        progress = true;
                        continue;
                    }
                    Poll::Pending => {}
                }
                loop {
                    match stream.body.poll_data(&mut cx) {
                        Poll::Ready(Some(Ok(chunk))) => {
                            let len = chunk.len();
                            let retain = stream.retained < self.limits.max_data_retain_per_stream;
                            if retain {
                                stream.retained += len;
                            }
                            let _ =
                                stream
                                    .body
                                    .flow_control()
                                    .release_capacity(len)
                                    .map_err(|error| {
                                        log::debug!("http2: release_capacity failed: {error}");
                                    });
                            facts.push(Fact {
                                direction: Direction::ClientToServer,
                                stream_id: *stream_id,
                                body: FactBody::Data {
                                    bytes: if retain { chunk.to_vec() } else { Vec::new() },
                                    len,
                                    retained: retain,
                                },
                            });
                            progress = true;
                        }
                        Poll::Ready(Some(Err(error))) => {
                            finished.push((
                                *stream_id,
                                Some(FactBody::StreamError {
                                    detail: format!("h2 request stream error: {error}"),
                                }),
                            ));
                            progress = true;
                            break;
                        }
                        Poll::Ready(None) => {
                            let mut trailers = Vec::new();
                            if let Poll::Ready(Ok(Some(headers))) =
                                stream.body.poll_trailers(&mut cx)
                            {
                                trailers = header_pairs(&headers);
                            }
                            if !trailers.is_empty() {
                                facts.push(Fact {
                                    direction: Direction::ClientToServer,
                                    stream_id: *stream_id,
                                    body: FactBody::Trailers { headers: trailers },
                                });
                            }
                            finished.push((*stream_id, Some(FactBody::StreamEnd)));
                            progress = true;
                            break;
                        }
                        Poll::Pending => break,
                    }
                }
            }
            for (stream_id, reason) in finished {
                let completed = matches!(&reason, Some(FactBody::StreamEnd));
                if completed && let Some(stream) = self.streams.remove(&stream_id) {
                    // A GET/POST request body can end long before the peer
                    // eventually resets the stream (real captures show the RST
                    // hundreds of ms later). Keep the response handle so the
                    // reset is still observed, bounded to keep memory flat.
                    self.remember_reset_observer(stream_id, stream.respond);
                } else {
                    self.streams.remove(&stream_id);
                }
                if let Some(body) = reason {
                    facts.push(Fact {
                        direction: Direction::ClientToServer,
                        stream_id,
                        body,
                    });
                }
            }

            // Observe peer RST_STREAM on completed request streams.
            let mut reset_streams: Vec<u32> = Vec::new();
            for (stream_id, respond) in self.pending_resets.iter_mut() {
                match respond.poll_reset(&mut cx) {
                    Poll::Ready(Ok(reason)) => {
                        facts.push(Fact {
                            direction: Direction::ClientToServer,
                            stream_id: *stream_id,
                            body: FactBody::StreamReset {
                                code: Some(u32::from(reason)),
                            },
                        });
                        reset_streams.push(*stream_id);
                        progress = true;
                    }
                    Poll::Ready(Err(_)) => {
                        reset_streams.push(*stream_id);
                        progress = true;
                    }
                    Poll::Pending => {}
                }
            }
            for stream_id in reset_streams {
                self.pending_resets.remove(&stream_id);
                self.pending_reset_order.retain(|id| *id != stream_id);
            }

            self.io.drain_outbound(self.limits.max_pipe_outbound_bytes);

            if !progress {
                return;
            }
        }
    }

    fn close(&mut self, facts: &mut Vec<Fact>) {
        if !self.failed {
            self.closing = true;
            self.io.close_input();
            self.pump(facts);
        }
        if self.reset_observers_evicted > 0 {
            facts.push(limit_fact(
                Direction::ClientToServer,
                0,
                "reset_observer_evicted",
                &format!(
                    "{} completed request stream(s) dropped from RST observation (bound {})",
                    self.reset_observers_evicted, self.limits.max_reset_observers
                ),
            ));
        }
        let dropped = self.io.outbound_dropped();
        if dropped > 0 {
            facts.push(limit_fact(
                Direction::ClientToServer,
                0,
                "shadow_outbound_discarded",
                &format!("{dropped} outbound shadow bytes discarded"),
            ));
        }
    }
}

fn limit_fact(direction: Direction, stream_id: u32, code: &'static str, detail: &str) -> Fact {
    Fact {
        direction,
        stream_id,
        body: FactBody::Limit {
            code,
            detail: detail.to_string(),
        },
    }
}

// ---------------------------------------------------------------------------
// Client role: server -> client plaintext
// ---------------------------------------------------------------------------

type BoxClientHandshake = Pin<
    Box<
        dyn Future<
                Output = Result<
                    (
                        h2::client::SendRequest<Bytes>,
                        h2::client::Connection<ShadowIo, Bytes>,
                    ),
                    h2::Error,
                >,
            > + Send,
    >,
>;

struct ClientStreamState {
    future: Option<Pin<Box<h2::client::ResponseFuture>>>,
    body: Option<h2::RecvStream>,
    /// Dummy request handle for this local stream. Keeping it lets a peer
    /// RST_STREAM / map eviction release the stream slot immediately instead of
    /// leaking one unit of the server's concurrent-stream budget.
    send_stream: Option<h2::SendStream<Bytes>>,
    retained: usize,
}

struct ClientShadow {
    io: ShadowIo,
    limits: Http2Limits,
    handshake: Option<BoxClientHandshake>,
    conn: Option<h2::client::Connection<ShadowIo, Bytes>>,
    send_request: Option<h2::client::SendRequest<Bytes>>,
    /// Number of odd stream ids the client role must have opened so that a real
    /// response HEADERS frame lands on an existing local stream.
    target_streams: usize,
    opened: usize,
    streams: HashMap<u32, ClientStreamState>,
    /// Request streams the peer already reset before their dummy local
    /// counterpart existed. Bounded: oldest ids are forgotten when full (the
    /// map eviction path then handles any slot that was still open).
    pending_peer_resets: VecDeque<u32>,
    limited_streams: bool,
    cumulative_limit_reported: bool,
    failed: bool,
    closing: bool,
}

/// Bound on remembered peer resets for streams whose local dummy stream does
/// not exist yet. A reset earlier than the local allocation is unusual (request
/// HEADERS are captured before the reset), so this can be small.
const MAX_PENDING_PEER_RESETS: usize = 256;

impl ClientShadow {
    fn new(io: ShadowIo, limits: &Http2Limits) -> Self {
        let mut builder = h2::client::Builder::new();
        builder
            .max_frame_size(limits.max_frame_size)
            .max_header_list_size(limits.max_header_list_size)
            .initial_window_size(limits.initial_stream_window)
            .initial_connection_window_size(limits.initial_connection_window)
            .header_table_size(limits.header_table_size)
            .enable_push(false);
        let handshake = builder.handshake(io.clone());
        Self {
            io,
            limits: limits.clone(),
            handshake: Some(Box::pin(handshake)),
            conn: None,
            send_request: None,
            target_streams: 0,
            opened: 0,
            streams: HashMap::new(),
            pending_peer_resets: VecDeque::new(),
            limited_streams: false,
            cumulative_limit_reported: false,
            failed: false,
            closing: false,
        }
    }

    fn ensure_streams(&mut self, target: usize, facts: &mut Vec<Fact>) {
        if self.failed {
            return;
        }
        // h2 client stream ids are sequential odd numbers starting at 1, so the
        // Nth observed request requires the local counterpart ids 1..=2N-1.
        // That is a lifetime quantity, not a concurrency one: a long-lived
        // connection must be able to keep pairing after the old 100-stream cap.
        let requested = target.max(self.target_streams);
        let capped = requested.min(self.limits.max_preopened_streams);
        self.target_streams = self.target_streams.max(capped);
        if capped < requested && !self.cumulative_limit_reported {
            self.cumulative_limit_reported = true;
            facts.push(limit_fact(
                Direction::ServerToClient,
                0,
                "stream_preopen_cumulative_limit",
                &format!(
                    "shadow client role reached its lifetime pre-open bound ({} streams); later request ids are not paired",
                    self.limits.max_preopened_streams
                ),
            ));
        }
        self.pump(facts);
        if self.opened < self.target_streams && !self.limited_streams {
            self.limited_streams = true;
            facts.push(limit_fact(
                Direction::ServerToClient,
                0,
                "stream_preopen_limit",
                "the shadow client role could not pre-open every observed request stream",
            ));
        }
    }

    /// Release the dummy local stream that stood in for a request stream the
    /// real peer reset/closed. Called from the request-direction facts. Without
    /// this, cancelled requests leak one unit of the server's concurrent-stream
    /// budget per reset and a long-lived connection eventually stalls.
    fn peer_stream_closed(&mut self, stream_id: u32) {
        if stream_id == 0 {
            return;
        }
        if let Some(mut stream) = self.streams.remove(&stream_id) {
            if let Some(mut send_stream) = stream.send_stream.take() {
                send_stream.send_reset(h2::Reason::CANCEL);
            }
            return;
        }
        // The local dummy stream may not exist yet if the reset was captured
        // before the pre-open reached this id. Remember it (bounded) so the
        // slot is cancelled immediately when it is finally opened. Ids already
        // allocated are not remembered: there is nothing left to pre-open.
        let index = usize::try_from(u64::from(stream_id).div_ceil(2)).unwrap_or(usize::MAX);
        if index <= self.opened {
            return;
        }
        if self.pending_peer_resets.len() >= MAX_PENDING_PEER_RESETS {
            self.pending_peer_resets.pop_front();
        }
        self.pending_peer_resets.push_back(stream_id);
    }

    fn feed(&mut self, bytes: &[u8], facts: &mut Vec<Fact>) {
        if self.failed {
            return;
        }
        if let Err(detail) = self.io.feed(bytes, self.limits.max_pipe_inbound_bytes) {
            self.failed = true;
            facts.push(limit_fact(
                Direction::ServerToClient,
                0,
                "pipe_backlog",
                detail,
            ));
            return;
        }
        self.pump(facts);
    }

    fn pump(&mut self, facts: &mut Vec<Fact>) {
        if self.failed {
            return;
        }
        let waker = futures::task::noop_waker();
        let mut cx = Context::from_waker(&waker);
        let mut iterations = 0;
        loop {
            iterations += 1;
            if iterations > MAX_PUMP_ITERATIONS {
                self.failed = true;
                facts.push(limit_fact(
                    Direction::ServerToClient,
                    0,
                    "pump_iterations",
                    "HTTP/2 response shadow did not become quiescent",
                ));
                return;
            }
            let mut progress = false;

            if let Some(handshake) = self.handshake.as_mut() {
                match handshake.as_mut().poll(&mut cx) {
                    Poll::Ready(Ok((send_request, conn))) => {
                        self.handshake = None;
                        self.send_request = Some(send_request);
                        self.conn = Some(conn);
                        progress = true;
                    }
                    Poll::Ready(Err(error)) => {
                        self.handshake = None;
                        self.failed = true;
                        facts.push(Fact {
                            direction: Direction::ServerToClient,
                            stream_id: 0,
                            body: FactBody::ConnectionError {
                                detail: format!("h2 client handshake failed: {error}"),
                            },
                        });
                        return;
                    }
                    Poll::Pending => {}
                }
            }

            if let Some(conn) = self.conn.as_mut()
                && let Poll::Ready(result) = Pin::new(conn).poll(&mut cx)
            {
                self.conn = None;
                self.failed = true;
                // A shadow pipe closed at end of input is the expected shutdown.
                // A graceful GOAWAY (Ok) from the real server is also normal
                // connection completion, not a capture failure: real captures
                // show the client session's GOAWAY arriving before the socket
                // closes, and reporting it as `connection_error` would be a
                // false capture-loss alarm. Only an actual h2 error is a gap.
                match (self.closing, result) {
                    (true, _) => {}
                    (false, Ok(())) => {
                        log::debug!("http2: response shadow closed gracefully");
                    }
                    (false, Err(error)) => facts.push(Fact {
                        direction: Direction::ServerToClient,
                        stream_id: 0,
                        body: FactBody::ConnectionError {
                            detail: format!("h2 response shadow connection error: {error}"),
                        },
                    }),
                }
                return;
            }

            // Give every real response stream a local stream to attach to.
            while self.opened < self.target_streams {
                if self.opened >= self.limits.max_preopened_streams {
                    break;
                }
                let Some(send_request) = self.send_request.as_mut() else {
                    break;
                };
                // Bounded map: evict (and reset) the oldest still-open dummy
                // stream before adding another. This is diagnosed, never
                // silent, and keeps memory flat on a hostile/long connection.
                while self.streams.len() >= self.limits.max_open_shadow_streams {
                    let Some(oldest) = self.streams.keys().copied().min() else {
                        break;
                    };
                    if let Some(mut stream) = self.streams.remove(&oldest)
                        && let Some(mut send_stream) = stream.send_stream.take()
                    {
                        send_stream.send_reset(h2::Reason::CANCEL);
                    }
                    facts.push(limit_fact(
                        Direction::ServerToClient,
                        oldest,
                        "shadow_stream_evicted",
                        "open dummy stream map reached its bound; oldest slot reset",
                    ));
                }
                let request = match http::Request::builder()
                    .method(http::Method::GET)
                    .uri("/")
                    .body(())
                {
                    Ok(request) => request,
                    Err(_) => break,
                };
                match send_request.send_request(request, true) {
                    Ok((response_future, mut send_stream)) => {
                        let stream_id = response_future.stream_id().as_u32();
                        // The peer already reset this request stream: allocate
                        // the id, then immediately reset it so no slot lingers.
                        if let Some(position) = self
                            .pending_peer_resets
                            .iter()
                            .position(|pending| *pending == stream_id)
                        {
                            self.pending_peer_resets.remove(position);
                            send_stream.send_reset(h2::Reason::CANCEL);
                            self.opened += 1;
                            progress = true;
                            continue;
                        }
                        self.streams.insert(
                            stream_id,
                            ClientStreamState {
                                future: Some(Box::pin(response_future)),
                                body: None,
                                send_stream: Some(send_stream),
                                retained: 0,
                            },
                        );
                        self.opened += 1;
                        progress = true;
                    }
                    // The send queue is full; the connection must make progress
                    // before another dummy stream can be queued.
                    Err(_) => break,
                }
            }

            self.io.drain_outbound(self.limits.max_pipe_outbound_bytes);

            let mut finished: Vec<(u32, Option<FactBody>)> = Vec::new();
            for (stream_id, stream) in self.streams.iter_mut() {
                if let Some(future) = stream.future.as_mut() {
                    match future.as_mut().poll(&mut cx) {
                        Poll::Ready(Ok(response)) => {
                            let status = response.status().as_u16();
                            let headers = header_pairs(response.headers());
                            facts.push(Fact {
                                direction: Direction::ServerToClient,
                                stream_id: *stream_id,
                                body: FactBody::ResponseHeaders { status, headers },
                            });
                            stream.body = Some(response.into_body());
                            stream.future = None;
                            progress = true;
                        }
                        Poll::Ready(Err(error)) => {
                            finished.push((
                                *stream_id,
                                Some(FactBody::StreamError {
                                    detail: format!("h2 response stream error: {error}"),
                                }),
                            ));
                            progress = true;
                            continue;
                        }
                        Poll::Pending => {}
                    }
                }
                let Some(body) = stream.body.as_mut() else {
                    continue;
                };
                loop {
                    match body.poll_data(&mut cx) {
                        Poll::Ready(Some(Ok(chunk))) => {
                            let len = chunk.len();
                            let retain = stream.retained < self.limits.max_data_retain_per_stream;
                            if retain {
                                stream.retained += len;
                            }
                            let _ = body.flow_control().release_capacity(len).map_err(|error| {
                                log::debug!("http2: release_capacity failed: {error}");
                            });
                            facts.push(Fact {
                                direction: Direction::ServerToClient,
                                stream_id: *stream_id,
                                body: FactBody::Data {
                                    bytes: if retain { chunk.to_vec() } else { Vec::new() },
                                    len,
                                    retained: retain,
                                },
                            });
                            progress = true;
                        }
                        Poll::Ready(Some(Err(error))) => {
                            finished.push((
                                *stream_id,
                                Some(FactBody::StreamError {
                                    detail: format!("h2 response stream error: {error}"),
                                }),
                            ));
                            progress = true;
                            break;
                        }
                        Poll::Ready(None) => {
                            let mut trailers = Vec::new();
                            if let Poll::Ready(Ok(Some(headers))) = body.poll_trailers(&mut cx) {
                                trailers = header_pairs(&headers);
                            }
                            if !trailers.is_empty() {
                                facts.push(Fact {
                                    direction: Direction::ServerToClient,
                                    stream_id: *stream_id,
                                    body: FactBody::Trailers { headers: trailers },
                                });
                            }
                            finished.push((*stream_id, Some(FactBody::StreamEnd)));
                            progress = true;
                            break;
                        }
                        Poll::Pending => break,
                    }
                }
            }
            for (stream_id, reason) in finished {
                if let Some(body) = reason {
                    facts.push(Fact {
                        direction: Direction::ServerToClient,
                        stream_id,
                        body,
                    });
                }
                self.streams.remove(&stream_id);
            }

            self.io.drain_outbound(self.limits.max_pipe_outbound_bytes);

            if !progress {
                // The real peer may have sent response HEADERS for a stream that
                // is still pending. That is a shadow-session limitation, not a
                // protocol conclusion (ADR-0024 §2).
                let pending = self.io.pending_inbound();
                if pending > 0 && self.opened < self.target_streams {
                    facts.push(limit_fact(
                        Direction::ServerToClient,
                        0,
                        "stream_preopen_pending",
                        "response bytes are waiting for a shadow stream that is not open yet",
                    ));
                }
                return;
            }
        }
    }

    fn close(&mut self, facts: &mut Vec<Fact>) {
        if self.failed {
            return;
        }
        self.closing = true;
        self.io.close_input();
        self.pump(facts);
        let dropped = self.io.outbound_dropped();
        if dropped > 0 {
            facts.push(limit_fact(
                Direction::ServerToClient,
                0,
                "shadow_outbound_discarded",
                &format!("{dropped} outbound shadow bytes discarded"),
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// Per-stream projection state
// ---------------------------------------------------------------------------

struct RequestRecord {
    method: String,
    path: String,
    scheme: Option<String>,
    authority: Option<String>,
    headers: Vec<(String, String)>,
    content_type: Option<String>,
}

struct ResponseRecord {
    status: u16,
    headers: Vec<(String, String)>,
    content_type: Option<String>,
}

#[derive(Default)]
struct GrpcAccumulator {
    buffer: Vec<u8>,
    lengths: Vec<usize>,
    message_count: u64,
    truncated: bool,
    malformed: bool,
}

impl GrpcAccumulator {
    fn push(&mut self, bytes: &[u8], limits: &Http2Limits) {
        if self.malformed {
            return;
        }
        self.buffer.extend_from_slice(bytes);
        loop {
            if self.buffer.len() < 5 {
                break;
            }
            let declared = u32::from_be_bytes([
                self.buffer[1],
                self.buffer[2],
                self.buffer[3],
                self.buffer[4],
            ]) as usize;
            if declared > limits.max_grpc_message_bytes {
                self.truncated = true;
                self.buffer.clear();
                break;
            }
            if self.buffer.len() < 5 + declared {
                break;
            }
            self.message_count = self.message_count.saturating_add(1);
            if self.lengths.len() < MAX_GRPC_LENGTHS {
                self.lengths.push(declared);
            } else {
                self.truncated = true;
            }
            self.buffer.drain(..5 + declared);
        }
        if self.buffer.len() > limits.max_grpc_message_bytes {
            self.truncated = true;
            self.malformed = true;
            self.buffer.clear();
        }
    }
}

#[derive(Default)]
struct StreamRecord {
    request: Option<RequestRecord>,
    response: Option<ResponseRecord>,
    request_grpc: Option<GrpcAccumulator>,
    response_grpc: Option<GrpcAccumulator>,
    request_body: Vec<u8>,
    response_body: Vec<u8>,
    request_bytes: u64,
    response_bytes: u64,
    sse_bytes: u64,
    request_truncated: bool,
    response_truncated: bool,
    sse_truncated: bool,
    trailers: Vec<(String, String)>,
    request_ended: bool,
    response_ended: bool,
    request_emitted: bool,
    response_emitted: bool,
}

impl StreamRecord {
    fn is_sse(&self) -> bool {
        self.response
            .as_ref()
            .and_then(|record| record.content_type.as_deref())
            .is_some_and(is_sse_content_type)
    }

    fn is_grpc_response(&self) -> bool {
        self.response
            .as_ref()
            .and_then(|record| record.content_type.as_deref())
            .is_some_and(is_grpc_content_type)
    }

    fn is_grpc_request(&self) -> bool {
        self.request
            .as_ref()
            .and_then(|record| record.content_type.as_deref())
            .is_some_and(is_grpc_content_type)
    }
}

fn is_sse_content_type(content_type: &str) -> bool {
    content_type
        .to_ascii_lowercase()
        .starts_with("text/event-stream")
}

fn is_grpc_content_type(content_type: &str) -> bool {
    content_type
        .to_ascii_lowercase()
        .starts_with("application/grpc")
}

// ---------------------------------------------------------------------------
// Connection classification + state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Unknown,
    Http1,
    Http2,
}

struct PendingChunk {
    direction: Direction,
    bytes: Vec<u8>,
    event: Event,
}

#[derive(Default)]
struct Counters {
    connection_errors: u64,
    stream_errors: u64,
    stream_resets: u64,
    header_overflows: u64,
    data_bytes_dropped: u64,
    streams_untracked: u64,
    limits_hit: u64,
}

struct ConnState {
    pid: u32,
    ssl_ptr: u64,
    class: Class,
    head: Vec<u8>,
    head_direction: Option<Direction>,
    pending: Vec<PendingChunk>,
    pending_bytes: usize,
    server: Option<ServerShadow>,
    client: Option<ClientShadow>,
    streams: HashMap<u32, StreamRecord>,
    max_request_stream_id: u32,
    counters: Counters,
    last_seen_ns: u64,
    retained_bytes: usize,
    finished: bool,
}

/// Render one captured raw event for the H2 path.
///
/// The `data` display string is a lossy text projection of binary frames, so it
/// is removed; `data_b64` keeps the bytes byte-exact. `function` is rewritten to
/// a value the HTTP/1.x reassembly stages do not match, so they pass the raw
/// frame through untouched; the original value is preserved in
/// `function_raw`/`direction` for offline replay.
fn mark_h2_raw(event: &mut Event, direction: Direction) {
    let Some(object) = event.data.as_object_mut() else {
        return;
    };
    let function = object
        .get("function")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    object.insert("transport".to_string(), Value::String("h2".to_string()));
    object.insert(
        "direction".to_string(),
        Value::String(direction.as_str().to_string()),
    );
    object.insert("function_raw".to_string(), Value::String(function.clone()));
    object.insert(
        "function".to_string(),
        Value::String(format!("SSL/H2/{}", direction.label())),
    );
    object.remove("data");
}

fn direction_of(event: &Event) -> Option<Direction> {
    if let Some(direction) = event.data.get("direction").and_then(Value::as_str) {
        return match direction {
            "client_to_server" | "write" => Some(Direction::ClientToServer),
            "server_to_client" | "read" => Some(Direction::ServerToClient),
            _ => None,
        };
    }
    let function = event.data.get("function").and_then(Value::as_str)?;
    let lower = function.to_ascii_lowercase();
    if lower.contains("write") || lower.contains("send") {
        Some(Direction::ClientToServer)
    } else if lower.contains("read") || lower.contains("recv") || lower.contains("peek") {
        Some(Direction::ServerToClient)
    } else {
        None
    }
}

fn event_payload(event: &Event) -> Option<Vec<u8>> {
    match payload_bytes(&event.data) {
        Ok(Some(payload)) => Some(payload.bytes),
        Ok(None) => event
            .data
            .get("data")
            .and_then(Value::as_str)
            .map(|text| text.as_bytes().to_vec()),
        Err(_) => None,
    }
}

fn captured_pid(event: &Event) -> u32 {
    event
        .data
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .unwrap_or(event.pid)
}

fn captured_ssl_ptr(event: &Event) -> Option<u64> {
    event
        .data
        .get("ssl_ptr")
        .and_then(Value::as_u64)
        .filter(|ssl_ptr| *ssl_ptr != 0)
}

/// Public analyzer state, separated from [`Http2Parser`] so the tests can drive
/// it without the async stream machinery.
pub(crate) struct Http2State {
    limits: Http2Limits,
    connections: HashMap<(u32, u64), ConnState>,
    order: VecDeque<(u32, u64)>,
}

impl Http2State {
    pub(crate) fn new(limits: Http2Limits) -> Self {
        Self {
            limits,
            connections: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub(crate) fn push_event(&mut self, event: Event) -> Vec<Event> {
        if event.source != "ssl" {
            return vec![event];
        }
        let Some(direction) = direction_of(&event) else {
            return vec![event];
        };
        let Some(ssl_ptr) = captured_ssl_ptr(&event) else {
            // Without an SSL* identity the two directions cannot be paired, and
            // guessing would mix concurrent connections. Leave the bytes to the
            // raw path and report the gap once per event.
            return vec![event];
        };
        // Fast path: a connection already classified as HTTP/1.x needs no
        // further byte inspection, and decoding data_b64 for every SSL event is
        // pure overhead on the dominant H1 path.
        let known_key = (captured_pid(&event), ssl_ptr);
        if self
            .connections
            .get(&known_key)
            .is_some_and(|conn| conn.class == Class::Http1)
        {
            return vec![event];
        }
        let Some(bytes) = event_payload(&event) else {
            return vec![event];
        };
        if bytes.is_empty() {
            return vec![event];
        }

        let key = (captured_pid(&event), ssl_ptr);
        let mut out = self.touch(key, &event);
        let limits = self.limits.clone();
        let Some(conn) = self.connections.get_mut(&key) else {
            out.push(event);
            return out;
        };
        conn.last_seen_ns = event.timestamp;

        match conn.class {
            Class::Http1 => {
                out.push(event);
            }
            Class::Unknown => {
                let first = match conn.head_direction {
                    Some(head_direction) => head_direction,
                    None => {
                        conn.head_direction = Some(direction);
                        direction
                    }
                };
                if direction == first {
                    conn.head.extend_from_slice(&bytes);
                }
                conn.pending_bytes = conn.pending_bytes.saturating_add(bytes.len());
                conn.pending.push(PendingChunk {
                    direction,
                    bytes,
                    event,
                });

                let class = classify(&conn.head, conn.pending_bytes, &limits);
                match class {
                    Class::Unknown => {}
                    Class::Http1 => {
                        conn.class = Class::Http1;
                        for chunk in conn.pending.drain(..) {
                            out.push(chunk.event);
                        }
                        conn.pending_bytes = 0;
                        conn.head.clear();
                    }
                    Class::Http2 => {
                        conn.class = Class::Http2;
                        let pending: Vec<PendingChunk> = conn.pending.drain(..).collect();
                        conn.pending_bytes = 0;
                        conn.head.clear();
                        for chunk in pending {
                            let events =
                                conn.ingest(&limits, chunk.direction, &chunk.bytes, &chunk.event);
                            out.extend(events);
                        }
                    }
                }
            }
            Class::Http2 => {
                let events = conn.ingest(&limits, direction, &bytes, &event);
                out.extend(events);
            }
        }
        out
    }

    fn touch(&mut self, key: (u32, u64), event: &Event) -> Vec<Event> {
        let mut out = Vec::new();
        if self.connections.contains_key(&key) {
            self.order.retain(|candidate| *candidate != key);
            self.order.push_back(key);
            return out;
        }
        while self.connections.len() >= self.limits.max_connections {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            let Some(mut conn) = self.connections.remove(&oldest) else {
                continue;
            };
            // Captured bytes still held for classification must not vanish: the
            // eviction is a bounded-cap event, so it is surfaced, not silent.
            out.extend(conn.drain_pending_raw());
            conn.close_shadows(oldest, &mut out);
            out.push(conn.summary_event(oldest));
        }
        self.connections.insert(
            key,
            ConnState {
                pid: key.0,
                ssl_ptr: key.1,
                class: Class::Unknown,
                head: Vec::new(),
                head_direction: None,
                pending: Vec::new(),
                pending_bytes: 0,
                server: None,
                client: None,
                streams: HashMap::new(),
                max_request_stream_id: 0,
                counters: Counters::default(),
                last_seen_ns: event.timestamp,
                retained_bytes: 0,
                finished: false,
            },
        );
        self.order.push_back(key);
        out
    }

    pub(crate) fn flush(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        let mut keys: Vec<(u32, u64)> = self.connections.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let Some(mut conn) = self.connections.remove(&key) else {
                continue;
            };
            // Raw events held while the transport was unclassified are still
            // captured output; never drop them.
            out.extend(conn.drain_pending_raw());
            if conn.class == Class::Http2 {
                conn.close_shadows(key, &mut out);
                out.extend(conn.finish_streams(key));
                out.push(conn.summary_event(key));
            }
        }
        self.connections.clear();
        self.order.clear();
        out
    }
}

impl ConnState {
    fn ingest(
        &mut self,
        limits: &Http2Limits,
        direction: Direction,
        bytes: &[u8],
        origin: &Event,
    ) -> Vec<Event> {
        if self.finished {
            let mut out = Vec::new();
            let mut raw = origin.clone();
            mark_h2_raw(&mut raw, direction);
            out.push(raw);
            return out;
        }
        let mut facts = Vec::new();
        // The server→client shadow needs a local stream for every request id the
        // client→server direction already showed, otherwise real response
        // HEADERS frames land on an idle stream and h2 errors the connection.
        //
        // This must run on the *first* server→client chunk too: real captures
        // coalesce the server SETTINGS and several response HEADERS into one
        // SSL_read (observed in G1: 514 bytes = SETTINGS + 6 responses), and the
        // shadow client is created by that very chunk. Setting the target after
        // creation (previously only for an already-existing shadow) avoids a
        // PROTOCOL_ERROR on the first response stream.
        let preopen_target = ((self.max_request_stream_id.saturating_add(1)) / 2) as usize;
        match direction {
            Direction::ClientToServer => {
                let server = self
                    .server
                    .get_or_insert_with(|| ServerShadow::new(ShadowIo::new(), limits));
                server.feed(bytes, &mut facts);
            }
            Direction::ServerToClient => {
                let client = self
                    .client
                    .get_or_insert_with(|| ClientShadow::new(ShadowIo::new(), limits));
                if preopen_target > 0 {
                    client.ensure_streams(preopen_target, &mut facts);
                }
                client.feed(bytes, &mut facts);
            }
        }
        let mut out = Vec::new();
        let mut raw = origin.clone();
        mark_h2_raw(&mut raw, direction);
        out.push(raw);
        self.apply_facts(limits, facts, origin, &mut out);
        out
    }

    fn apply_facts(
        &mut self,
        limits: &Http2Limits,
        facts: Vec<Fact>,
        origin: &Event,
        out: &mut Vec<Event>,
    ) {
        for fact in facts {
            let stream_id = fact.stream_id;
            match fact.body {
                FactBody::RequestHeaders {
                    method,
                    path,
                    scheme,
                    authority,
                    headers,
                } => {
                    if stream_id == 0 {
                        out.push(self.diagnostic(
                            origin,
                            "protocol",
                            "request_headers_on_stream_zero",
                            "HEADERS for stream 0 cannot be a request",
                            None,
                        ));
                        continue;
                    }
                    if !self.streams.contains_key(&stream_id)
                        && self.streams.len() >= limits.max_streams_per_connection
                    {
                        self.counters.streams_untracked =
                            self.counters.streams_untracked.saturating_add(1);
                        out.push(self.diagnostic(
                            origin,
                            "limit",
                            "streams_tracked",
                            "stream count limit reached; this stream is not projected",
                            Some(stream_id),
                        ));
                        continue;
                    }
                    self.max_request_stream_id = self.max_request_stream_id.max(stream_id);
                    let record = self.streams.entry(stream_id).or_default();
                    let content_type = find_header(&headers, "content-type").map(str::to_string);
                    let is_grpc = content_type.as_deref().is_some_and(is_grpc_content_type);
                    record.request = Some(RequestRecord {
                        method,
                        path,
                        scheme,
                        authority,
                        headers,
                        content_type,
                    });
                    if is_grpc {
                        record.request_grpc = Some(GrpcAccumulator::default());
                    }
                }
                FactBody::ResponseHeaders { status, headers } => {
                    if stream_id == 0 {
                        continue;
                    }
                    let record = self.streams.entry(stream_id).or_default();
                    let content_type = find_header(&headers, "content-type").map(str::to_string);
                    let is_grpc = content_type.as_deref().is_some_and(is_grpc_content_type);
                    record.response = Some(ResponseRecord {
                        status,
                        headers,
                        content_type,
                    });
                    if is_grpc {
                        record.response_grpc = Some(GrpcAccumulator::default());
                    }
                }
                FactBody::Data {
                    bytes,
                    len,
                    retained,
                } => {
                    let Some(record) = self.streams.get_mut(&stream_id) else {
                        self.counters.data_bytes_dropped =
                            self.counters.data_bytes_dropped.saturating_add(len as u64);
                        continue;
                    };
                    if !retained {
                        self.counters.data_bytes_dropped =
                            self.counters.data_bytes_dropped.saturating_add(len as u64);
                    }
                    match fact.direction {
                        Direction::ClientToServer => {
                            record.request_bytes = record.request_bytes.saturating_add(len as u64);
                            if record.is_grpc_request() {
                                if let Some(grpc) = record.request_grpc.as_mut() {
                                    grpc.push(&bytes, limits);
                                }
                            } else if retained {
                                let remaining = limits
                                    .max_request_body_bytes
                                    .saturating_sub(record.request_body.len())
                                    .min(
                                        limits
                                            .max_data_retain_per_connection
                                            .saturating_sub(self.retained_bytes),
                                    );
                                if remaining == 0 {
                                    record.request_truncated = true;
                                } else {
                                    let take = remaining.min(bytes.len());
                                    record.request_body.extend_from_slice(&bytes[..take]);
                                    if take < bytes.len() {
                                        record.request_truncated = true;
                                    }
                                    self.retained_bytes = self.retained_bytes.saturating_add(take);
                                }
                            }
                        }
                        Direction::ServerToClient => {
                            record.response_bytes =
                                record.response_bytes.saturating_add(len as u64);
                            if record.is_grpc_response() {
                                if let Some(grpc) = record.response_grpc.as_mut() {
                                    grpc.push(&bytes, limits);
                                }
                            } else if record.is_sse() {
                                if !bytes.is_empty() {
                                    let text = String::from_utf8_lossy(&bytes);
                                    if record.sse_bytes.saturating_add(len as u64)
                                        > limits.max_response_body_bytes as u64
                                    {
                                        record.sse_truncated = true;
                                    } else {
                                        record.sse_bytes =
                                            record.sse_bytes.saturating_add(len as u64);
                                        out.push(sse_event(
                                            origin,
                                            &text,
                                            stream_id,
                                            fact.direction,
                                        ));
                                    }
                                }
                            } else if retained {
                                let remaining = limits
                                    .max_response_body_bytes
                                    .saturating_sub(record.response_body.len())
                                    .min(
                                        limits
                                            .max_data_retain_per_connection
                                            .saturating_sub(self.retained_bytes),
                                    );
                                if remaining == 0 {
                                    record.response_truncated = true;
                                } else {
                                    let take = remaining.min(bytes.len());
                                    record.response_body.extend_from_slice(&bytes[..take]);
                                    if take < bytes.len() {
                                        record.response_truncated = true;
                                    }
                                    self.retained_bytes = self.retained_bytes.saturating_add(take);
                                }
                            }
                        }
                    }
                }
                FactBody::Trailers { headers } => {
                    if let Some(record) = self.streams.get_mut(&stream_id) {
                        record.trailers = headers;
                    }
                }
                FactBody::StreamEnd => match fact.direction {
                    Direction::ClientToServer => {
                        if let Some(record) = self.streams.get_mut(&stream_id) {
                            record.request_ended = true;
                        }
                        self.emit_request(origin, stream_id, out);
                        self.maybe_remove_stream(stream_id);
                    }
                    Direction::ServerToClient => {
                        if let Some(record) = self.streams.get_mut(&stream_id) {
                            record.response_ended = true;
                        }
                        self.emit_request(origin, stream_id, out);
                        self.emit_response(origin, stream_id, None, out);
                        self.maybe_remove_stream(stream_id);
                    }
                },
                FactBody::StreamReset { code } => {
                    self.counters.stream_resets = self.counters.stream_resets.saturating_add(1);
                    if fact.direction == Direction::ClientToServer
                        && let Some(client) = self.client.as_mut()
                    {
                        // Release the response-shadow slot the reset request
                        // would otherwise hold for the life of the connection.
                        client.peer_stream_closed(stream_id);
                    }
                    out.push(self.diagnostic(
                        origin,
                        "reset",
                        "rst_stream",
                        &format!("RST_STREAM({})", code.unwrap_or(0)),
                        Some(stream_id),
                    ));
                    if let Some(record) = self.streams.get(&stream_id)
                        && record.response.is_some()
                    {
                        self.emit_response(origin, stream_id, code, out);
                    }
                    self.emit_request(origin, stream_id, out);
                    self.streams.remove(&stream_id);
                }
                FactBody::StreamError { detail } => {
                    self.counters.stream_errors = self.counters.stream_errors.saturating_add(1);
                    if fact.direction == Direction::ClientToServer
                        && let Some(client) = self.client.as_mut()
                    {
                        client.peer_stream_closed(stream_id);
                    }
                    out.push(self.diagnostic(
                        origin,
                        "stream_error",
                        "stream_error",
                        &detail,
                        Some(stream_id),
                    ));
                    if let Some(record) = self.streams.get(&stream_id)
                        && record.response.is_some()
                    {
                        self.emit_response(origin, stream_id, None, out);
                    }
                    self.emit_request(origin, stream_id, out);
                    self.streams.remove(&stream_id);
                }
                FactBody::Limit { code, detail } => {
                    self.counters.limits_hit = self.counters.limits_hit.saturating_add(1);
                    out.push(self.diagnostic(origin, "limit", code, &detail, Some(stream_id)));
                }
                FactBody::ConnectionError { detail } => {
                    self.counters.connection_errors =
                        self.counters.connection_errors.saturating_add(1);
                    if detail.to_ascii_lowercase().contains("header") {
                        self.counters.header_overflows =
                            self.counters.header_overflows.saturating_add(1);
                    }
                    self.finished = true;
                    drop(self.server.take());
                    drop(self.client.take());
                    out.push(self.diagnostic(
                        origin,
                        "connection",
                        "connection_error",
                        &detail,
                        None,
                    ));
                }
            }
        }
    }

    fn maybe_remove_stream(&mut self, stream_id: u32) {
        let remove = self
            .streams
            .get(&stream_id)
            .is_some_and(|record| record.request_ended && record.response_ended);
        if remove {
            self.streams.remove(&stream_id);
        }
    }

    fn emit_request(&mut self, origin: &Event, stream_id: u32, out: &mut Vec<Event>) {
        let Some(record) = self.streams.get_mut(&stream_id) else {
            return;
        };
        if record.request_emitted {
            return;
        }
        let Some(request) = record.request.as_ref() else {
            return;
        };
        record.request_emitted = true;
        let body = if record.request_body.is_empty() {
            None
        } else {
            // A truncated request body is still reported (with body_truncated),
            // never silently replaced by a complete-looking body.
            Some(String::from_utf8_lossy(&record.request_body).into_owned())
        };
        let mut headers: HashMap<String, String> = request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if let Some(authority) = request.authority.as_deref() {
            headers.insert("authority".to_string(), authority.to_string());
        }
        if let Some(scheme) = request.scheme.as_deref() {
            headers.insert("scheme".to_string(), scheme.to_string());
        }
        let mut extra = vec![
            ("h2_stream_id", json!(stream_id)),
            ("correlation_id", json!(stream_id)),
            ("h2_direction", json!(Direction::ClientToServer.as_str())),
            ("body_size", json!(record.request_bytes)),
            ("body_truncated", json!(record.request_truncated)),
        ];
        if let Some(content_type) = request.content_type.as_deref() {
            extra.push(("content_type", json!(content_type)));
        }
        if let Some(grpc) = record.request_grpc.as_ref() {
            extra.push(("grpc", json!(true)));
            extra.push(("grpc_message_count", json!(grpc.message_count)));
            extra.push(("grpc_message_lengths", json!(grpc.lengths)));
            extra.push(("grpc_truncated", json!(grpc.truncated)));
        }
        let mut event = build_http_event(
            origin,
            "request",
            Some(request.method.clone()),
            Some(request.path.clone()),
            None,
            None,
            headers,
            body,
            record.request_bytes as usize,
            extra,
            stream_id,
        );
        if let Some(object) = event.data.as_object_mut() {
            object.insert(
                "h2_connection".to_string(),
                json!(format!("{}:{}", self.pid, self.ssl_ptr)),
            );
        }
        out.push(event);
    }

    fn emit_response(
        &mut self,
        origin: &Event,
        stream_id: u32,
        reset_code: Option<u32>,
        out: &mut Vec<Event>,
    ) {
        let Some(record) = self.streams.get_mut(&stream_id) else {
            return;
        };
        if record.response_emitted {
            return;
        }
        let Some(response) = record.response.as_ref() else {
            return;
        };
        record.response_emitted = true;
        let sse = record.is_sse();
        let grpc = record.is_grpc_response();
        let body = if sse || grpc || record.response_body.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&record.response_body).into_owned())
        };
        let headers: HashMap<String, String> = response
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let status_text = status_text_for(response.status);
        let mut extra: Vec<(&str, Value)> = vec![
            ("h2_stream_id", json!(stream_id)),
            ("correlation_id", json!(stream_id)),
            ("h2_direction", json!(Direction::ServerToClient.as_str())),
            ("body_size", json!(record.response_bytes)),
            ("body_truncated", json!(record.response_truncated)),
            ("streaming", json!(sse)),
            ("sse", json!(sse)),
            ("response_ended", json!(record.response_ended)),
        ];
        if let Some(content_type) = response.content_type.as_deref() {
            extra.push(("content_type", json!(content_type)));
        }
        if let Some(code) = reset_code {
            extra.push(("h2_reset_code", json!(code)));
        }
        if !record.trailers.is_empty() {
            let trailer_map: HashMap<String, String> = record
                .trailers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            extra.push(("h2_trailers", json!(trailer_map)));
        }
        if let Some(grpc_status) =
            find_header(&record.trailers, "grpc-status").and_then(|value| value.parse::<i64>().ok())
        {
            extra.push(("grpc_status", json!(grpc_status)));
        }
        if let Some(grpc_message) = find_header(&record.trailers, "grpc-message") {
            extra.push(("grpc_message", json!(grpc_message)));
        }
        if let Some(grpc) = record.response_grpc.as_ref() {
            extra.push(("grpc", json!(true)));
            extra.push(("grpc_message_count", json!(grpc.message_count)));
            extra.push(("grpc_message_lengths", json!(grpc.lengths)));
            extra.push(("grpc_truncated", json!(grpc.truncated)));
            if grpc.malformed {
                extra.push(("grpc_malformed", json!(true)));
            }
        }
        if record.sse_truncated {
            extra.push(("sse_truncated", json!(true)));
        }
        let mut event = build_http_event(
            origin,
            "response",
            None,
            None,
            Some(response.status),
            status_text,
            headers,
            body,
            record.response_bytes as usize,
            extra,
            stream_id,
        );
        if let Some(object) = event.data.as_object_mut() {
            object.insert(
                "h2_connection".to_string(),
                json!(format!("{}:{}", self.pid, self.ssl_ptr)),
            );
        }
        out.push(event);
    }

    fn diagnostic(
        &self,
        origin: &Event,
        category: &str,
        code: &str,
        detail: &str,
        stream_id: Option<u32>,
    ) -> Event {
        let mut data = json!({
            "event": "HTTP2_DIAGNOSTIC",
            "transport": "h2",
            "pid": self.pid,
            "ssl_ptr": self.ssl_ptr,
            "category": category,
            "code": code,
            "detail": detail,
        });
        if let Some(stream_id) = stream_id {
            data["h2_stream_id"] = json!(stream_id);
        }
        Event::new_with_timestamp(
            origin.timestamp,
            "http2".to_string(),
            captured_pid(origin),
            origin.comm.clone(),
            data,
        )
    }

    fn drain_pending_raw(&mut self) -> Vec<Event> {
        self.pending_bytes = 0;
        self.head.clear();
        self.pending.drain(..).map(|chunk| chunk.event).collect()
    }

    fn close_shadows(&mut self, key: (u32, u64), out: &mut Vec<Event>) {
        let mut facts = Vec::new();
        if let Some(server) = self.server.as_mut() {
            server.close(&mut facts);
        }
        if let Some(client) = self.client.as_mut() {
            client.close(&mut facts);
        }
        if !facts.is_empty() {
            let origin = self
                .pending
                .last()
                .map(|chunk| chunk.event.clone())
                .unwrap_or_else(|| self.synthetic_origin(key));
            let limits = self.limits_snapshot();
            self.apply_facts(&limits, facts, &origin, out);
        }
    }

    fn limits_snapshot(&self) -> Http2Limits {
        // `close_shadows` runs at end of input, after every connection was
        // created from the analyzer's limits; the shadow limit clones are the
        // authoritative source for finalization.
        self.server
            .as_ref()
            .map(|server| server.limits.clone())
            .or_else(|| self.client.as_ref().map(|client| client.limits.clone()))
            .unwrap_or_default()
    }

    fn synthetic_origin(&self, key: (u32, u64)) -> Event {
        Event::new_with_timestamp(
            0,
            "ssl".to_string(),
            key.0,
            String::new(),
            json!({"pid": key.0, "ssl_ptr": key.1}),
        )
    }

    fn finish_streams(&mut self, key: (u32, u64)) -> Vec<Event> {
        let mut out = Vec::new();
        let mut ids: Vec<u32> = self.streams.keys().copied().collect();
        ids.sort_unstable();
        let origin = self.synthetic_origin(key);
        for stream_id in ids {
            out.push(self.diagnostic(
                &origin,
                "incomplete",
                "stream_unterminated",
                &format!(
                    "connection pid={} ssl_ptr={} ended before stream {} completed",
                    key.0, key.1, stream_id
                ),
                Some(stream_id),
            ));
            if let Some(record) = self.streams.get(&stream_id)
                && record.response.is_some()
            {
                self.emit_response(&origin, stream_id, None, &mut out);
            }
            self.emit_request(&origin, stream_id, &mut out);
        }
        self.streams.clear();
        out
    }

    fn summary_event(&self, key: (u32, u64)) -> Event {
        let data = json!({
            "event": "HTTP2_CONNECTION_SUMMARY",
            "transport": "h2",
            "pid": key.0,
            "ssl_ptr": key.1,
            "connections": 1,
            "streams": self.streams.len(),
            "connection_errors": self.counters.connection_errors,
            "stream_errors": self.counters.stream_errors,
            "stream_resets": self.counters.stream_resets,
            "header_overflows": self.counters.header_overflows,
            "data_bytes_dropped": self.counters.data_bytes_dropped,
            "streams_untracked": self.counters.streams_untracked,
            "limits_hit": self.counters.limits_hit,
            "retained_bytes": self.retained_bytes,
        });
        Event::new_with_timestamp(
            self.last_seen_ns,
            "http2".to_string(),
            key.0,
            String::new(),
            data,
        )
    }
}

fn classify(head: &[u8], pending_bytes: usize, limits: &Http2Limits) -> Class {
    if head.is_empty() {
        return Class::Unknown;
    }
    if looks_like_http2_start(head) {
        return Class::Http2;
    }
    // A prefix of the preface is still undecided.
    if head.len() < H2_PREFACE.len() && H2_PREFACE.starts_with(head) {
        return Class::Unknown;
    }
    if looks_like_http1_start(head) {
        return Class::Http1;
    }
    if head.len() >= 9 {
        // Not HTTP/1.x and not a known h2 frame: leave it to the raw path
        // instead of guessing a protocol.
        return Class::Http1;
    }
    if pending_bytes >= limits.max_pending_classification_bytes {
        return Class::Http1;
    }
    Class::Unknown
}

fn looks_like_http1_start(head: &[u8]) -> bool {
    if head.starts_with(b"HTTP/") {
        return true;
    }
    const METHODS: [&[u8]; 9] = [
        b"GET ",
        b"POST ",
        b"PUT ",
        b"DELETE ",
        b"HEAD ",
        b"OPTIONS ",
        b"PATCH ",
        b"CONNECT ",
        b"TRACE ",
    ];
    METHODS.iter().any(|method| head.starts_with(method))
}

fn status_text_for(status: u16) -> Option<String> {
    // Only the reason phrase is presentation; the machine-readable value is the
    // status code. http::StatusCode does not carry arbitrary reason phrases.
    let canonical = http::StatusCode::from_u16(status)
        .ok()
        .and_then(|code| code.canonical_reason());
    canonical.map(str::to_string)
}

/// Build one HTTP/2 fact in the existing `http_parser` event shape.
#[allow(clippy::too_many_arguments)]
fn build_http_event(
    origin: &Event,
    message_type: &str,
    method: Option<String>,
    path: Option<String>,
    status: Option<u16>,
    status_text: Option<String>,
    headers: HashMap<String, String>,
    body: Option<String>,
    size_hint: usize,
    extra: Vec<(&str, Value)>,
    stream_id: u32,
) -> Event {
    let protocol = "HTTP/2".to_string();
    let first_line = match message_type {
        "request" => format!(
            "{} {} {}",
            method.as_deref().unwrap_or("-"),
            path.as_deref().unwrap_or("/"),
            protocol
        ),
        _ => format!(
            "{} {} {}",
            protocol,
            status.unwrap_or(0),
            status_text.as_deref().unwrap_or("")
        )
        .trim_end()
        .to_string(),
    };
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok());
    let has_body = body.is_some();
    let body_len = body.as_ref().map(String::len).unwrap_or(0);
    let total_size = first_line.len()
        + headers
            .iter()
            .map(|(name, value)| name.len() + value.len() + 4)
            .sum::<usize>()
        + body_len
        + 4
        + size_hint;
    let tid = origin.data.get("tid").and_then(Value::as_u64).unwrap_or(0);
    let http_event = HTTPEvent::new(
        tid,
        message_type.to_string(),
        first_line,
        method,
        path,
        Some(protocol.clone()),
        status,
        status_text,
        headers,
        body,
        total_size,
        has_body,
        false,
        content_length,
        "ssl".to_string(),
    );
    let mut event = http_event.to_event(origin);
    if let Some(object) = event.data.as_object_mut() {
        object.insert("transport".to_string(), Value::String("h2".to_string()));
        object.insert("h2_stream_id".to_string(), json!(stream_id));
        for (key, value) in extra {
            object.insert(key.to_string(), value);
        }
    }
    event
}

/// SSE over HTTP/2 has no chunked framing: one stream's DATA bytes *are* the
/// SSE byte stream, so they are handed to the existing `SSEProcessor` as
/// synthetic single-stream `ssl` events. DATA frame boundaries are not SSE
/// frame boundaries; SSEProcessor's `\n\n` scanner is transport-agnostic.
fn sse_event(origin: &Event, text: &str, stream_id: u32, direction: Direction) -> Event {
    let pid = captured_pid(origin);
    let ssl_ptr = captured_ssl_ptr(origin).unwrap_or(0);
    let tid = origin.data.get("tid").and_then(Value::as_u64).unwrap_or(0);
    let data = json!({
        "function": "SSL/H2/read",
        "direction": direction.as_str(),
        "pid": pid,
        "tid": tid,
        "ssl_ptr": ssl_ptr,
        "buf_size": text.len(),
        "len": text.len(),
        "data": text,
        "data_b64": BASE64.encode(text.as_bytes()),
        "transport": "h2",
        "normalized_from": "http2",
        "h2_stream_id": stream_id,
    });
    Event::new_with_timestamp(
        origin.timestamp,
        "ssl".to_string(),
        pid,
        origin.comm.clone(),
        data,
    )
}

// ---------------------------------------------------------------------------
// Analyzer
// ---------------------------------------------------------------------------

/// Passive HTTP/2 + gRPC analyzer. Must run before the HTTP/1.x reassembly
/// stages so raw H2 frames are never interpreted as HTTP/1.x lines.
pub struct Http2Parser {
    limits: Http2Limits,
}

impl Http2Parser {
    pub fn new() -> Self {
        Self {
            limits: Http2Limits::default(),
        }
    }
}

impl Default for Http2Parser {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Analyzer for Http2Parser {
    async fn process(&mut self, stream: EventStream) -> Result<EventStream, AnalyzerError> {
        let mut state = Http2State::new(self.limits.clone());
        let processed = async_stream::stream! {
            let mut input = stream;
            while let Some(event) = input.next().await {
                for event in state.push_event(event) {
                    yield event;
                }
            }
            for event in state.flush() {
                yield event;
            }
        };
        Ok(Box::pin(processed))
    }

    fn name(&self) -> &str {
        "HTTP2Parser"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::DuplexStream;

    // -- raw event builders -------------------------------------------------

    fn ssl_event(
        function: &str,
        pid: u32,
        ssl_ptr: u64,
        tid: u64,
        timestamp: u64,
        bytes: &[u8],
    ) -> Event {
        let data = json!({
            "function": function,
            "pid": pid,
            "tid": tid,
            "ssl_ptr": ssl_ptr,
            "buf_size": bytes.len(),
            "len": bytes.len(),
            "data": String::from_utf8_lossy(bytes),
            "data_b64": BASE64.encode(bytes),
        });
        Event::new_with_timestamp(timestamp, "ssl".to_string(), pid, "node".to_string(), data)
    }

    fn write_event(pid: u32, ssl_ptr: u64, bytes: &[u8]) -> Event {
        ssl_event("WRITE/SEND", pid, ssl_ptr, 1, 1, bytes)
    }

    fn read_event(pid: u32, ssl_ptr: u64, bytes: &[u8]) -> Event {
        ssl_event("READ/RECV", pid, ssl_ptr, 1, 2, bytes)
    }

    fn run(events: Vec<Event>) -> Vec<Event> {
        let mut state = Http2State::new(Http2Limits::default());
        let mut out = Vec::new();
        for event in events {
            out.extend(state.push_event(event));
        }
        out.extend(state.flush());
        out
    }

    fn http_events(out: &[Event]) -> Vec<&Event> {
        out.iter()
            .filter(|event| event.source == "http_parser")
            .collect()
    }

    fn diag_codes(out: &[Event]) -> Vec<String> {
        out.iter()
            .filter(|event| event.source == "http2")
            .filter_map(|event| {
                event
                    .data
                    .get("code")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    }

    // -- local plaintext fixture harness -----------------------------------

    /// Records both directions of a real h2 client/server session over an
    /// in-memory duplex. No socket, no root, no TLS: the recorded bytes are
    /// exactly the plaintext an uprobe would capture.
    struct Recorder {
        inner: DuplexStream,
        log: Arc<Mutex<Vec<(Direction, Vec<u8>)>>>,
        write_direction: Direction,
    }

    impl AsyncRead for Recorder {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for Recorder {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            let written = match Pin::new(&mut self.inner).poll_write(cx, buf) {
                Poll::Ready(Ok(written)) => written,
                other => return other,
            };
            if written > 0 {
                lock(&self.log).push((self.write_direction, buf[..written].to_vec()));
            }
            Poll::Ready(Ok(written))
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    type Recorded = Arc<Mutex<Vec<(Direction, Vec<u8>)>>>;

    fn record_pair() -> (Recorder, Recorder, Recorded) {
        let log: Recorded = Arc::new(Mutex::new(Vec::new()));
        let (client, server) = tokio::io::duplex(1 << 20);
        let client_recorder = Recorder {
            inner: client,
            log: Arc::clone(&log),
            write_direction: Direction::ClientToServer,
        };
        let server_recorder = Recorder {
            inner: server,
            log: Arc::clone(&log),
            write_direction: Direction::ServerToClient,
        };
        (client_recorder, server_recorder, log)
    }

    /// Run one scripted h2 session and return the plaintext chunks in write
    /// order, split at SSL_read/SSL_write-style boundaries.
    async fn record_session<F, Fut>(script: F) -> Vec<(Direction, Vec<u8>)>
    where
        F: FnOnce(h2::client::SendRequest<Bytes>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let (client_io, server_io, log) = record_pair();
        let server_task = tokio::spawn(async move {
            let mut conn = h2::server::Builder::new()
                .max_frame_size(1 << 20)
                .handshake(server_io)
                .await
                .expect("server handshake must succeed");
            while let Some(request) = conn.accept().await {
                let Ok((request, mut respond)) = request else {
                    break;
                };
                let path = request.uri().path().to_string();
                let mut body = Vec::new();
                let mut recv = request.into_body();
                while let Some(chunk) = recv.data().await {
                    match chunk {
                        Ok(chunk) => {
                            let _ = recv.flow_control().release_capacity(chunk.len());
                            body.extend_from_slice(&chunk);
                        }
                        Err(_) => break,
                    }
                }
                serve_scripted(&path, &body, &mut respond).await;
            }
        });
        let client_task = tokio::spawn(async move {
            let (send_request, connection) = h2::client::handshake(client_io)
                .await
                .expect("client handshake must succeed");
            let driver = tokio::spawn(async move {
                let _ = connection.await;
            });
            script(send_request).await;
            driver.abort();
        });
        let _ = client_task.await;
        // Give the server task a chance to flush what remains, then stop it.
        server_task.abort();
        lock(&log).clone()
    }

    async fn serve_scripted(
        path: &str,
        _body: &[u8],
        respond: &mut h2::server::SendResponse<Bytes>,
    ) {
        match path {
            "/json" => {
                let body = Bytes::from_static(b"{\"ok\":true}");
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "application/json")
                    .body(())
                    .unwrap();
                // A peer may reset the stream before/while we answer; the mock
                // server must tolerate that like a real server, otherwise the
                // reset-slot tests fail for mock reasons, not parser reasons.
                let Ok(mut send) = respond.send_response(response, false) else {
                    return;
                };
                let _ = send.send_data(body, true);
            }
            "/sse" => {
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "text/event-stream")
                    .body(())
                    .unwrap();
                let Ok(mut send) = respond.send_response(response, false) else {
                    return;
                };
                for chunk in [
                    "event: message_start\ndata: {\"type\":\"message_start\"}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"hi\"}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                ] {
                    let _ = send.send_data(Bytes::from_static(chunk.as_bytes()), false);
                }
                let _ = send.send_data(Bytes::new(), true);
            }
            "/grpc" => {
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "application/grpc+proto")
                    .body(())
                    .unwrap();
                let Ok(mut send) = respond.send_response(response, false) else {
                    return;
                };
                let mut message = vec![0u8];
                message.extend_from_slice(&5u32.to_be_bytes());
                message.extend_from_slice(b"hello");
                let _ = send.send_data(Bytes::from(message), false);
                let trailers = http::HeaderMap::from_iter([
                    (
                        http::header::HeaderName::from_static("grpc-status"),
                        http::HeaderValue::from_static("0"),
                    ),
                    (
                        http::header::HeaderName::from_static("grpc-message"),
                        http::HeaderValue::from_static("ok"),
                    ),
                ]);
                let _ = send.send_trailers(trailers);
            }
            "/slow" => {
                // Respond late so the client can reset while the stream is
                // still open; the shadow server must still observe that RST
                // after the request body already ended.
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                let response = http::Response::builder().status(200).body(()).unwrap();
                let _ = respond.send_response(response, true);
            }
            _ => {
                let response = http::Response::builder().status(404).body(()).unwrap();
                let _ = respond.send_response(response, true);
            }
        }
    }

    fn recorded_events(chunks: Vec<(Direction, Vec<u8>)>) -> Vec<Event> {
        chunks
            .into_iter()
            .enumerate()
            .map(|(index, (direction, bytes))| match direction {
                Direction::ClientToServer => {
                    ssl_event("WRITE/SEND", 7, 9001, 3, index as u64 + 1, &bytes)
                }
                Direction::ServerToClient => {
                    ssl_event("READ/RECV", 7, 9001, 3, index as u64 + 1, &bytes)
                }
            })
            .collect()
    }

    async fn single_request_script(send_request: h2::client::SendRequest<Bytes>) {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("POST")
            .uri("https://api.test/json")
            .header("content-type", "application/json")
            .body(())
            .unwrap();
        let (response, mut body) = send_request.send_request(request, false).unwrap();
        body.send_data(Bytes::from_static(b"{\"hello\":1}"), true)
            .unwrap();
        let response = response.await.expect("response must arrive");
        assert_eq!(response.status().as_u16(), 200);
        let mut response_body = response.into_body();
        while let Some(chunk) = response_body.data().await {
            let chunk = chunk.unwrap();
            let _ = response_body.flow_control().release_capacity(chunk.len());
        }
    }

    #[tokio::test]
    async fn single_stream_request_and_response_are_projected() {
        let chunks = record_session(single_request_script).await;
        let out = run(recorded_events(chunks));
        let http = http_events(&out);
        let request = http
            .iter()
            .find(|event| event.data["message_type"] == "request")
            .expect("request event must be projected");
        assert_eq!(request.data["method"], "POST");
        assert_eq!(request.data["path"], "/json");
        assert_eq!(request.data["protocol"], "HTTP/2");
        assert_eq!(request.data["transport"], "h2");
        assert_eq!(request.data["h2_stream_id"], 1);
        assert_eq!(request.data["headers"]["content-type"], "application/json");

        let response = http
            .iter()
            .find(|event| event.data["message_type"] == "response")
            .expect("response event must be projected");
        assert_eq!(response.data["status_code"], 200);
        assert_eq!(response.data["body"], "{\"ok\":true}");
        assert_eq!(response.data["h2_stream_id"], 1);
        assert_eq!(response.data["content_type"], "application/json");

        // Raw bytes are still in the stream, byte-exact and marked as H2.
        let raw: Vec<&Event> = out.iter().filter(|event| event.source == "ssl").collect();
        assert!(!raw.is_empty());
        assert!(raw.iter().all(|event| event.data["transport"] == "h2"));
        assert!(raw.iter().all(|event| event.data.get("data").is_none()));
        assert!(raw.iter().all(|event| event.data.get("data_b64").is_some()));
        assert!(
            diag_codes(&out).is_empty(),
            "clean session must not emit diagnostics: {out:#?}"
        );
    }

    /// Two requests on one connection must stay paired by stream id, and the
    /// response bodies must not be mixed.
    #[tokio::test]
    async fn concurrent_streams_pair_by_stream_id() {
        let chunks = record_session(|send_request: h2::client::SendRequest<Bytes>| async move {
            let mut send_request = send_request;
            let mut handles = Vec::new();
            for (index, path) in ["/json", "/json"].into_iter().enumerate() {
                let request = http::Request::builder()
                    .method("GET")
                    .uri(format!("https://api.test{path}?n={index}"))
                    .body(())
                    .unwrap();
                let (response, _body) = send_request.send_request(request, true).unwrap();
                handles.push(tokio::spawn(async move {
                    let response = response.await.unwrap();
                    let mut body = response.into_body();
                    while let Some(chunk) = body.data().await {
                        let chunk = chunk.unwrap();
                        let _ = body.flow_control().release_capacity(chunk.len());
                    }
                }));
            }
            for handle in handles {
                handle.await.unwrap();
            }
        })
        .await;
        let out = run(recorded_events(chunks));
        let http = http_events(&out);
        let requests: Vec<&&Event> = http
            .iter()
            .filter(|event| event.data["message_type"] == "request")
            .collect();
        let responses: Vec<&&Event> = http
            .iter()
            .filter(|event| event.data["message_type"] == "response")
            .collect();
        assert_eq!(requests.len(), 2, "{out:#?}");
        assert_eq!(responses.len(), 2, "{out:#?}");
        for event in requests.iter().chain(responses.iter()) {
            assert!(event.data["h2_stream_id"].as_u64().unwrap() > 0);
        }
        let mut request_ids: Vec<u64> = requests
            .iter()
            .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
            .collect();
        let mut response_ids: Vec<u64> = responses
            .iter()
            .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
            .collect();
        request_ids.sort_unstable();
        response_ids.sort_unstable();
        assert_eq!(request_ids, response_ids, "pairing must be by stream id");
        assert!(response_ids.iter().all(|id| id % 2 == 1));
    }

    #[tokio::test]
    async fn sse_over_h2_hands_the_demultiplexed_stream_text_to_the_sse_shape() {
        let chunks = record_session(|send_request: h2::client::SendRequest<Bytes>| async move {
            let mut send_request = send_request;
            let request = http::Request::builder()
                .method("POST")
                .uri("https://api.test/sse")
                .body(())
                .unwrap();
            let (response, _body) = send_request.send_request(request, true).unwrap();
            let response = response.await.unwrap();
            let mut body = response.into_body();
            while let Some(chunk) = body.data().await {
                let chunk = chunk.unwrap();
                let _ = body.flow_control().release_capacity(chunk.len());
            }
        })
        .await;
        let out = run(recorded_events(chunks));
        let sse_chunks: Vec<&Event> = out
            .iter()
            .filter(|event| {
                event.source == "ssl"
                    && event.data.get("normalized_from").and_then(Value::as_str) == Some("http2")
            })
            .collect();
        assert!(!sse_chunks.is_empty(), "SSE DATA must be handed downstream");
        let assembled: String = sse_chunks
            .iter()
            .filter_map(|event| event.data["data"].as_str())
            .collect();
        assert!(assembled.contains("event: message_start"));
        assert!(assembled.contains("\"message_stop\""));
        assert!(
            sse_chunks
                .iter()
                .all(|event| event.data["direction"] == "server_to_client")
        );
        // The final response event says it is a stream, not a JSON body.
        let response = http_events(&out)
            .into_iter()
            .find(|event| event.data["message_type"] == "response")
            .expect("response metadata event");
        assert_eq!(response.data["sse"], true);
        assert_eq!(response.data["streaming"], true);
        assert!(response.data.get("body").is_none_or(Value::is_null));
    }

    #[tokio::test]
    async fn grpc_unary_reads_message_lengths_and_trailers() {
        let chunks = record_session(|send_request: h2::client::SendRequest<Bytes>| async move {
            let mut send_request = send_request;
            let request = http::Request::builder()
                .method("POST")
                .uri("https://api.test/grpc")
                .header("content-type", "application/grpc+proto")
                .body(())
                .unwrap();
            let (response, mut send_body) = send_request.send_request(request, false).unwrap();
            let mut message = vec![0u8];
            message.extend_from_slice(&3u32.to_be_bytes());
            message.extend_from_slice(b"abc");
            send_body.send_data(Bytes::from(message), true).unwrap();
            let response = response.await.unwrap();
            let mut body = response.into_body();
            while let Some(chunk) = body.data().await {
                let chunk = chunk.unwrap();
                let _ = body.flow_control().release_capacity(chunk.len());
            }
            let trailers = body.trailers().await.unwrap().unwrap();
            assert_eq!(trailers.get("grpc-status").unwrap(), "0");
        })
        .await;
        let out = run(recorded_events(chunks));
        let request = http_events(&out)
            .into_iter()
            .find(|event| event.data["message_type"] == "request")
            .expect("grpc request event");
        assert_eq!(request.data["grpc"], true);
        assert_eq!(request.data["grpc_message_count"], 1);
        assert_eq!(request.data["grpc_message_lengths"], json!([3]));

        let response = http_events(&out)
            .into_iter()
            .find(|event| event.data["message_type"] == "response")
            .expect("grpc response event");
        assert_eq!(response.data["grpc"], true);
        assert_eq!(response.data["grpc_status"], 0);
        assert_eq!(response.data["grpc_message"], "ok");
        assert_eq!(response.data["grpc_message_count"], 1);
        assert_eq!(response.data["grpc_message_lengths"], json!([5]));
        assert_eq!(response.data["h2_trailers"]["grpc-status"], "0");
        // Metadata only: no protobuf body is retained.
        assert!(response.data.get("body").is_none_or(Value::is_null));
    }

    #[tokio::test]
    async fn h1_traffic_is_passed_through_and_never_classified_as_h2() {
        let h1 = b"POST /v1/messages HTTP/1.1\r\nHost: api.test\r\nContent-Length: 2\r\n\r\n{}";
        let events = vec![
            write_event(1, 55, h1),
            read_event(1, 55, b"HTTP/1.1 200 OK\r\n\r\n{}"),
        ];
        let out = run(events);
        assert!(
            out.iter()
                .all(|event| event.data.get("transport").is_none()),
            "H1 must not be marked as h2: {out:#?}"
        );
        assert!(http_events(&out).is_empty());
    }

    fn sequential_request_script(
        requests: usize,
    ) -> impl FnOnce(h2::client::SendRequest<Bytes>) -> Pin<Box<dyn Future<Output = ()> + Send>>
    {
        move |send_request| {
            Box::pin(async move {
                let mut send_request = send_request;
                for _ in 0..requests {
                    let request = http::Request::builder()
                        .method("GET")
                        .uri("https://api.test/json")
                        .body(())
                        .unwrap();
                    let (response, _body) = send_request.send_request(request, true).unwrap();
                    let response = response.await.expect("response");
                    let mut recv = response.into_body();
                    while let Some(chunk) = recv.data().await {
                        let chunk = chunk.unwrap();
                        let _ = recv.flow_control().release_capacity(chunk.len());
                    }
                }
            }) as Pin<Box<dyn Future<Output = ()> + Send>>
        }
    }

    fn shadow_client_streams(state: &Http2State) -> Option<usize> {
        state
            .connections
            .get(&(7, 9001))
            .and_then(|conn| conn.client.as_ref())
            .map(|client| client.streams.len())
    }

    /// Regression for the old 100-cumulative-stream cap: a single long-lived H2
    /// connection must keep pairing responses past 100 sequential requests.
    #[tokio::test]
    async fn long_connection_pairs_more_than_one_hundred_sequential_requests() {
        const REQUESTS: usize = 130;
        let chunks = record_session(sequential_request_script(REQUESTS)).await;
        let events = recorded_events(chunks);

        let mut state = Http2State::new(Http2Limits::default());
        let mut out = Vec::new();
        let mut peak_shadow_streams = 0usize;
        for event in events {
            out.extend(state.push_event(event));
            if let Some(open) = shadow_client_streams(&state) {
                peak_shadow_streams = peak_shadow_streams.max(open);
            }
        }
        let shadow_streams_at_end = shadow_client_streams(&state);
        out.extend(state.flush());

        let http = http_events(&out);
        let requests = http
            .iter()
            .filter(|event| event.data["message_type"] == "request")
            .count();
        let mut response_ids: Vec<u64> = http
            .iter()
            .filter(|event| event.data["message_type"] == "response")
            .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
            .collect();
        response_ids.sort_unstable();
        assert_eq!(requests, REQUESTS, "every request must be projected");
        assert_eq!(
            response_ids,
            (0..REQUESTS)
                .map(|index| (index * 2 + 1) as u64)
                .collect::<Vec<_>>(),
            "every sequential response must pair to its stream id"
        );
        // No silent stall and no unbounded map growth.
        assert!(
            peak_shadow_streams <= 8,
            "shadow stream map must stay bounded, peaked at {peak_shadow_streams}"
        );
        assert_eq!(
            shadow_streams_at_end,
            Some(0),
            "completed response slots must be released"
        );
        let codes = diag_codes(&out);
        for forbidden in [
            "connection_error",
            "stream_preopen_limit",
            "stream_preopen_cumulative_limit",
            "shadow_stream_evicted",
        ] {
            assert!(
                !codes.iter().any(|code| code == forbidden),
                "clean long connection emitted {forbidden}: {codes:?}"
            );
        }
    }

    /// Every third request is reset by the client. The dummy response shadow
    /// slot must be released on the peer RST so later sequential requests still
    /// pair, instead of leaking the server's concurrent-stream budget.
    #[tokio::test]
    async fn peer_resets_release_shadow_stream_slots() {
        const TOTAL: usize = 60;
        let chunks = record_session(|send_request| async move {
            let mut send_request = send_request;
            for index in 0..TOTAL {
                let request = http::Request::builder()
                    .method("GET")
                    .uri("https://api.test/json")
                    .body(())
                    .unwrap();
                let (response, mut body) = send_request.send_request(request, true).unwrap();
                if index % 3 == 0 {
                    body.send_reset(h2::Reason::CANCEL);
                    let _ = response.await;
                } else {
                    let response = response.await.expect("response");
                    let mut recv = response.into_body();
                    while let Some(chunk) = recv.data().await {
                        let chunk = chunk.unwrap();
                        let _ = recv.flow_control().release_capacity(chunk.len());
                    }
                }
            }
            // Let the client connection flush the reset frames into the journal.
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        })
        .await;
        let events = recorded_events(chunks);

        let mut state = Http2State::new(Http2Limits::default());
        let mut out = Vec::new();
        let mut peak_shadow_streams = 0usize;
        for event in events {
            out.extend(state.push_event(event));
            if let Some(open) = shadow_client_streams(&state) {
                peak_shadow_streams = peak_shadow_streams.max(open);
            }
        }
        let shadow_streams_at_end = shadow_client_streams(&state);
        out.extend(state.flush());

        let http = http_events(&out);
        let last_id = (TOTAL * 2 - 1) as u64;
        assert!(
            http.iter()
                .any(|event| event.data["message_type"] == "request"
                    && event.data["h2_stream_id"] == last_id),
            "the last request must still be projected"
        );
        assert!(
            http.iter()
                .any(|event| event.data["message_type"] == "response"
                    && event.data["h2_stream_id"] == last_id),
            "a response after the resets must still pair to its stream id"
        );
        let codes = diag_codes(&out);
        assert!(
            codes.iter().any(|code| code == "rst_stream"),
            "peer resets must be diagnosed: {codes:?}"
        );
        assert!(
            !codes.iter().any(|code| code == "connection_error"),
            "resets must not kill the response shadow: {codes:?}"
        );
        assert!(
            peak_shadow_streams <= 8,
            "reset slots must be released promptly, peaked at {peak_shadow_streams}"
        );
        assert_eq!(
            shadow_streams_at_end,
            Some(0),
            "reset/completed response slots must be released"
        );
    }

    /// The open dummy-stream map is bounded and eviction is diagnosed, not
    /// silent; closing a slot frees it for reuse.
    #[test]
    fn shadow_stream_map_eviction_is_bounded_and_diagnosed() {
        let limits = Http2Limits {
            max_open_shadow_streams: 2,
            max_preopened_streams: 16,
            ..Http2Limits::default()
        };
        let mut shadow = ClientShadow::new(ShadowIo::new(), &limits);
        let mut facts = Vec::new();
        shadow.ensure_streams(6, &mut facts);
        assert_eq!(shadow.opened, 6, "cumulative pre-open must continue");
        assert_eq!(shadow.streams.len(), 2, "map must stay bounded");
        let evictions = facts
            .iter()
            .filter(|fact| {
                matches!(&fact.body, FactBody::Limit { code, .. } if *code == "shadow_stream_evicted")
            })
            .count();
        assert_eq!(evictions, 6 - 2, "each eviction must be diagnosed");

        let released = *shadow.streams.keys().next().expect("a slot exists");
        shadow.peer_stream_closed(released);
        assert_eq!(shadow.streams.len(), 1, "peer close releases the slot");

        // A reset for a not-yet-allocated id is remembered, not lost.
        shadow.peer_stream_closed(15);
        assert!(shadow.pending_peer_resets.contains(&15));
        assert!(shadow.pending_peer_resets.len() <= MAX_PENDING_PEER_RESETS);
    }

    /// A remembered peer reset must cancel the dummy slot the moment it is
    /// allocated, so it never occupies the server's concurrency budget.
    #[test]
    fn remembered_peer_reset_is_cancelled_when_the_slot_opens() {
        let limits = Http2Limits::default();
        let mut shadow = ClientShadow::new(ShadowIo::new(), &limits);
        shadow.peer_stream_closed(3);
        assert_eq!(shadow.pending_peer_resets, VecDeque::from(vec![3]));

        let mut facts = Vec::new();
        shadow.ensure_streams(2, &mut facts);
        assert_eq!(shadow.opened, 2);
        assert!(
            !shadow.streams.contains_key(&3),
            "reset slot must be cancelled"
        );
        assert!(shadow.streams.contains_key(&1));
        assert_eq!(shadow.streams.len(), 1);
        assert!(shadow.pending_peer_resets.is_empty());
    }

    /// Real G1 capture: the peer reset a stream ~300 ms after its request body
    /// ended. The shadow server must keep observing the stream after the request
    /// stream is "finished", otherwise a real RST_STREAM is silently lost and
    /// reported as an unterminated stream.
    #[tokio::test]
    async fn delayed_peer_reset_after_request_end_is_observed() {
        let chunks = record_session(|send_request| async move {
            let mut send_request = send_request;
            let request = http::Request::builder()
                .method("GET")
                .uri("https://api.test/slow")
                .body(())
                .unwrap();
            let (response, mut body) = send_request.send_request(request, true).unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
            body.send_reset(h2::Reason::CANCEL);
            let _ = response.await;
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        })
        .await;
        let out = run(recorded_events(chunks));
        let codes = diag_codes(&out);
        assert!(
            codes.iter().any(|code| code == "rst_stream"),
            "delayed peer RST_STREAM must be observed: {codes:?}"
        );
        assert!(
            !codes.iter().any(|code| code == "stream_unterminated"),
            "observed reset stream must not be reported as unterminated: {codes:?}"
        );
        let summary = out
            .iter()
            .find(|event| event.data["event"] == "HTTP2_CONNECTION_SUMMARY")
            .expect("connection summary");
        assert_eq!(summary.data["stream_resets"], 1);
        assert_eq!(summary.data["connection_errors"], 0);
    }

    /// The completed-request RST observers are bounded and eviction is reported
    /// once with an exact count, never silently.
    #[tokio::test]
    async fn reset_observer_bound_is_diagnosed() {
        let chunks = record_session(sequential_request_script(5)).await;
        let mut state = Http2State::new(Http2Limits {
            max_reset_observers: 2,
            ..Http2Limits::default()
        });
        let mut out = Vec::new();
        for event in recorded_events(chunks) {
            out.extend(state.push_event(event));
        }
        out.extend(state.flush());
        let evicted: Vec<&Event> = out
            .iter()
            .filter(|event| {
                event.data.get("code").and_then(Value::as_str) == Some("reset_observer_evicted")
            })
            .collect();
        assert_eq!(evicted.len(), 1, "eviction must be reported exactly once");
        let detail = evicted[0].data["detail"].as_str().unwrap_or("");
        assert!(
            detail.contains("3 completed request stream(s)"),
            "eviction count must be exact: {detail}"
        );
    }

    fn goaway_frame(last_stream_id: u32, error_code: u32) -> Vec<u8> {
        // length=8, type=GOAWAY(7), flags=0, stream 0, then last-stream-id + code
        let mut frame = vec![0u8, 0, 8, 7, 0, 0, 0, 0, 0];
        frame.extend_from_slice(&last_stream_id.to_be_bytes());
        frame.extend_from_slice(&error_code.to_be_bytes());
        frame
    }

    /// Real G1 capture: one SSL_read returned the server SETTINGS and six
    /// response HEADERS together. The shadow client is created by that same
    /// chunk, so the pre-open target must be set before its first feed or h2
    /// rejects the response HEADERS with PROTOCOL_ERROR.
    #[tokio::test]
    async fn coalesced_first_server_chunk_still_pairs_responses() {
        let chunks = record_session(single_request_script).await;
        let mut client_to_server = Vec::new();
        let mut server_to_client = Vec::new();
        for (direction, bytes) in chunks {
            match direction {
                Direction::ClientToServer => client_to_server.push(bytes),
                Direction::ServerToClient => server_to_client.extend_from_slice(&bytes),
            }
        }
        let mut events: Vec<Event> = client_to_server
            .into_iter()
            .enumerate()
            .map(|(index, bytes)| ssl_event("WRITE/SEND", 7, 9001, 3, index as u64 + 1, &bytes))
            .collect();
        events.push(ssl_event(
            "READ/RECV",
            7,
            9001,
            3,
            events.len() as u64 + 1,
            &server_to_client,
        ));

        let out = run(events);
        let codes = diag_codes(&out);
        assert!(
            !codes.iter().any(|code| code == "connection_error"),
            "coalesced SETTINGS+response read must not kill the shadow: {codes:?}"
        );
        let http = http_events(&out);
        assert!(
            http.iter()
                .any(|event| event.data["message_type"] == "request"),
            "request facts missing: {out:#?}"
        );
        assert!(
            http.iter()
                .any(|event| event.data["message_type"] == "response"
                    && event.data["status_code"] == 200),
            "response fact missing after coalesced first read: {out:#?}"
        );
    }

    /// Real captures show the server's graceful GOAWAY arriving before the TLS
    /// socket closes. That is normal connection completion, not capture loss;
    /// it must not be reported as a `connection_error` diagnostic.
    #[tokio::test]
    async fn graceful_goaway_is_not_a_connection_error() {
        let chunks = record_session(single_request_script).await;
        let mut events = recorded_events(chunks);
        events.push(ssl_event(
            "READ/RECV",
            7,
            9001,
            3,
            9_000,
            &goaway_frame(1, 0),
        ));
        let out = run(events);
        let codes = diag_codes(&out);
        assert!(
            !codes.iter().any(|code| code == "connection_error"),
            "graceful GOAWAY must not be diagnosed as a connection error: {codes:?}"
        );
        let summary = out
            .iter()
            .find(|event| event.data["event"] == "HTTP2_CONNECTION_SUMMARY")
            .expect("connection summary");
        assert_eq!(summary.data["connection_errors"], 0);
        assert!(
            http_events(&out)
                .iter()
                .any(|event| event.data["message_type"] == "response"),
            "facts before GOAWAY must still be projected"
        );
    }

    /// Exercise the public `Analyzer` entry point (state construction + flush)
    /// so the analyzer itself is covered, not only the inner state machine.
    #[tokio::test]
    async fn analyzer_trait_processes_and_flushes() {
        let mut parser = Http2Parser::new();
        let input = futures::stream::iter(vec![write_event(
            1,
            77,
            b"POST /x HTTP/1.1\r\nHost: h\r\n\r\n",
        )]);
        let output = parser.process(Box::pin(input)).await.unwrap();
        let events: Vec<Event> = output.collect().await;
        assert!(events.iter().any(|event| event.source == "ssl"));
        assert_eq!(parser.name(), "HTTP2Parser");
    }

    #[test]
    fn hostile_frames_do_not_panic_and_emit_diagnostics() {
        let mut preface = Vec::from(H2_PREFACE);
        // SETTINGS frame, then a HEADERS frame with a bogus stream id 0.
        preface.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 0, 0]);
        preface.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0]);
        let out = run(vec![
            write_event(1, 1, &preface),
            write_event(1, 1, &[0xff; 32]),
        ]);
        assert!(
            !diag_codes(&out).is_empty(),
            "hostile frames must be diagnosed: {out:#?}"
        );
        // Raw captures are preserved.
        assert!(out.iter().any(|event| event.source == "ssl"));
    }

    #[test]
    fn oversized_frame_is_not_claimed_as_h2() {
        // Frame length 0xFFFFFF (over the spec limit for classification).
        assert!(!looks_like_http2_start(&[
            0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 1
        ]));
        assert!(looks_like_http2_start(H2_PREFACE));
        assert!(looks_like_http2_start(b"PRI * HT"));
        assert!(!looks_like_http2_start(b"POST / HTTP/1.1\r\n"));
    }

    #[test]
    fn split_frames_reassemble_across_event_boundaries() {
        let mut preface = Vec::from(H2_PREFACE);
        preface.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 0, 0]);
        let mut events = vec![write_event(1, 1, &preface)];
        // A split SETTINGS ACK then a split GOAWAY frame header is not meaningful,
        // but feeding it in single bytes must never panic or hang.
        for byte in [0u8, 0, 0, 4, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0] {
            events.push(write_event(1, 1, &[byte]));
        }
        let out = run(events);
        assert!(out.iter().any(|event| event.source == "ssl"));
    }

    #[test]
    fn empty_and_malformed_transport_events_pass_through() {
        let mut event = read_event(1, 1, b"");
        event.data["buf_size"] = json!(10);
        let out = run(vec![event]);
        assert!(out.iter().all(|event| event.source != "http2"));
    }
}
