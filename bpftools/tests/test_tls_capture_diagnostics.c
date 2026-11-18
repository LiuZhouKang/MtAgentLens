/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/*
 * Contract tests for the CAPTURE_HEALTH diagnostics built from the existing
 * TLS_CAPTURE_PROBES / TLS_CAPTURE_ERROR / TLS_RINGBUF_STATS objects.
 *
 * These are the attribution gates: an "attached but zero events" run must
 * carry enough metadata to name unhooked API / fingerprint mismatch /
 * QUIC-flagged write / no traffic / permission-or-symbol failure.
 */
#define _GNU_SOURCE

#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "capture_diag.h"

static int tests_passed;
static int tests_failed;

static void check(bool condition, const char *name)
{
	if (condition) {
		printf("[PASS] %s\n", name);
		tests_passed++;
	} else {
		printf("[FAIL] %s\n", name);
		tests_failed++;
	}
}

typedef void (*render_fn)(FILE *, const struct capture_caps *);

static char *render(render_fn fn, const struct capture_caps *caps)
{
	char *buf = NULL;
	size_t len = 0;
	FILE *fp = open_memstream(&buf, &len);

	if (!fp)
		return NULL;
	fn(fp, caps);
	fclose(fp);
	return buf;
}

/* Single-line JSON structural check: balanced braces/brackets outside
 * strings, no raw newline inside, exactly one trailing newline. */
static bool json_valid_event(const char *s)
{
	size_t len;
	int braces = 0, brackets = 0;
	bool in_string = false, escaped = false;

	if (!s)
		return false;
	len = strlen(s);
	if (len < 3 || s[len - 1] != '\n' || s[0] != '{')
		return false;
	for (size_t i = 0; i + 1 < len; i++) {
		char c = s[i];

		if (in_string) {
			if (escaped)
				escaped = false;
			else if (c == '\\')
				escaped = true;
			else if (c == '"')
				in_string = false;
			continue;
		}
		if (c == '"') {
			in_string = true;
		} else if (c == '{') {
			braces++;
		} else if (c == '}') {
			if (--braces < 0)
				return false;
		} else if (c == '[') {
			brackets++;
		} else if (c == ']') {
			if (--brackets < 0)
				return false;
		} else if (c == '\n') {
			return false;
		}
	}
	return !in_string && braces == 0 && brackets == 0;
}

