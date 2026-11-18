/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/*
 * Capture capability accounting and anomaly attribution.
 * See capture_diag.h for the design contract.
 */
#include <string.h>

#include "capture_diag.h"
#include "json_escape.h"

static const char *const api_names[TLS_API_SLOT_COUNT] = {
	[TLS_API_SSL_WRITE] = "SSL_write",
	[TLS_API_SSL_READ] = "SSL_read",
	[TLS_API_SSL_WRITE_EX] = "SSL_write_ex",
	[TLS_API_SSL_READ_EX] = "SSL_read_ex",
	[TLS_API_SSL_WRITE_EX2] = "SSL_write_ex2",
	[TLS_API_SSL_SENDFILE] = "SSL_sendfile",
	[TLS_API_SSL_HANDSHAKE] = "SSL_do_handshake",
	[TLS_API_GNUTLS] = "gnutls_record_send/recv",
	[TLS_API_NSS] = "NSS PR_Read/PR_Write",
};

static const char *const api_kinds[TLS_API_SLOT_COUNT] = {
	[TLS_API_SSL_WRITE] = "write",
	[TLS_API_SSL_READ] = "read",
	[TLS_API_SSL_WRITE_EX] = "write",
	[TLS_API_SSL_READ_EX] = "read",
	[TLS_API_SSL_WRITE_EX2] = "write",
	[TLS_API_SSL_SENDFILE] = "sendfile",
	[TLS_API_SSL_HANDSHAKE] = "handshake",
	[TLS_API_GNUTLS] = "library",
	[TLS_API_NSS] = "library",
};

static const bool api_required[TLS_API_SLOT_COUNT] = {
	[TLS_API_SSL_WRITE] = true,
	[TLS_API_SSL_READ] = true,
	[TLS_API_SSL_WRITE_EX] = false,
	[TLS_API_SSL_READ_EX] = false,
	[TLS_API_SSL_WRITE_EX2] = false,
	[TLS_API_SSL_SENDFILE] = false,
	[TLS_API_SSL_HANDSHAKE] = false,
	[TLS_API_GNUTLS] = false,
	[TLS_API_NSS] = false,
};

static const char *const counter_names[TLS_COUNTER_MAX] = {
	[TLS_COUNTER_WRITE] = "SSL_write",
	[TLS_COUNTER_READ] = "SSL_read",
	[TLS_COUNTER_WRITE_EX] = "SSL_write_ex",
	[TLS_COUNTER_READ_EX] = "SSL_read_ex",
	[TLS_COUNTER_WRITE_EX2] = "SSL_write_ex2",
	[TLS_COUNTER_WRITE_EX2_FLAGGED] = "SSL_write_ex2_flagged",
	[TLS_COUNTER_SENDFILE] = "SSL_sendfile",
	[TLS_COUNTER_HANDSHAKE] = "SSL_do_handshake",
};

void capture_caps_init(struct capture_caps *caps)
{
	size_t i;

	memset(caps, 0, sizeof(*caps));
	caps->api_count = TLS_API_SLOT_COUNT;
	for (i = 0; i < TLS_API_SLOT_COUNT; i++) {
		caps->apis[i].name = api_names[i];
		caps->apis[i].kind = api_kinds[i];
		caps->apis[i].required_for_core = api_required[i];
		caps->apis[i].state = TLS_API_NOT_ATTEMPTED;
		caps->apis[i].detail[0] = '\0';
	}
	caps->failure_class = TLS_ATTACH_OK;
}

struct tls_api_cap *capture_caps_api(struct capture_caps *caps,
				     enum tls_api_slot slot)
{
	if (!caps || slot < 0 || slot >= TLS_API_SLOT_COUNT)
		return NULL;
	return &caps->apis[slot];
}

void capture_caps_set_api(struct capture_caps *caps, enum tls_api_slot slot,
			  enum tls_api_state state, const char *detail)
{
	struct tls_api_cap *cap = capture_caps_api(caps, slot);

	if (!cap)
		return;
	cap->state = state;
	if (detail)
		snprintf(cap->detail, sizeof(cap->detail), "%s", detail);
	else
		cap->detail[0] = '\0';
}

