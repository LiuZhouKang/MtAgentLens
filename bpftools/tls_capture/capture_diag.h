/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/*
 * Capture capability accounting and CAPTURE_HEALTH diagnostics.
 *
 * The collector turns every JSON object a helper prints on stderr into
 * `health.sources.<kind>:<pid>.diagnostics.<event>`, so this module only
 * extends the *existing* TLS_CAPTURE_PROBES / TLS_CAPTURE_ERROR /
 * TLS_RINGBUF_STATS objects. No new event type and no new daemon.
 *
 * The one job here is attribution: an attached-but-empty capture must say why.
 * The five causes the task names map to:
 *
 *   (a) unhooked API        -> api.<name>.state = symbol_missing/unhookable
 *                              + capabilities.gaps[]
 *   (b) fingerprint mismatch-> fingerprint.status = guard_mismatch/unknown_build
 *   (c) QUIC/HTTP3          -> capabilities.quic.* + zero_event possible cause
 *   (d) no traffic          -> zero_event_diagnosis.kind = no_traffic
 *   (e) permission/symbol   -> reason_class = permission_denied/symbol_missing
 *
 * Nothing here claims a capture the hooks cannot prove.
 */
#ifndef __CAPTURE_DIAG_H
#define __CAPTURE_DIAG_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

/* tls_capture.h uses the kernel-style __u32/__u64 aliases (shared with the
 * BPF program); user-space translation units get them from linux/types.h. */
#include <linux/types.h>

#include "tls_capture.h"
#include "tls_fingerprint.h"

#define CAPTURE_DIAG_MAX_GAPS 6

enum tls_api_slot {
	TLS_API_SSL_WRITE = 0,
	TLS_API_SSL_READ,
	TLS_API_SSL_WRITE_EX,
	TLS_API_SSL_READ_EX,
	TLS_API_SSL_WRITE_EX2,
	TLS_API_SSL_SENDFILE,
	TLS_API_SSL_HANDSHAKE,
	TLS_API_GNUTLS,
	TLS_API_NSS,
	TLS_API_SLOT_COUNT
};

enum tls_api_state {
	TLS_API_NOT_ATTEMPTED = 0,
	TLS_API_ATTACHED,
	TLS_API_SYMBOL_MISSING,
	TLS_API_PERMISSION_DENIED,
	TLS_API_ATTACH_FAILED,
	TLS_API_UNHOOKABLE,
	TLS_API_DISABLED,
};

struct tls_api_cap {
	const char *name;
	const char *kind; /* write|read|handshake|sendfile|library */
	bool required_for_core;
	enum tls_api_state state;
	char detail[96];
};

enum tls_attach_failure_class {
	TLS_ATTACH_OK = 0,
	TLS_ATTACH_NO_PROBE,
	TLS_ATTACH_SYMBOL_MISSING,
	TLS_ATTACH_PERMISSION,
	TLS_ATTACH_FINGERPRINT_MISMATCH,
	TLS_ATTACH_UNKNOWN_BUILD,
	TLS_ATTACH_REGISTRY_ERROR,
	TLS_ATTACH_TARGET_UNRESOLVED,
};

struct capture_gap {
	const char *api;
	const char *kind;
	bool plaintext_capturable;
	char detail[160];
};

struct capture_caps {
	struct tls_api_cap apis[TLS_API_SLOT_COUNT];
	size_t api_count;

	int attached_probes;
	int attach_failures;
	bool core_read;
	bool core_write;
	const char *core_read_source;
	const char *core_write_source;

	bool target_resolved;
	char target_path[512];
	bool target_symbol_attach;
	/* Guarded byte-pattern family that produced a heuristic attach (no
	 * registry identity match). Reported as confidence=observed, never
	 * "verified". */
	const char *pattern_family;
	const char *pattern_version;
	const char *pattern_evidence;
	enum tls_fp_confidence pattern_confidence;
	struct tls_fp_identity identity;
	bool identity_known;
	struct tls_fp_resolve fp;
	bool fp_resolved;
	bool registry_external;

	char openssl_version[96];
	bool openssl_version_found;
	bool ssl_sendfile_present;
	bool ssl_sendfile_hooked;
	bool quic_write_ex2_attached;

	/* BPF api_calls counters + user-space event counts. */
	uint64_t api_calls[TLS_COUNTER_MAX];
	bool counters_seen;
	uint64_t events_emitted;
	uint64_t events_write;
	uint64_t events_read;
	uint64_t events_handshake;
	uint64_t dropped_total;
	uint64_t ringbuf_full_dropped;
	uint64_t state_map_dropped;

	struct capture_gap gaps[CAPTURE_DIAG_MAX_GAPS];
	size_t gap_count;

	enum tls_attach_failure_class failure_class;
	char failure_detail[192];
};

void capture_caps_init(struct capture_caps *caps);
struct tls_api_cap *capture_caps_api(struct capture_caps *caps,
				     enum tls_api_slot slot);
void capture_caps_set_api(struct capture_caps *caps, enum tls_api_slot slot,
			  enum tls_api_state state, const char *detail);
void capture_caps_add_gap(struct capture_caps *caps, const char *api,
			  const char *kind, bool plaintext_capturable,
			  const char *detail);

/* True only when both plaintext directions are hooked and no present-but-
 * unprobeable core API is known. Gaps are listed separately, never hidden. */
bool capture_caps_complete(const struct capture_caps *caps);

/* Kind of "attached but zero events" attribution. */
const char *capture_diag_zero_event_kind(const struct capture_caps *caps);
const char *capture_diag_api_state_name(enum tls_api_state state);
const char *capture_diag_failure_class_name(enum tls_attach_failure_class cls);

/* JSON emitters. Each writes one complete newline-terminated JSON object. */
void capture_diag_fprint_probes(FILE *out, const struct capture_caps *caps);
void capture_diag_fprint_error(FILE *out, const struct capture_caps *caps);
void capture_diag_fprint_stats(FILE *out, const struct capture_caps *caps);

#endif /* __CAPTURE_DIAG_H */