static void fill_identity(struct capture_caps *caps)
{
	caps->identity_known = true;
	snprintf(caps->identity.sha256, sizeof(caps->identity.sha256),
			 "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
	snprintf(caps->identity.arch, sizeof(caps->identity.arch), "x86_64");
	caps->identity.size = 12345;
}

static void test_attached_probes_shape(void)
{
	struct capture_caps caps;
	char *json;

	capture_caps_init(&caps);
	capture_caps_set_api(&caps, TLS_API_SSL_WRITE, TLS_API_ATTACHED,
						 "SSL_write");
	capture_caps_set_api(&caps, TLS_API_SSL_READ, TLS_API_ATTACHED,
						 "SSL_read");
	caps.attached_probes = 6;
	caps.core_read = true;
	caps.core_write = true;
	caps.core_read_source = "SSL_read";
	caps.core_write_source = "SSL_write";
	fill_identity(&caps);
	caps.fp_resolved = true;
	caps.fp.status = TLS_FP_RESOLVE_UNKNOWN_BUILD;
	snprintf(caps.fp.detail, sizeof(caps.fp.detail),
			 "no registry entry matches sha256=0123");

	json = render(capture_diag_fprint_probes, &caps);
	check(json != NULL && json_valid_event(json),
		  "TLS_CAPTURE_PROBES is one valid JSON line");
	check(json && strstr(json, "\"event\":\"TLS_CAPTURE_PROBES\"") != NULL,
		  "legacy event name preserved");
	check(json && strstr(json, "\"attached\":6") != NULL,
		  "legacy attached count preserved");
	check(json && strstr(json, "\"core_read\":true") != NULL,
		  "legacy core_read flag preserved");
	check(json && strstr(json, "\"capture_complete\":true") != NULL,
		  "core read+write makes capture_complete true");
	check(json && strstr(json,
			 "\"SSL_write\":{\"state\":\"attached\",\"kind\":\"write\",\"required\":true") != NULL,
		  "per-API state is reported");
	check(json && strstr(json, "\"fingerprint\":{\"status\":\"unknown_build\"") != NULL,
		  "fingerprint registry miss is explicit");
	check(json && strstr(json, "\"gaps\":[") != NULL, "gaps array present");
	free(json);
}

static void test_capability_gaps_block_completeness(void)
{
	struct capture_caps caps;
	char *json;

	capture_caps_init(&caps);
	capture_caps_set_api(&caps, TLS_API_SSL_WRITE, TLS_API_ATTACHED, NULL);
	capture_caps_set_api(&caps, TLS_API_SSL_READ, TLS_API_ATTACHED, NULL);
	/* Optional symbol missing on an older OpenSSL is not a hole. */
	capture_caps_set_api(&caps, TLS_API_SSL_WRITE_EX2,
						 TLS_API_SYMBOL_MISSING, "not exported");
	caps.attached_probes = 4;
	caps.core_read = true;
	caps.core_write = true;
	check(capture_caps_complete(&caps),
		  "absent optional SSL_write_ex2 does not break completeness");

	/* A symbol that exists but could not be probed is a real hole. */
	capture_caps_set_api(&caps, TLS_API_SSL_WRITE_EX,
						 TLS_API_PERMISSION_DENIED, "EPERM");
	capture_caps_add_gap(&caps, "SSL_write_ex", "plaintext_api_unattached",
						 false, "EPERM");
	check(!capture_caps_complete(&caps),
		  "present-but-unprobeable API breaks completeness");
	json = render(capture_diag_fprint_probes, &caps);
	check(json && strstr(json,
			 "\"SSL_write_ex\":{\"state\":\"permission_denied\"") != NULL,
		  "permission denial is attributed to the API");
	check(json && strstr(json, "\"plaintext_capturable\":false") != NULL,
		  "gap states plaintext is not captured");
	free(json);
}

static void test_sendfile_capability_gap(void)
{
	struct capture_caps caps;
	char *probes, *stats;

	capture_caps_init(&caps);
	capture_caps_set_api(&caps, TLS_API_SSL_WRITE, TLS_API_ATTACHED, NULL);
	capture_caps_set_api(&caps, TLS_API_SSL_READ, TLS_API_ATTACHED, NULL);
	capture_caps_set_api(&caps, TLS_API_SSL_SENDFILE, TLS_API_UNHOOKABLE,
						 "counter-only: kTLS zero-copy");
	caps.attached_probes = 4;
	caps.core_read = true;
	caps.core_write = true;
	caps.ssl_sendfile_present = true;
	caps.ssl_sendfile_hooked = true;
	capture_caps_add_gap(&caps, "SSL_sendfile", "ktls_zero_copy", false,
						 "plaintext not recoverable from uprobe arguments");

	probes = render(capture_diag_fprint_probes, &caps);
	check(probes && json_valid_event(probes),
		  "SSL_sendfile gap keeps probes JSON valid");
	check(probes && strstr(probes, "\"ssl_sendfile\":{\"present\":true,\"hooked\":true,\"plaintext_capturable\":false") != NULL,
		  "SSL_sendfile capability reports the plaintext gap");
	check(probes && strstr(probes, "\"api\":\"SSL_sendfile\",\"kind\":\"ktls_zero_copy\"") != NULL,
		  "SSL_sendfile gap is listed");

	stats = render(capture_diag_fprint_stats, &caps);
	check(stats && json_valid_event(stats), "stats JSON valid with gap");
	check(stats && strstr(stats,
			 "ssl_sendfile_ktls_bypass_capability_present") != NULL,
		  "zero-event causes mention the kTLS bypass capability");
	free(probes);
	free(stats);
}

static void test_zero_event_attribution(void)
{
	struct capture_caps caps;
	char *json;

	/* (d) no traffic at all through hooked APIs. */
	capture_caps_init(&caps);
	capture_caps_set_api(&caps, TLS_API_SSL_WRITE, TLS_API_ATTACHED, NULL);
	capture_caps_set_api(&caps, TLS_API_SSL_READ, TLS_API_ATTACHED, NULL);
	caps.attached_probes = 4;
	caps.core_read = true;
	caps.core_write = true;
	caps.counters_seen = true;
	check(strcmp(capture_diag_zero_event_kind(&caps), "no_traffic") == 0,
		  "zero calls + zero events => no_traffic");
	json = render(capture_diag_fprint_stats, &caps);
	check(json && strstr(json, "\"zero_event_diagnosis\":{\"kind\":\"no_traffic\"") != NULL,
		  "stats names no_traffic");
	check(json && strstr(json, "no_calls_observed_on_hooked_tls_apis") != NULL,
		  "stats lists the no-call cause");
	free(json);

	/* Calls happened but produced no positive plaintext. */
	caps.api_calls[TLS_COUNTER_WRITE] = 7;
	check(strcmp(capture_diag_zero_event_kind(&caps),
			 "calls_without_plaintext") == 0,
		  "calls + zero events => calls_without_plaintext");
	json = render(capture_diag_fprint_stats, &caps);
	check(json && strstr(json,
			 "hooked_calls_produced_no_positive_plaintext") != NULL,
		  "stats lists the no-plaintext cause");
	free(json);

	/* Captured: zero-event diagnosis must not fire. */
	caps.events_emitted = 3;
	check(strcmp(capture_diag_zero_event_kind(&caps), "captured") == 0,
		  "events emitted => captured");
	free(render(capture_diag_fprint_stats, &caps));

	/* Attach failure with no probes: permission attribution. */
	capture_caps_init(&caps);
	caps.failure_class = TLS_ATTACH_PERMISSION;
	snprintf(caps.failure_detail, sizeof(caps.failure_detail),
			 "SSL_write: Operation not permitted");
	check(strcmp(capture_diag_zero_event_kind(&caps), "attach_failed") == 0,
		  "attached probes=0 => attach_failed");
	json = render(capture_diag_fprint_error, &caps);
	check(json && json_valid_event(json),
		  "TLS_CAPTURE_ERROR is one valid JSON line");
	check(json && strstr(json, "\"event\":\"TLS_CAPTURE_ERROR\"") != NULL,
		  "legacy error event name preserved");
	check(json && strstr(json, "\"reason\":\"no_probe_attached\"") != NULL,
		  "legacy reason preserved");
	check(json && strstr(json, "\"reason_class\":\"permission_denied\"") != NULL,
		  "permission denial is classified");
	check(json && strstr(json, "probe_attach_permission_denied") != NULL,
		  "possible cause names permission denial");
	free(json);
}

static void test_fingerprint_attribution(void)
{
	struct capture_caps caps;
	char *json;

	capture_caps_init(&caps);
	fill_identity(&caps);
	caps.fp_resolved = true;
	caps.fp.status = TLS_FP_RESOLVE_GUARD_MISMATCH;
	snprintf(caps.fp.detail, sizeof(caps.fp.detail),
			 "identity matched entry but guard bytes differ");
	caps.attached_probes = 0;
	caps.failure_class = TLS_ATTACH_FINGERPRINT_MISMATCH;
	snprintf(caps.failure_detail, sizeof(caps.failure_detail),
			 "guard mismatch at 0x100");

	json = render(capture_diag_fprint_error, &caps);
	check(json && json_valid_event(json), "guard-mismatch error JSON valid");
	check(json && strstr(json, "\"reason_class\":\"fingerprint_mismatch\"") != NULL,
		  "guard mismatch is classified as fingerprint_mismatch");
	check(json && strstr(json, "\"fingerprint\":{\"status\":\"guard_mismatch\"") != NULL,
		  "fingerprint status is guard_mismatch");
	check(json && strstr(json, "fingerprint_guard_mismatch") != NULL,
		  "possible cause names the guard mismatch");
	free(json);

	/* Pattern-family fallback reports confidence=observed, never verified. */
	capture_caps_init(&caps);
	caps.pattern_family = "bun-1.4-boringssl";
	caps.pattern_version = "Bun 1.4.x";
	caps.pattern_confidence = TLS_FP_CONFIDENCE_OBSERVED;
	caps.pattern_evidence = "docs/adr/0020";
	json = render(capture_diag_fprint_probes, &caps);
	check(json && strstr(json,
			 "\"pattern_family\":{\"id\":\"bun-1.4-boringssl\"") != NULL,
		  "pattern family is reported");
	check(json && strstr(json, "\"confidence\":\"observed\"") != NULL,
		  "pattern confidence is observed, not verified");
	check(json && strstr(json, "\"confidence\":\"verified\"") == NULL,
		  "no false verified claim");
	free(json);
}

static void test_json_escaping(void)
{
	struct capture_caps caps;
	char *json;

	capture_caps_init(&caps);
	caps.failure_class = TLS_ATTACH_PERMISSION;
	snprintf(caps.failure_detail, sizeof(caps.failure_detail),
			 "bad \"quoted\" detail \\ path");
	json = render(capture_diag_fprint_error, &caps);
	check(json && json_valid_event(json),
		  "quoted failure detail keeps the event valid JSON");
	check(json && strstr(json, "bad \\\"quoted\\\" detail") != NULL,
		  "quotes are escaped");
	free(json);
}

int main(void)
{
	printf("== tls_capture CAPTURE_HEALTH diagnostics tests ==\n");

	test_attached_probes_shape();
	test_capability_gaps_block_completeness();
	test_sendfile_capability_gap();
	test_zero_event_attribution();
	test_fingerprint_attribution();
	test_json_escaping();

	printf("\n%d passed, %d failed\n", tests_passed, tests_failed);
	return tests_failed == 0 ? 0 : 1;
}