void capture_caps_add_gap(struct capture_caps *caps, const char *api,
			  const char *kind, bool plaintext_capturable,
			  const char *detail)
{
	struct capture_gap *gap;

	if (!caps || caps->gap_count >= CAPTURE_DIAG_MAX_GAPS)
		return;
	gap = &caps->gaps[caps->gap_count++];
	gap->api = api;
	gap->kind = kind;
	gap->plaintext_capturable = plaintext_capturable;
	snprintf(gap->detail, sizeof(gap->detail), "%s", detail ? detail : "");
}

const char *capture_diag_api_state_name(enum tls_api_state state)
{
	switch (state) {
	case TLS_API_ATTACHED:
		return "attached";
	case TLS_API_SYMBOL_MISSING:
		return "symbol_missing";
	case TLS_API_PERMISSION_DENIED:
		return "permission_denied";
	case TLS_API_ATTACH_FAILED:
		return "attach_failed";
	case TLS_API_UNHOOKABLE:
		return "unhookable";
	case TLS_API_DISABLED:
		return "disabled";
	case TLS_API_NOT_ATTEMPTED:
		break;
	}
	return "not_attempted";
}

const char *capture_diag_failure_class_name(enum tls_attach_failure_class cls)
{
	switch (cls) {
	case TLS_ATTACH_OK:
		return "ok";
	case TLS_ATTACH_NO_PROBE:
		return "no_probe_attached";
	case TLS_ATTACH_SYMBOL_MISSING:
		return "symbol_missing";
	case TLS_ATTACH_PERMISSION:
		return "permission_denied";
	case TLS_ATTACH_FINGERPRINT_MISMATCH:
		return "fingerprint_mismatch";
	case TLS_ATTACH_UNKNOWN_BUILD:
		return "unknown_build";
	case TLS_ATTACH_REGISTRY_ERROR:
		return "registry_error";
	case TLS_ATTACH_TARGET_UNRESOLVED:
		return "target_unresolved";
	}
	return "unknown";
}

bool capture_caps_complete(const struct capture_caps *caps)
{
	size_t i;

	if (!caps || !caps->core_read || !caps->core_write)
		return false;
	for (i = 0; i < caps->api_count; i++) {
		const struct tls_api_cap *cap = &caps->apis[i];

		/* A present symbol we could not install is a real hole. Absent
		 * optional symbols (older OpenSSL) are not. */
		if (cap->state == TLS_API_PERMISSION_DENIED ||
		    cap->state == TLS_API_ATTACH_FAILED)
			return false;
	}
	return true;
}

/* Sum of the per-API call counters. */
static uint64_t total_api_calls(const struct capture_caps *caps)
{
	uint64_t total = 0;
	size_t i;

	for (i = 0; i < TLS_COUNTER_MAX; i++)
		total += caps->api_calls[i];
	return total;
}

const char *capture_diag_zero_event_kind(const struct capture_caps *caps)
{
	if (!caps)
		return "unknown";
	if (caps->events_emitted > 0)
		return "captured";
	if (caps->attached_probes == 0)
		return "attach_failed";
	if (total_api_calls(caps) == 0)
		return "no_traffic";
	return "calls_without_plaintext";
}

/* ------------------------------------------------------------------ */
/* JSON helpers                                                        */
/* ------------------------------------------------------------------ */

static void jstr(FILE *out, const char *s)
{
	json_fprint_escaped(out, s ? s : "", s ? strlen(s) : 0);
}

