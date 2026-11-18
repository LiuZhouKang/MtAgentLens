# Third-party notices

## agtap

The OpenAI Responses and Gemini wire-format handling in
`collector/src/responsibility/evidence/intent_extractor/providers.rs` was developed with
reference to `agtap/src/providers/openai_responses.rs` and
`agtap/src/providers/gemini.rs` from
[zhebrak/agtap](https://github.com/zhebrak/agtap), commit
`935410008d5d4c20fd92a07347a74d93e161998f`.

The protocol metadata implementation in
`collector/src/framework/analyzers/call_observation/` also uses the provider
and MCP framing behavior in that pinned source as a reference.

Upstream license:

MIT License

Copyright (c) 2026 Alex Zhebrak

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## AgentSight

The static BoringSSL byte-pattern offset detection in
`bpftools/tls_capture/tls_capture.c` was developed with reference to
`bpf/sslsniff.c` from [eunomia-bpf/agentsight](https://github.com/eunomia-bpf/agentsight),
commit `c1574366122a90c451bca6a84713e28813ab95e2`. The Bun 1.4 `SSL_peek`
pattern, QUIC-check validation, full-file LTO fallback and target-resolution
behavior are MtAgentLens adaptations; the upstream prologue-scanning approach
and the Bun 1.3 pattern table originate there.

Upstream licensing is mixed: the repository root LICENSE is MIT, but the
referenced files carry an explicit per-file
`SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause)` header
(`bpf/sslsniff.c`, `bpf/codex_offsets.h`). MtAgentLens relies on the
**BSD-2-Clause** option of that dual license for the adapted ideas; it does not
link or distribute LGPL code. The per-file copyright notices follow.

`bpf/sslsniff.c`:
Copyright (c) 2023 Yusheng Zheng. Based on sslsniff from BCC by
Adrian Lopez & Mark Drayton.

BSD 2-Clause License

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

Other AgentSight files are MIT (root LICENSE, Copyright (c) 2026 eunomia-bpf
org.). The 2026-11-15 fingerprint/ELF/SHA-256 registry in this repository is a
from-spec reimplementation and does not copy those files.

## ratatui

The terminal dashboard (`collector/src/tui.rs`) uses
[ratatui](https://github.com/ratatui/ratatui) 0.29 (MIT) for layout, tables,
styling and terminal rendering.

MIT License

Copyright (c) 2016-2022 Florian Dehau
Copyright (c) 2023-2025 The Ratatui Developers

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## crossterm

[ratatui](https://github.com/ratatui/ratatui) uses
[crossterm](https://github.com/crossterm-rs/crossterm) 0.28 (MIT) for terminal
input, raw mode and alternate-screen lifecycle.

MIT License

Copyright (c) 2015-2023 Timon Post and contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Agent Prism

The `/sessions` Trace tab vendors React trace-viewer components from
[evilmartians/agent-prism](https://github.com/evilmartians/agent-prism)
(MIT, commit `4fd371b5e4f25acd04278e94a0d4b21e543eb42c`) and adapts them to the MtAgentLens telemetry projection. The vendored
files retain the upstream component structure; local changes are limited to
theme integration and an explicit unknown-duration label.

MIT License

Copyright 2025 Evil Martians, Yuri Mikhin, Ivan Eltsov, Gleb Stroganov,
Kirill Yakovenko

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## DeepSeek Harness (DSH) — semantic reference

The Trajectory/Stats/Inspector information architecture and statistic naming in
`collector/src/tui.rs` and the `/sessions` workbench were designed with
reference to the MIT-licensed DSH packages
`@deepseek-ai/dsh-client-ui-trajectory`, `@deepseek-ai/dsh-experimental-client-ui-stats`,
`@deepseek-ai/dsh-experimental-session-inspector` and `@deepseek-ai/dsh-session-stats`
(version `0.2.2-rc.1`). No DSH runtime, Cordis dependency or bundled JavaScript
is imported: MtAgentLens implements its own OTel-shaped telemetry projection and
renders it with React/ratatui; the DSH packages are cited as design semantics
(request/step ledgers, `—` for unknown, explicit denominators), not as copied
source. Statistics are request-based, not turn-based.

MIT License

Copyright (c) 2026 DeepSeek

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## AgentSight — session ranking reference

The TUI session-ranking columns/ordering and the `/sessions` session rail were
designed with reference to the session ranking in
[eunomia-bpf/agentsight](https://github.com/eunomia-bpf/agentsight) (MIT).
MtAgentLens computes its own rankings from the single telemetry projection; no
AgentSight source is vendored for this feature.

## OpenTelemetry GenAI semantic conventions — semantic reference

`collector/src/telemetry/{otlp.rs,attributes.rs}`,
`docs/contracts/telemetry-attributes.md` and `collector/tests/fixtures/otlp/**`
reference the attribute names, requirement levels and wire shape of
[open-telemetry/semantic-conventions-genai](https://github.com/open-telemetry/semantic-conventions-genai)
pinned at commit `e6658f14c9d9ea0760825f029cb82e7673f48fab` (2026-11-06; the
repository has no tags and the conventions remain `Development`), plus the
stable external names from `open-telemetry/semantic-conventions` v1.45.0.
Apache-2.0. No upstream code is copied; the project does not claim OpenTelemetry
GenAI compatibility.

## OpenTelemetry OTLP specification 1.11.1 — wire reference

OTLP/HTTP JSON export/import follows the OTLP 1.11.1 specification (Apache-2.0):
lowerCamelCase JSON, integer enum values, nanosecond strings and `arrayValue`
for repeated attributes. No specification code is copied.

## OpenInference semantic conventions — non-claim reference

`@arizeai/openinference-semantic-conventions` 2.17.0 / PyPI
`openinference-semantic-conventions` 0.1.44 (spec commit
`7f295ae26cff766ee6057b50561ce6fa285d2222`, Apache-2.0) is cited only to
document an explicit non-claim: MtAgentLens does not emit
`openinference.*` fields and has no OpenInference adapter contract test.
No code copied.

## Langfuse — price-book data shape reference

The price book data shape (`Model` / `Price` / `PricingTier`: `usage_type`,
integer amounts, priority/conditions, `start_date`) in `prices/pricing.toml` and
`collector/src/telemetry/pricing.rs` was designed with reference to
[langfuse/langfuse](https://github.com/langfuse/langfuse) v4.80.0 (MIT except
`ee/`). No Langfuse code, schema files, database or runtime dependency is
copied or required.

## h2

The passive HTTP/2 shadow parser in `collector/src/framework/analyzers/http2.rs`
(ADR-0024) uses the `h2` crate 0.4.20 (MIT,
https://github.com/hyperium/h2). h2 provides the HTTP/2 frame validation, HPACK
(including Huffman coding and the dynamic table), CONTINUATION assembly and
stream-id state machine for the shadow connection; its public API exposes no
frame parser, so no upstream frame code was copied or reimplemented. Captured
plaintext is fed through a private in-memory pipe to `h2::server` /
`h2::client`; all shadow outbound bytes are discarded and the real connection
is never written. Upstream license: Copyright (c) 2017 h2 authors, MIT
("Permission is hereby granted, free of charge, ..." / "THE SOFTWARE IS PROVIDED
'AS IS', WITHOUT WARRANTY OF ANY KIND"), as shipped in the crates.io
`h2-0.4.20/LICENSE`.

## httparse

The HTTP/1.x start-line and header parser in
`collector/src/framework/analyzers/http_parser.rs` uses the `httparse` crate
1.10.1 (MIT OR Apache-2.0, https://github.com/seanmonstar/httparse). It replaces
the previous hand-rolled `\r\n` line splitting and keeps the HTTP event shape
unchanged. Upstream license: Copyright (c) 2015-2025 Sean McArthur, MIT
(`httparse-1.10.1/LICENSE-MIT`) or Apache License 2.0
(`httparse-1.10.1/LICENSE-APACHE`).

## tui-big-text

The launch wordmark in `collector/src/tui.rs` uses the `tui-big-text` crate
0.7.1 (MIT OR Apache-2.0, https://github.com/joshka/tui-widgets,
copyright (c) Joshka and contributors). It renders the 8x8 `font8x8` glyphs
through a ratatui widget; no upstream source code was copied into this
repository. The crate's own dependency `font8x8` is likewise MIT/Apache-2.0 and
is used only through `tui-big-text`'s public `BigText` API.

Upstream license: MIT OR Apache-2.0, as shipped in the crates.io
`tui-big-text-0.7.1` package metadata (`license = "MIT OR Apache-2.0"`).

## mimalloc

The optional `mimalloc` feature in `collector/Cargo.toml` uses
`mimalloc 0.1.52` and `libmimalloc-sys 0.1.49` as an alternative global
allocator. It is **off by default**; builds opt in with
`cargo build --features mimalloc`. The feature was added after an A/B on a
1M-event mixed run (see `docs/research/2026-11-16-realtime-slo.md` §14).

Upstream license (MIT):

Copyright (c) 2018-2025 Microsoft Corporation, Daan Leijen

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