static void fprint_fingerprint(FILE *out, const struct capture_caps *caps)
{
	fputs("\"fingerprint\":{", out);
	if (!caps->identity_known) {
		fputs("\"status\":\"unknown\",\"detail\":\"target identity not resolved\"", out);
	} else {
		fprintf(out, "\"status\":");
		jstr(out, caps->fp_resolved ?
		     tls_fp_resolve_status_name(caps->fp.status) : "not_evaluated");
		fprintf(out, ",\"sha256\":");
		jstr(out, caps->identity.sha256);
		fprintf(out, ",\"build_id\":");
		jstr(out, caps->identity.has_build_id ? caps->identity.build_id : "");
		fprintf(out, ",\"size\":%llu,\"arch\":",
			(unsigned long long)caps->identity.size);
		jstr(out, caps->identity.arch);
		fprintf(out, ",\"registry_external\":%s",
			caps->registry_external ? "true" : "false");
		if (caps->fp_resolved && caps->fp.entry) {
			fprintf(out, ",\"entry\":");
			jstr(out, caps->fp.entry->id);
			fprintf(out, ",\"runtime\":");
			jstr(out, caps->fp.entry->runtime);
			fprintf(out, ",\"version\":");
			jstr(out, caps->fp.entry->version);
			fprintf(out, ",\"confidence\":");
			jstr(out, tls_fp_confidence_name(caps->fp.entry->confidence));
			fprintf(out, ",\"status_detail\":");
			jstr(out, tls_fp_entry_status_name(caps->fp.entry->status));
			fprintf(out, ",\"evidence\":");
			jstr(out, caps->fp.entry->evidence);
			fprintf(out, ",\"guards_checked\":%d,\"guards_failed\":%d",
				caps->fp.guards_checked, caps->fp.guards_failed);
		}
		if (caps->fp.detail[0]) {
			fprintf(out, ",\"detail\":");
			jstr(out, caps->fp.detail);
		}
	}
	if (caps->pattern_family) {
		fputs(",\"pattern_family\":{\"id\":", out);
		jstr(out, caps->pattern_family);
		fputs(",\"version\":", out);
		jstr(out, caps->pattern_version ? caps->pattern_version : "");
		fputs(",\"confidence\":", out);
		jstr(out, tls_fp_confidence_name(caps->pattern_confidence));
		fputs(",\"evidence\":", out);
		jstr(out, caps->pattern_evidence ? caps->pattern_evidence : "");
		fputc('}', out);
	}
	fputc('}', out);
}

static void fprint_target(FILE *out, const struct capture_caps *caps)
{
	fputs("\"target\":{\"resolved\":", out);
	fputs(caps->target_resolved ? "true" : "false", out);
	if (caps->target_resolved) {
		fprintf(out, ",\"path\":");
		jstr(out, caps->target_path);
		fprintf(out, ",\"attach_mode\":\"%s\"",
			caps->target_symbol_attach ? "symbol" : "file_offset");
	}
	fputc('}', out);
}

static void fprint_api(FILE *out, const struct capture_caps *caps)
{
	size_t i;
	bool first = true;

	fputs("\"api\":{", out);
	for (i = 0; i < caps->api_count; i++) {
		const struct tls_api_cap *cap = &caps->apis[i];

		if (cap->state == TLS_API_NOT_ATTEMPTED)
			continue;
		if (!first)
			fputc(',', out);
		first = false;
		fputc('"', out);
		fputs(cap->name, out);
		fprintf(out, "\":{\"state\":");
		jstr(out, capture_diag_api_state_name(cap->state));
		fprintf(out, ",\"kind\":\"%s\",\"required\":%s", cap->kind,
			cap->required_for_core ? "true" : "false");
		if (cap->detail[0]) {
			fprintf(out, ",\"detail\":");
			jstr(out, cap->detail);
		}
		fputc('}', out);
	}
	fputc('}', out);
}

static void fprint_possible_causes(FILE *out, const struct capture_caps *caps);

static void fprint_gaps(FILE *out, const struct capture_caps *caps)
{
	size_t i;

	fputs("\"gaps\":[", out);
	for (i = 0; i < caps->gap_count; i++) {
		const struct capture_gap *gap = &caps->gaps[i];

		if (i)
			fputc(',', out);
		fputs("{\"api\":", out);
		jstr(out, gap->api);
		fputs(",\"kind\":", out);
		jstr(out, gap->kind);
		fprintf(out, ",\"plaintext_capturable\":%s",
			gap->plaintext_capturable ? "true" : "false");
		if (gap->detail[0]) {
			fprintf(out, ",\"detail\":");
			jstr(out, gap->detail);
		}
		fputc('}', out);
	}
	fputc(']', out);
}

static void fprint_capabilities(FILE *out, const struct capture_caps *caps)
{
	fputs("\"capabilities\":{", out);
	fprintf(out,
		"\"ssl_sendfile\":{\"present\":%s,\"hooked\":%s,\"plaintext_capturable\":false",
		caps->ssl_sendfile_present ? "true" : "false",
		caps->ssl_sendfile_hooked ? "true" : "false");
	if (caps->ssl_sendfile_present) {
		fprintf(out,
			",\"detail\":\"OpenSSL 3.0+ kTLS zero-copy sendfile bypasses SSL_write; call arguments do not contain plaintext\"");
	}
	fprintf(out,
		"},\"quic\":{\"write_ex2_hooked\":%s,\"detail\":\"OpenSSL 3.3+ SSL_write_ex2 QUIC stream SSL objects still carry plaintext; SSL_WRITE_FLAG_CONCLUDE is counted, HTTP/3 framing is not parsed\"}",
		caps->quic_write_ex2_attached ? "true" : "false");
	fprintf(out, ",\"openssl_version\":{\"detected\":%s",
		caps->openssl_version_found ? "true" : "false");
	if (caps->openssl_version_found) {
		fprintf(out, ",\"string\":");
		jstr(out, caps->openssl_version);
	}
	fputs("}}", out);
}

void capture_diag_fprint_probes(FILE *out, const struct capture_caps *caps)
{
	fprintf(out,
		"{\"event\":\"TLS_CAPTURE_PROBES\",\"attached\":%d,\"failed\":%d,"
		"\"core_read\":%s,\"core_write\":%s,\"capture_complete\":%s,",
		caps->attached_probes, caps->attach_failures,
		caps->core_read ? "true" : "false",
		caps->core_write ? "true" : "false",
		capture_caps_complete(caps) ? "true" : "false");
	if (caps->core_read_source) {
		fprintf(out, "\"core_read_source\":");
		jstr(out, caps->core_read_source);
		fputc(',', out);
	}
	if (caps->core_write_source) {
		fprintf(out, "\"core_write_source\":");
		jstr(out, caps->core_write_source);
		fputc(',', out);
	}
	fprint_api(out, caps);
	fputc(',', out);
	fprint_capabilities(out, caps);
	fputc(',', out);
	fprint_target(out, caps);
	fputc(',', out);
	fprint_fingerprint(out, caps);
	fputc(',', out);
	fprint_gaps(out, caps);
	fputs("}\n", out);
}

void capture_diag_fprint_error(FILE *out, const struct capture_caps *caps)
{
	fprintf(out,
		"{\"event\":\"TLS_CAPTURE_ERROR\",\"reason\":\"no_probe_attached\","
		"\"reason_class\":");
	jstr(out, capture_diag_failure_class_name(caps->failure_class));
	fprintf(out, ",\"attach_failures\":%d", caps->attach_failures);
	if (caps->failure_detail[0]) {
		fprintf(out, ",\"detail\":");
		jstr(out, caps->failure_detail);
	}
	fputc(',', out);
	fprint_api(out, caps);
	fputc(',', out);
	fprint_target(out, caps);
	fputc(',', out);
	fprint_fingerprint(out, caps);
	fputc(',', out);
	fprint_possible_causes(out, caps);
	fputc(',', out);
	fprint_gaps(out, caps);
	fputs("}\n", out);
}

static void fprint_possible_causes(FILE *out, const struct capture_caps *caps)
{
	const char *causes[10];
	size_t n = 0;
	size_t i;
	bool total_zero = total_api_calls(caps) == 0;

	switch (caps->failure_class) {
	case TLS_ATTACH_PERMISSION:
		causes[n++] = "probe_attach_permission_denied";
		break;
	case TLS_ATTACH_SYMBOL_MISSING:
		causes[n++] = "no_matching_tls_symbols_or_patterns";
		break;
	case TLS_ATTACH_FINGERPRINT_MISMATCH:
		causes[n++] = "fingerprint_guard_mismatch";
		break;
	case TLS_ATTACH_UNKNOWN_BUILD:
		causes[n++] = "unknown_build_without_validated_offsets";
		break;
	case TLS_ATTACH_REGISTRY_ERROR:
		causes[n++] = "fingerprint_registry_error";
		break;
	case TLS_ATTACH_TARGET_UNRESOLVED:
		causes[n++] = "target_binary_unresolved";
		break;
	default:
		causes[n++] = "no_probe_attached";
		break;
	}
	if (caps->attached_probes > 0 && total_zero) {
		causes[n++] = "no_calls_observed_on_hooked_tls_apis";
		causes[n++] = "possible_unsupported_tls_runtime";
	}
	if (caps->attached_probes > 0 && !total_zero &&
	    caps->events_emitted == 0)
		causes[n++] = "hooked_calls_produced_no_positive_plaintext";
	if (!caps->core_read)
		causes[n++] = "plaintext_read_api_not_hooked";
	if (!caps->core_write)
		causes[n++] = "plaintext_write_api_not_hooked";
	if (caps->ssl_sendfile_present)
		causes[n++] = "ssl_sendfile_ktls_bypass_capability_present";
	if (caps->api_calls[TLS_COUNTER_SENDFILE] > 0)
		causes[n++] = "ktls_sendfile_zero_copy_used";
	if (caps->api_calls[TLS_COUNTER_WRITE_EX2_FLAGGED] > 0)
		causes[n++] = "quic_flagged_ssl_write_ex2_used";
	if (caps->api_calls[TLS_COUNTER_HANDSHAKE] > 0 &&
		caps->api_calls[TLS_COUNTER_WRITE] == 0 &&
		caps->api_calls[TLS_COUNTER_READ] == 0)
		causes[n++] = "only_handshake_calls_no_application_data";
	if (caps->quic_write_ex2_attached && caps->events_emitted == 0)
		causes[n++] = "possible_quic_internal_path_without_captured_plaintext";

	fputs("\"possible_causes\":[", out);
	for (i = 0; i < n; i++) {
		if (i)
			fputc(',', out);
		jstr(out, causes[i]);
	}
	fputc(']', out);
}

void capture_diag_fprint_stats(FILE *out, const struct capture_caps *caps)
{
	size_t i;

	fprintf(out,
		"{\"event\":\"TLS_RINGBUF_STATS\",\"dropped_events\":%llu,"
		"\"ringbuf_full_dropped\":%llu,\"state_map_dropped\":%llu,"
		"\"events_emitted\":%llu,\"events_write\":%llu,"
		"\"events_read\":%llu,\"events_handshake\":%llu,",
		(unsigned long long)caps->dropped_total,
		(unsigned long long)caps->ringbuf_full_dropped,
		(unsigned long long)caps->state_map_dropped,
		(unsigned long long)caps->events_emitted,
		(unsigned long long)caps->events_write,
		(unsigned long long)caps->events_read,
		(unsigned long long)caps->events_handshake);
	fputs("\"api_calls\":{", out);
	for (i = 0; i < TLS_COUNTER_MAX; i++) {
		if (i)
			fputc(',', out);
		fputc('"', out);
		fputs(counter_names[i], out);
		fprintf(out, "\":%llu",
			(unsigned long long)caps->api_calls[i]);
	}
	fprintf(out,
		"},\"coverage\":{\"core_read\":%s,\"core_write\":%s,"
		"\"capture_complete\":%s},",
		caps->core_read ? "true" : "false",
		caps->core_write ? "true" : "false",
		capture_caps_complete(caps) ? "true" : "false");
	fprintf(out, "\"zero_event_diagnosis\":{\"kind\":");
	jstr(out, capture_diag_zero_event_kind(caps));
	fprintf(out, ",\"events_emitted\":%llu,\"total_api_calls\":%llu,",
		(unsigned long long)caps->events_emitted,
		(unsigned long long)total_api_calls(caps));
	if (caps->ssl_sendfile_present && !caps->ssl_sendfile_hooked) {
		fprintf(out, "\"unhooked_api\":");
		jstr(out, "SSL_sendfile");
		fputc(',', out);
	}
	fprint_possible_causes(out, caps);
	fputs("}}\n", out);
}
