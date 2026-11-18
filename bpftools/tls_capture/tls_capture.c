// SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause)
// Copyright (c) 2023 Yusheng Zheng
//
// Based on tls_capture from BCC by Adrian Lopez & Mark Drayton.
// 15-Aug-2023   Yusheng Zheng   Created this.
#include <argp.h>
#include <bpf/bpf.h>
#include <bpf/libbpf.h>
#include <ctype.h>
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <locale.h>
#include <wchar.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <fcntl.h>
#include <dirent.h>
#include <limits.h>

#include "tls_capture.skel.h"
#include "tls_capture.h"
#include "capture_diag.h"
#include "tls_fingerprint.h"
#include "json_escape.h"
#include "payload_json.h"

/*
 * Report a fatal error, set a non-zero exit code, and jump to cleanup.
 *
 * A bare `warn(...); goto cleanup;` left `err` at 0, so the process exited
 * with status 0 after a fatal failure. The Rust side then saw a clean exit
 * with zero events — an indistinguishable "successful but empty" run.
 */
#define FAIL(...)                                                                 \
	do {                                                                          \
		warn(__VA_ARGS__);                                                        \
		err = -1;                                                                 \
		goto cleanup;                                                             \
	} while (0)


#define INVALID_UID -1
#define INVALID_PID -1
#define DEFAULT_BUFFER_SIZE 8192

#define __ATTACH_UPROBE(skel, binary_path, sym_name, prog_name, is_retprobe)   \
	do {                                                                       \
	  LIBBPF_OPTS(bpf_uprobe_opts, uprobe_opts, .func_name = #sym_name,        \
				  .retprobe = is_retprobe);                                    \
	  skel->links.prog_name = bpf_program__attach_uprobe_opts(                 \
		  skel->progs.prog_name, env.pid, binary_path, 0, &uprobe_opts);       \
	} while (false)

#define __CHECK_PROGRAM(skel, prog_name)               \
	do {                                               \
	  if (!skel->links.prog_name) {                    \
		perror("no program attached for " #prog_name); \
		return -errno;                                 \
	  }                                                \
	} while (false)

#define __ATTACH_UPROBE_CHECKED(skel, binary_path, sym_name, prog_name,     \
								is_retprobe)                                \
	do {                                                                    \
	  __ATTACH_UPROBE(skel, binary_path, sym_name, prog_name, is_retprobe); \
	  __CHECK_PROGRAM(skel, prog_name);                                     \
	} while (false)

#define ATTACH_UPROBE_CHECKED(skel, binary_path, sym_name, prog_name)     \
	__ATTACH_UPROBE_CHECKED(skel, binary_path, sym_name, prog_name, false)
#define ATTACH_URETPROBE_CHECKED(skel, binary_path, sym_name, prog_name)  \
	__ATTACH_UPROBE_CHECKED(skel, binary_path, sym_name, prog_name, true)

/*
 * Best-effort attachment.
 *
 * A missing symbol must not abort the whole attach sequence: with the
 * _CHECKED variants, the first absent symbol (e.g. SSL_write_ex2, which only
 * exists on newer OpenSSL) returns early and silently leaves every later
 * symbol — including SSL_do_handshake — unattached. Failures are counted and
 * reported instead.
 */
static int attach_failures = 0;
/* Successful attaches. A capture process that attached nothing must not exit
 * 0: the run would be indistinguishable from "this agent made no TLS calls". */
static int attached_probes = 0;
/* Core request/response paths. A run that misses SSL_write cannot see what the
 * agent sent; a run that misses SSL_read cannot see what it received. Optional
 * probes (handshake, _ex2) may fail without degrading the capture. */
static int core_write_attached = 0;
static int core_read_attached = 0;

/* Capability/attribution state rendered into the existing CAPTURE_HEALTH
 * diagnostics (TLS_CAPTURE_PROBES / TLS_CAPTURE_ERROR / TLS_RINGBUF_STATS). */
static struct capture_caps caps;
static bool fingerprint_strict = false;

static void sync_caps_counts(void)
{
	caps.attached_probes = attached_probes;
	caps.attach_failures = attach_failures;
	caps.core_read = core_read_attached != 0;
	caps.core_write = core_write_attached != 0;
}

#define __ATTACH_UPROBE_SOFT(skel, binary_path, sym_name, prog_name, is_retprobe) \
	do {                                                                          \
	  __ATTACH_UPROBE(skel, binary_path, sym_name, prog_name, is_retprobe);       \
	  if (!skel->links.prog_name) {                                               \
		fprintf(stderr, "Warning: symbol %s could not be attached; continuing with the remaining symbols\n", #sym_name); \
		attach_failures++;                                                        \
	  } else {                                                                    \
		attached_probes++;                                                        \
	  }                                                                           \
	} while (false)

#define ATTACH_UPROBE_SOFT(skel, binary_path, sym_name, prog_name)     \
	__ATTACH_UPROBE_SOFT(skel, binary_path, sym_name, prog_name, false)
#define ATTACH_URETPROBE_SOFT(skel, binary_path, sym_name, prog_name)  \
	__ATTACH_UPROBE_SOFT(skel, binary_path, sym_name, prog_name, true)

#define __ATTACH_UPROBE_OFFSET(skel, binary_path, offset, prog_name, is_retprobe) \
	do {                                                                          \
	  LIBBPF_OPTS(bpf_uprobe_opts, uprobe_opts, .retprobe = is_retprobe);         \
	  skel->links.prog_name = bpf_program__attach_uprobe_opts(                    \
		  skel->progs.prog_name, env.pid, binary_path, offset, &uprobe_opts);     \
	  if (skel->links.prog_name)                                                  \
		attached_probes++;                                                        \
	} while (false)

#define ATTACH_UPROBE_OFFSET_CHECKED(skel, binary_path, offset, prog_name)       \
	do {                                                                         \
	  __ATTACH_UPROBE_OFFSET(skel, binary_path, offset, prog_name, false);       \
	  __CHECK_PROGRAM(skel, prog_name);                                          \
	} while (false)

#define ATTACH_URETPROBE_OFFSET_CHECKED(skel, binary_path, offset, prog_name)    \
	do {                                                                         \
	  __ATTACH_UPROBE_OFFSET(skel, binary_path, offset, prog_name, true);        \
	  __CHECK_PROGRAM(skel, prog_name);                                          \
	} while (false)

#define ATTACH_UPROBE_OFFSET(skel, binary_path, offset, prog_name)               \
	__ATTACH_UPROBE_OFFSET(skel, binary_path, offset, prog_name, false)
#define ATTACH_URETPROBE_OFFSET(skel, binary_path, offset, prog_name)            \
	__ATTACH_UPROBE_OFFSET(skel, binary_path, offset, prog_name, true)

volatile sig_atomic_t exiting = 0;

const char *argp_program_version = "tls_capture 0.1";
const char *argp_program_bug_address = "https://github.com/iovisor/bcc/tree/master/libbpf-tools";
const char argp_program_doc[] =
	"Sniff SSL data and output in JSON format.\n"
	"\n"
	"USAGE: tls_capture [OPTIONS]\n"
	"\n"
	"OUTPUT: Each SSL event is output as a JSON object on a separate line.\n"
	"eBPF capture is limited to 32KB per event due to kernel constraints.\n"
	"\n"
	"EXAMPLES:\n"
	"    ./tls_capture              # sniff OpenSSL and GnuTLS functions\n"
	"    ./tls_capture -p 181       # sniff PID 181 only\n"
	"    ./tls_capture -u 1000      # sniff only UID 1000\n"
	"    ./tls_capture -c curl      # sniff curl command only\n"
	"    ./tls_capture --no-openssl # don't show OpenSSL calls\n"
	"    ./tls_capture --no-gnutls  # don't show GnuTLS calls\n"
	"    ./tls_capture --no-nss     # don't show NSS calls\n"
	"    ./tls_capture --handshake # show handshake events\n"
	"    ./tls_capture --binary-path ~/.nvm/versions/node/v20.0.0/bin/node # attach to Node.js binary\n";

struct env {
	pid_t pid;
	int uid;
	char *comm;
	bool openssl;
	bool gnutls;
	bool nss;
	bool handshake;
	char *extra_lib;
} env = {
	.uid = INVALID_UID,
	.pid = INVALID_PID,
	.openssl = true,
	.gnutls = false,
	.nss = false,
	.handshake = false,
	.comm = NULL,
};

#define EXTRA_LIB_KEY 1003

static const struct argp_option opts[] = {
	{"pid", 'p', "PID", 0, "Sniff this PID only."},
	{"uid", 'u', "UID", 0, "Sniff this UID only."},
	{"comm", 'c', "COMMAND", 0, "Sniff only commands matching string."},
	{"no-openssl", 'o', NULL, 0, "Do not show OpenSSL calls."},
	{"no-gnutls", 'g', NULL, 0, "Do not show GnuTLS calls."},
	{"no-nss", 'n', NULL, 0, "Do not show NSS calls."},
	{"handshake", 'h', NULL, 0, "Show handshake events."},
	{"verbose", 'v', NULL, 0, "Verbose debug output"},
	{"binary-path", EXTRA_LIB_KEY, "PATH", 0, "Attach to specific binary (e.g., ~/.nvm/versions/node/v20.0.0/bin/node)."},
	{},
};

static bool verbose = false;

/*
 * BoringSSL function offset detection for stripped binaries.
 *
 * Approach adapted from AgentSight bpf/sslsniff.c (MIT, eunomia-bpf); see
 * THIRD-PARTY-NOTICES.md. MtAgentLens adds the Bun 1.4 SSL_peek entry,
 * QUIC-check validation, chunked single-pass LTO fallback and target
 * resolution.
 *
 * When a binary (e.g., Bun-based apps like Claude CLI) statically links
 * BoringSSL and strips symbols, we can still find SSL_write/SSL_read/
 * SSL_do_handshake by searching for their unique function prologue byte
 * patterns. These patterns are derived from Bun v1.3.x profile builds.
 */
struct boringssl_offsets {
	size_t ssl_write;
	size_t ssl_read;
	size_t ssl_do_handshake;
	bool found;
	/* Bun 1.4.x exposes the read path as SSL_peek (SSL_read calls it). The
	 * argument layout is the same, so the ordinary read probes attach. */
	bool read_is_peek;
	const char *source;
	/* Versioned pattern family that produced this detection (never NULL when
	 * found); confidence/evidence come from the family table. */
	const struct tls_fp_family *family;
};

#define BORINGSSL_SCAN_CHUNK (256u * 1024u)
/* Fixed look-ahead for the QUIC discriminator that BoringSSL emits right
 * after a function prologue. Wide enough for the 1.4 build, small enough to
 * keep the fallback scan bounded. */
#define BORINGSSL_QUIC_WINDOW 0x80u

enum pattern_scan {
	PATTERN_SCAN_NOT_FOUND = 0,
	PATTERN_SCAN_FOUND = 1,
	PATTERN_SCAN_IO_ERROR = -1,
};

/* First match of pattern within buf; memchr keeps the scan cost low. */
static size_t find_pattern_in_buf(const unsigned char *buf, size_t buf_len,
								  const unsigned char *pattern, size_t pattern_len)
{
	const unsigned char *p = buf;
	size_t remaining = buf_len;

	while (remaining >= pattern_len) {
		const unsigned char *hit = memchr(p, pattern[0],
										  remaining - pattern_len + 1);
		if (!hit)
			break;
		if (memcmp(hit, pattern, pattern_len) == 0)
			return (size_t)(hit - buf);
		remaining -= (size_t)(hit - p) + 1;
		p = hit + 1;
	}
	return (size_t)-1;
}

/*
 * Scan [start, end) in fixed-size pread chunks, carrying pattern_len-1 bytes
 * across boundaries so a match cannot be split between two reads. Returns the
 * first match in file order, or an error for pread failures/short reads.
 */
static int find_pattern_range(int fd, unsigned char *buf, size_t buf_size,
							  size_t start, size_t end,
							  const unsigned char *pattern, size_t pattern_len,
							  size_t *found_offset)
{
	size_t pos = start;
	size_t carry = 0;

	*found_offset = (size_t)-1;
	if (pattern_len == 0 || start >= end || pattern_len > end - start ||
		pattern_len > buf_size)
		return PATTERN_SCAN_NOT_FOUND;

	while (pos < end) {
		size_t want = end - pos;
		size_t total, index;
		ssize_t n;

		if (want > buf_size - carry)
			want = buf_size - carry;

		n = pread(fd, buf + carry, want, (off_t)pos);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			return PATTERN_SCAN_IO_ERROR;
		}
		if (n == 0) {
			errno = EIO; /* file shrank under us */
			return PATTERN_SCAN_IO_ERROR;
		}

		total = carry + (size_t)n;
		index = find_pattern_in_buf(buf, total, pattern, pattern_len);
		if (index != (size_t)-1) {
			*found_offset = (pos - carry) + index;
			return PATTERN_SCAN_FOUND;
		}

		pos += (size_t)n;
		carry = pattern_len - 1;
		if (carry > total)
			carry = total;
		memmove(buf, buf + total - carry, carry);
	}
	return PATTERN_SCAN_NOT_FOUND;
}

/* Bounded validation read for a short pattern at a known offset. */
static int pread_matches(int fd, size_t offset, const unsigned char *pattern,
						  size_t pattern_len)
{
	unsigned char buf[64];
	size_t done = 0;

	if (pattern_len > sizeof(buf)) {
		errno = EINVAL;
		return PATTERN_SCAN_IO_ERROR;
	}

	while (done < pattern_len) {
		ssize_t n = pread(fd, buf + done, pattern_len - done,
						  (off_t)(offset + done));
		if (n < 0) {
			if (errno == EINTR)
				continue;
			return PATTERN_SCAN_IO_ERROR;
		}
		if (n == 0) {
			errno = EIO;
			return PATTERN_SCAN_IO_ERROR;
		}
		done += (size_t)n;
	}
	return memcmp(buf, pattern, pattern_len) == 0 ?
		PATTERN_SCAN_FOUND : PATTERN_SCAN_NOT_FOUND;
}

static int pread_full(int fd, void *buf, size_t len, off_t offset)
{
	size_t done = 0;

	while (done < len) {
		ssize_t n = pread(fd, (unsigned char *)buf + done, len - done,
						  offset + (off_t)done);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			return -1;
		}
		if (n == 0) {
			errno = EIO;
			return -1;
		}
		done += (size_t)n;
	}
	return 0;
}

/* Does the function at `offset` contain the BoringSSL QUIC-method check?
 * SSL_read/SSL_peek/SSL_write compare ssl->quic_method ([ssl+0x98]) before
 * doing any I/O, which distinguishes the real functions from the many
 * unrelated prologues that share the same byte prefix. The discriminator
 * bytes come from the registry family, not from this function. */
static int region_has_quic_check(int fd, size_t offset, size_t file_size,
								 const struct tls_fp_family *family)
{
	unsigned char buf[BORINGSSL_QUIC_WINDOW];
	size_t want;

	if (!family || !family->quic_check_required)
		return PATTERN_SCAN_FOUND;
	if (!family->quic_check_a || family->quic_check_a_len == 0)
		return PATTERN_SCAN_NOT_FOUND;
	if (offset >= file_size)
		return PATTERN_SCAN_NOT_FOUND;
	want = file_size - offset;
	if (want > sizeof(buf))
		want = sizeof(buf);
	if (pread_full(fd, buf, want, (off_t)offset) != 0)
		return PATTERN_SCAN_IO_ERROR;

	for (size_t i = 0; i + family->quic_check_a_len <= want; i++) {
		if (memcmp(buf + i, family->quic_check_a,
				   family->quic_check_a_len) == 0)
			return PATTERN_SCAN_FOUND;
		if (family->quic_check_b && family->quic_check_b_len > 0 &&
			i + family->quic_check_b_len <= want &&
			memcmp(buf + i, family->quic_check_b,
				   family->quic_check_b_len) == 0)
			return PATTERN_SCAN_FOUND;
	}
	return PATTERN_SCAN_NOT_FOUND;
}

/* Scan every occurrence of `pattern` and return the first one whose prologue
 * window contains the family's QUIC check. Single pass: the file is never
 * re-read for every candidate (Bun/LTO builds can place SSL_write far from
 * SSL_read). */
static int find_quic_validated_offset(int fd, unsigned char *buf, size_t buf_size,
									  size_t file_size,
									  const struct tls_fp_family *family,
									  const unsigned char *pattern,
									  size_t pattern_len, size_t *found_offset)
{
	size_t pos = 0;
	size_t carry = 0;

	*found_offset = (size_t)-1;
	if (pattern_len == 0 || pattern_len > buf_size || file_size == 0)
		return PATTERN_SCAN_NOT_FOUND;

	while (pos < file_size) {
		size_t want = file_size - pos;
		size_t total, cursor = 0;
		ssize_t n;

		if (want > buf_size - carry)
			want = buf_size - carry;
		n = pread(fd, buf + carry, want, (off_t)pos);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			return PATTERN_SCAN_IO_ERROR;
		}
		if (n == 0) {
			errno = EIO;
			return PATTERN_SCAN_IO_ERROR;
		}
		total = carry + (size_t)n;

		while (cursor + pattern_len <= total) {
			size_t rel = find_pattern_in_buf(buf + cursor, total - cursor,
											 pattern, pattern_len);
			size_t global;
			int quic;

			if (rel == (size_t)-1)
				break;
			global = (pos - carry) + cursor + rel;
			quic = region_has_quic_check(fd, global, file_size, family);
			if (quic == PATTERN_SCAN_IO_ERROR)
				return PATTERN_SCAN_IO_ERROR;
			if (quic == PATTERN_SCAN_FOUND) {
				*found_offset = global;
				return PATTERN_SCAN_FOUND;
			}
			cursor += rel + 1;
		}

		pos += (size_t)n;
		carry = pattern_len - 1;
		if (carry > total)
			carry = total;
		memmove(buf, buf + total - carry, carry);
	}
	return PATTERN_SCAN_NOT_FOUND;
}

/* Scan the versioned pattern families in order (newest first). The family
 * table is data: a new known build adds a table entry, not new scan code. */
static int find_boringssl_read(int fd, unsigned char *buf, size_t buf_size,
							   size_t file_size, size_t *read_off,
							   bool *is_peek,
							   const struct tls_fp_family **family_out)
{
	size_t family_count = 0;
	const struct tls_fp_family *families = tls_fp_families(&family_count);

	*family_out = NULL;
	for (size_t i = 0; i < family_count; i++) {
		const struct tls_fp_family *family = &families[i];
		size_t off = 0;
		int scan;

		if (family->status == TLS_FP_STATUS_RETIRED)
			continue;
		if (!family->read_prologue || family->read_prologue_len == 0)
			continue;
		scan = find_pattern_range(fd, buf, buf_size, 0, file_size,
								  family->read_prologue,
								  family->read_prologue_len, &off);
		if (scan == PATTERN_SCAN_IO_ERROR)
			return scan;
		if (scan == PATTERN_SCAN_FOUND) {
			*read_off = off;
			*is_peek = family->read_is_peek;
			*family_out = family;
			return PATTERN_SCAN_FOUND;
		}
	}
	return PATTERN_SCAN_NOT_FOUND;
}

/* Search `family`'s handshake prologue from the start of the file. */
static int find_family_handshake(int fd, unsigned char *buf, size_t buf_size,
								 size_t file_size,
								 const struct tls_fp_family *family,
								 size_t *handshake_off)
{
	size_t found = 0;
	int scan;

	if (!family || !family->handshake_prologue ||
		family->handshake_prologue_len == 0)
		return PATTERN_SCAN_NOT_FOUND;
	scan = find_pattern_range(fd, buf, buf_size, 0, file_size,
							  family->handshake_prologue,
							  family->handshake_prologue_len, &found);
	if (scan == PATTERN_SCAN_FOUND)
		*handshake_off = found;
	return scan;
}

static struct boringssl_offsets find_boringssl_offsets(const char *binary_path) {
	struct boringssl_offsets result = { .found = false, .source = "BoringSSL byte-pattern" };
	int fd = -1;
	struct stat st;
	unsigned char *scan_buf = NULL;
	size_t read_off = 0, write_off = 0, hs_off = 0;
	bool is_peek = false;
	const struct tls_fp_family *read_family = NULL;
	const struct tls_fp_family *write_family = NULL;
	size_t family_count = 0;
	const struct tls_fp_family *families = tls_fp_families(&family_count);
	int scan;

	fd = open(binary_path, O_RDONLY);
	if (fd < 0) {
		fprintf(stderr, "Failed to open %s: %s\n", binary_path, strerror(errno));
		return result;
	}

	if (fstat(fd, &st) < 0) {
		fprintf(stderr, "Failed to stat %s: %s\n", binary_path, strerror(errno));
		close(fd);
		return result;
	}

	if (st.st_size <= 0) {
		close(fd);
		return result;
	}

	scan_buf = malloc(BORINGSSL_SCAN_CHUNK);
	if (!scan_buf) {
		fprintf(stderr, "Failed to allocate %u bytes for %s\n",
				(unsigned)BORINGSSL_SCAN_CHUNK, binary_path);
		close(fd);
		return result;
	}

	scan = find_boringssl_read(fd, scan_buf, BORINGSSL_SCAN_CHUNK,
							   (size_t)st.st_size, &read_off, &is_peek,
							   &read_family);
	if (scan == PATTERN_SCAN_IO_ERROR)
		goto read_error;
	if (scan == PATTERN_SCAN_NOT_FOUND) {
		/* No readable read entry. A write-only capture is still useful for
		 * prompt/request visibility, but it must be reported as partial. */
		if (verbose)
			fprintf(stderr, "BoringSSL: read entry pattern not found; trying write entry\n");
	} else {
		result.ssl_read = read_off;
		result.read_is_peek = is_peek;

		/* Optional handshake: prefer the observed delta of the matched
		 * family, then a single full-file scan, then the remaining families. */
		if (read_family && read_family->read_handshake_delta != 0 &&
			read_off >= read_family->read_handshake_delta) {
			size_t expected_hs = read_off - read_family->read_handshake_delta;

			scan = pread_matches(fd, expected_hs,
								 read_family->handshake_prologue,
								 read_family->handshake_prologue_len);
			if (scan == PATTERN_SCAN_IO_ERROR)
				goto read_error;
			if (scan == PATTERN_SCAN_FOUND)
				hs_off = expected_hs;
		}
		if (hs_off == 0) {
			scan = find_family_handshake(fd, scan_buf, BORINGSSL_SCAN_CHUNK,
										 (size_t)st.st_size, read_family,
										 &hs_off);
			if (scan == PATTERN_SCAN_IO_ERROR)
				goto read_error;
		}
		for (size_t i = 0; hs_off == 0 && i < family_count; i++) {
			if (&families[i] == read_family)
				continue;
			scan = find_family_handshake(fd, scan_buf, BORINGSSL_SCAN_CHUNK,
										 (size_t)st.st_size, &families[i],
										 &hs_off);
			if (scan == PATTERN_SCAN_IO_ERROR)
				goto read_error;
		}
		if (hs_off == 0 && verbose)
			fprintf(stderr, "BoringSSL: handshake pattern not found; handshake events unavailable\n");
	}

	/* Prefer an observed read/write delta; it is a positive check, not a guess. */
	if (read_off != 0) {
		for (size_t i = 0; i < family_count && write_off == 0; i++) {
			const struct tls_fp_family *family = &families[i];

			if (family->status == TLS_FP_STATUS_RETIRED)
				continue;
			if (!family->write_prologue || family->write_prologue_len == 0)
				continue;
			for (size_t d = 0; d < family->write_read_delta_count; d++) {
				size_t expected_wr = read_off + family->write_read_deltas[d];

				if (expected_wr > (size_t)st.st_size ||
					family->write_prologue_len >
						(size_t)st.st_size - expected_wr)
					continue;
				scan = pread_matches(fd, expected_wr, family->write_prologue,
									 family->write_prologue_len);
				if (scan == PATTERN_SCAN_IO_ERROR)
					goto read_error;
				if (scan == PATTERN_SCAN_FOUND) {
					write_off = expected_wr;
					write_family = family;
					break;
				}
			}
		}
	}
	if (write_off == 0) {
		/* LTO builds can place SSL_write far away; scan every candidate and
		 * require the family's QUIC check so a random prologue cannot be
		 * attached. */
		for (size_t i = 0; i < family_count && write_off == 0; i++) {
			const struct tls_fp_family *family = &families[i];

			if (family->status == TLS_FP_STATUS_RETIRED)
				continue;
			if (!family->write_prologue || family->write_prologue_len == 0)
				continue;
			scan = find_quic_validated_offset(fd, scan_buf, BORINGSSL_SCAN_CHUNK,
											  (size_t)st.st_size, family,
											  family->write_prologue,
											  family->write_prologue_len,
											  &write_off);
			if (scan == PATTERN_SCAN_IO_ERROR)
				goto read_error;
			if (scan == PATTERN_SCAN_FOUND)
				write_family = family;
			else if (write_off == (size_t)-1)
				write_off = 0;
		}
	}
	if (write_off == 0 && read_off == 0) {
		if (verbose)
			fprintf(stderr, "BoringSSL: no read or write entry recognized in %s\n",
					binary_path);
		goto out;
	}

	result.ssl_write = write_off;
	result.ssl_do_handshake = hs_off;
	result.found = true;
	result.family = write_family ? write_family : read_family;
	if (result.family)
		result.source = result.family->version;
	if (result.ssl_read == 0) {
		fprintf(stderr,
				"Warning: BoringSSL read entry not recognized in %s; capturing writes only\n",
				binary_path);
	}
	if (verbose) {
		fprintf(stderr, "BoringSSL detected in %s (%s):\n", binary_path, result.source);
		fprintf(stderr, "  pattern family:          %s (%s)\n",
				result.family ? result.family->id : "none",
				result.family ? tls_fp_confidence_name(result.family->confidence) : "none");
		fprintf(stderr, "  SSL_do_handshake offset: 0x%lx\n", result.ssl_do_handshake);
		fprintf(stderr, "  SSL_read/peek offset:    0x%lx\n", result.ssl_read);
		fprintf(stderr, "  SSL_write offset:        0x%lx\n", result.ssl_write);
	}
	goto out;

read_error:
	fprintf(stderr, "Failed to read %s: %s\n", binary_path, strerror(errno));
out:
	free(scan_buf);
	close(fd);
	return result;
}

static error_t parse_arg(int key, char *arg, struct argp_state *state) {
	switch (key) {
	case 'p':
		env.pid = atoi(arg);
		break;
	case 'u':
		env.uid = atoi(arg);
		break;
	case 'c':
		env.comm = strdup(arg);
		break;
	case 'o':
		env.openssl = false;
		break;
	case 'g':
		env.gnutls = false;
		break;
	case 'n':
		env.nss = false;
		break;
	case 'h':
		env.handshake = true;
		break;
	case 'v':
		verbose = true;
		break;
	case EXTRA_LIB_KEY:
		env.extra_lib = strdup(arg);
		break;
	default:
		return ARGP_ERR_UNKNOWN;
	}
	return 0;
}

#define PERF_POLL_TIMEOUT_MS 100
#define warn(...) fprintf(stderr, __VA_ARGS__)

static struct argp argp = {
	opts,
	parse_arg,
	NULL,
	argp_program_doc
};

static int libbpf_print_fn(enum libbpf_print_level level, const char *format,
						   va_list args) {
	if (level == LIBBPF_DEBUG && !verbose)
		return 0;
	return vfprintf(stderr, format, args);
}

/* handle_lost_events removed - ring buffer doesn't have lost events like perf buffer */

static void sig_int(int signo) { 
	exiting = 1;
}

/* ------------------------------------------------------------------ */
/* capability accounting helpers                                       */
/* ------------------------------------------------------------------ */

static void set_failure_class(enum tls_attach_failure_class cls)
{
	/* Permission and fingerprint problems are more specific than the generic
	 * "nothing attached"; keep the first specific cause. */
	if (caps.failure_class == TLS_ATTACH_OK ||
		caps.failure_class == TLS_ATTACH_NO_PROBE)
		caps.failure_class = cls;
}

static void record_attach_failure(enum tls_api_slot slot, const char *sym,
								  int err, bool required)
{
	char detail[96];
	enum tls_api_state state;
	const char *desc = strerror(err > 0 ? err : -err);

	if (err == EACCES || err == EPERM) {
		state = TLS_API_PERMISSION_DENIED;
		if (required)
			set_failure_class(TLS_ATTACH_PERMISSION);
	} else if (err == ENOENT || err == ESRCH) {
		state = TLS_API_ATTACH_FAILED;
		if (required)
			set_failure_class(TLS_ATTACH_SYMBOL_MISSING);
	} else {
		state = TLS_API_ATTACH_FAILED;
	}
	snprintf(detail, sizeof(detail), "attach failed: %s", desc);
	capture_caps_set_api(&caps, slot, state, detail);
	/* Only a failed core path names the root cause; an absent optional API on
	 * an older runtime must not become the reported failure reason. */
	if (required && !caps.failure_detail[0])
		snprintf(caps.failure_detail, sizeof(caps.failure_detail), "%s: %s",
				 sym, desc);
	attach_failures++;
}

/*
 * Attach one symbol/offset probe and record why it failed.
 *
 * Symbol presence is checked from the target ELF first: libbpf reports the
 * same -ENOENT for "symbol does not exist" and for some resolution failures,
 * which used to make "OpenSSL is too old for SSL_write_ex2" indistinguishable
 * from "we failed to probe a symbol that exists". A present-but-unattachable
 * symbol is a real capture hole; an absent optional symbol is not.
 */
static int attach_api_symbol(struct tls_capture_bpf *skel, struct bpf_link **link,
							 struct bpf_program *prog, const char *lib,
							 const char *sym, enum tls_api_slot slot,
							 bool retprobe, bool required)
{
	LIBBPF_OPTS(bpf_uprobe_opts, uprobe_opts, .func_name = sym,
				.retprobe = retprobe);
	bool present = false, in_dynsym = false;
	int presence;

	*link = NULL;
	presence = tls_elf_symbol_present(lib, sym, &present, &in_dynsym);
	if (presence == 0 && !present) {
		capture_caps_set_api(&caps, slot, TLS_API_SYMBOL_MISSING,
							 "symbol not present in target ELF");
		if (required) {
			set_failure_class(TLS_ATTACH_SYMBOL_MISSING);
			if (!caps.failure_detail[0])
				snprintf(caps.failure_detail, sizeof(caps.failure_detail),
						 "%s: symbol not present", sym);
		}
		attach_failures++;
		return -ENOENT;
	}

	*link = bpf_program__attach_uprobe_opts(prog, env.pid, lib, 0,
											&uprobe_opts);
	if (!*link) {
		record_attach_failure(slot, sym, errno, required);
		return -errno;
	}
	attached_probes++;
	return 0;
}

/* Attach the enter+return pair. Both are required: an enter-only hook cannot
 * read the returned byte count, and a return-only hook has no buffer. */
static bool attach_api_pair(struct tls_capture_bpf *skel,
							enum tls_api_slot slot, const char *lib,
							const char *sym,
							struct bpf_link **enter_link,
							struct bpf_program *enter_prog,
							struct bpf_link **exit_link,
							struct bpf_program *exit_prog,
							const char *source_note, bool required)
{
	int enter_rc = attach_api_symbol(skel, enter_link, enter_prog, lib, sym,
									 slot, false, required);
	int exit_rc = attach_api_symbol(skel, exit_link, exit_prog, lib, sym,
									slot, true, required);

	if (enter_rc == 0 && exit_rc == 0) {
		capture_caps_set_api(&caps, slot, TLS_API_ATTACHED, source_note);
		return true;
	}
	return false;
}

/* Record a real coverage loss: the symbol exists but no plaintext hook could
 * be installed. Absent optional symbols are not gaps (older runtimes). */
static void add_gap_if_unprobeable(enum tls_api_slot slot, const char *api,
								   const char *kind)
{
	struct tls_api_cap *cap = capture_caps_api(&caps, slot);

	if (!cap)
		return;
	if (cap->state == TLS_API_PERMISSION_DENIED ||
		cap->state == TLS_API_ATTACH_FAILED) {
		capture_caps_add_gap(&caps, api, kind, false, cap->detail);
	}
}

/*
 * Attach the OpenSSL family.
 *
 * Best-effort per symbol: an older/newer OpenSSL may lack SSL_write_ex,
 * SSL_write_ex2 (3.3+) or SSL_sendfile (3.0+), and that must not stop
 * SSL_read/SSL_write from being attached. Every attempt is recorded in
 * `caps` with enough detail to tell "runtime does not have this API" apart
 * from "we could not attach an API the runtime has".
 */
int attach_openssl(struct tls_capture_bpf *skel, const char *lib) {
	int before = attach_failures;
	bool ok;

	if (!caps.openssl_version_found) {
		bool found = false;

		/* OpenSSL 3.x keeps the version banner in libcrypto, not libssl. */
		if (tls_detect_version_banner(lib, "OpenSSL ",
									  caps.openssl_version,
									  sizeof(caps.openssl_version),
									  &found) == 0 && found) {
			caps.openssl_version_found = true;
		} else if (tls_detect_version_banner(lib, "LibreSSL ",
										  caps.openssl_version,
										  sizeof(caps.openssl_version),
										  &found) == 0 && found) {
			caps.openssl_version_found = true;
		}
	}

	ok = attach_api_pair(skel, TLS_API_SSL_WRITE, lib, "SSL_write",
						 &skel->links.probe_SSL_rw_enter,
						 skel->progs.probe_SSL_rw_enter,
						 &skel->links.probe_SSL_write_exit,
						 skel->progs.probe_SSL_write_exit, "SSL_write", true);
	if (ok) {
		core_write_attached = 1;
		caps.core_write = true;
		caps.core_write_source = "SSL_write";
	}

	ok = attach_api_pair(skel, TLS_API_SSL_READ, lib, "SSL_read",
						 &skel->links.probe_SSL_rw_enter,
						 skel->progs.probe_SSL_rw_enter,
						 &skel->links.probe_SSL_read_exit,
						 skel->progs.probe_SSL_read_exit, "SSL_read", true);
	if (ok) {
		core_read_attached = 1;
		caps.core_read = true;
		caps.core_read_source = "SSL_read";
	}

	ok = attach_api_pair(skel, TLS_API_SSL_WRITE_EX, lib, "SSL_write_ex",
						 &skel->links.probe_SSL_write_ex_enter,
						 skel->progs.probe_SSL_write_ex_enter,
						 &skel->links.probe_SSL_write_ex_exit,
						 skel->progs.probe_SSL_write_ex_exit, "SSL_write_ex", false);
	add_gap_if_unprobeable(TLS_API_SSL_WRITE_EX, "SSL_write_ex",
						   "plaintext_api_unattached");

	ok = attach_api_pair(skel, TLS_API_SSL_READ_EX, lib, "SSL_read_ex",
						 &skel->links.probe_SSL_read_ex_enter,
						 skel->progs.probe_SSL_read_ex_enter,
						 &skel->links.probe_SSL_read_ex_exit,
						 skel->progs.probe_SSL_read_ex_exit, "SSL_read_ex", false);
	add_gap_if_unprobeable(TLS_API_SSL_READ_EX, "SSL_read_ex",
						   "plaintext_api_unattached");

	/* OpenSSL 3.3+: SSL_write_ex2(SSL*, buf, num, uint64_t flags, size_t*
	 * written). QUIC streams go through this API (SSL_WRITE_FLAG_CONCLUDE);
	 * the plaintext is still in (buf, num), so it is a normal capture path,
	 * but it needs its own probe pair because arg 4 is flags, not a pointer. */
	ok = attach_api_pair(skel, TLS_API_SSL_WRITE_EX2, lib, "SSL_write_ex2",
						 &skel->links.probe_SSL_write_ex2_enter,
						 skel->progs.probe_SSL_write_ex2_enter,
						 &skel->links.probe_SSL_write_ex2_exit,
						 skel->progs.probe_SSL_write_ex2_exit, "SSL_write_ex2", false);
	if (ok) {
		caps.quic_write_ex2_attached = true;
	}
	add_gap_if_unprobeable(TLS_API_SSL_WRITE_EX2, "SSL_write_ex2",
						   "plaintext_api_unattached");

	/* SSL_sendfile (OpenSSL 3.0+, kTLS): plaintext never appears in a
	 * user-space argument. A counter-only probe reports *use*; the payload is
	 * an explicit capability gap, never a fabricated event. */
	{
		bool present = false, in_dynsym = false;

		if (tls_elf_symbol_present(lib, "SSL_sendfile", &present,
								   &in_dynsym) == 0) {
			caps.ssl_sendfile_present = present;
			if (!present) {
				capture_caps_set_api(&caps, TLS_API_SSL_SENDFILE,
									 TLS_API_SYMBOL_MISSING,
									 "not exported (OpenSSL < 3.0 or kTLS-disabled build)");
			} else if (attach_api_symbol(skel,
										 &skel->links.probe_SSL_sendfile_enter,
										 skel->progs.probe_SSL_sendfile_enter,
										 lib, "SSL_sendfile",
										 TLS_API_SSL_SENDFILE, false,
										 false) == 0) {
				caps.ssl_sendfile_hooked = true;
				capture_caps_set_api(&caps, TLS_API_SSL_SENDFILE,
									 TLS_API_UNHOOKABLE,
									 "counter-only: kTLS zero-copy has no plaintext argument");
			}
		}
		if (caps.ssl_sendfile_present) {
			capture_caps_add_gap(&caps, "SSL_sendfile", "ktls_zero_copy", false,
								 "OpenSSL 3.0+ kTLS sendfile bypasses SSL_write; "
								 "call usage is counted, plaintext is not recoverable");
		}
	}

	ok = attach_api_pair(skel, TLS_API_SSL_HANDSHAKE, lib, "SSL_do_handshake",
						 &skel->links.probe_SSL_do_handshake_enter,
						 skel->progs.probe_SSL_do_handshake_enter,
						 &skel->links.probe_SSL_do_handshake_exit,
						 skel->progs.probe_SSL_do_handshake_exit,
						 "SSL_do_handshake", false);

	if (attach_failures == before) {
		fprintf(stderr, "tls_capture: all OpenSSL symbols attached\n");
	} else {
		fprintf(stderr,
				"Warning: tls_capture could not attach %d OpenSSL symbol(s); the remaining symbols are active\n",
				attach_failures - before);
	}

	return 0;
}

int attach_gnutls(struct tls_capture_bpf *skel, const char *lib) {
	ATTACH_UPROBE_CHECKED(skel, lib, gnutls_record_send, probe_SSL_rw_enter);
	ATTACH_URETPROBE_CHECKED(skel, lib, gnutls_record_send, probe_SSL_write_exit);
	ATTACH_UPROBE_CHECKED(skel, lib, gnutls_record_recv, probe_SSL_rw_enter);
	ATTACH_URETPROBE_CHECKED(skel, lib, gnutls_record_recv, probe_SSL_read_exit);
	core_write_attached |= 1;
	core_read_attached |= 1;
	caps.core_write = caps.core_read = true;
	caps.core_write_source = "gnutls_record_send";
	caps.core_read_source = "gnutls_record_recv";
	capture_caps_set_api(&caps, TLS_API_GNUTLS, TLS_API_ATTACHED,
						 "gnutls_record_send/recv");

	return 0;
}

int attach_nss(struct tls_capture_bpf *skel, const char *lib) {
	ATTACH_UPROBE_CHECKED(skel, lib, PR_Write, probe_SSL_rw_enter);
	ATTACH_URETPROBE_CHECKED(skel, lib, PR_Write, probe_SSL_write_exit);
	ATTACH_UPROBE_CHECKED(skel, lib, PR_Send, probe_SSL_rw_enter);
	ATTACH_URETPROBE_CHECKED(skel, lib, PR_Send, probe_SSL_write_exit);
	ATTACH_UPROBE_CHECKED(skel, lib, PR_Read, probe_SSL_rw_enter);
	ATTACH_URETPROBE_CHECKED(skel, lib, PR_Read, probe_SSL_read_exit);
	ATTACH_UPROBE_CHECKED(skel, lib, PR_Recv, probe_SSL_rw_enter);
	ATTACH_URETPROBE_CHECKED(skel, lib, PR_Recv, probe_SSL_read_exit);
	core_write_attached |= 1;
	core_read_attached |= 1;
	caps.core_write = caps.core_read = true;
	caps.core_write_source = "NSS PR_Write/PR_Send";
	caps.core_read_source = "NSS PR_Read/PR_Recv";
	capture_caps_set_api(&caps, TLS_API_NSS, TLS_API_ATTACHED,
						 "NSS PR_Read/PR_Write");

	return 0;
}

int attach_openssl_by_offset(struct tls_capture_bpf *skel, const char *lib,
							 struct boringssl_offsets *offsets) {
	int write_ok = 0;
	int read_ok = 0;

	if (offsets->ssl_write != 0) {
		int enter, exit;
		ATTACH_UPROBE_OFFSET(skel, lib, offsets->ssl_write, probe_SSL_rw_enter);
		enter = skel->links.probe_SSL_rw_enter != NULL;
		ATTACH_URETPROBE_OFFSET(skel, lib, offsets->ssl_write, probe_SSL_write_exit);
		exit = skel->links.probe_SSL_write_exit != NULL;
		write_ok = enter && exit;
		if (!write_ok)
			attach_failures++;
	}
	if (offsets->ssl_read != 0) {
		int enter, exit;
		ATTACH_UPROBE_OFFSET(skel, lib, offsets->ssl_read, probe_SSL_rw_enter);
		enter = skel->links.probe_SSL_rw_enter != NULL;
		/* SSL_peek and SSL_read share the (ssl, buf, num) argument layout and
		 * both return the copied byte count, so the same read exit probe is
		 * correct for the Bun 1.4 read entry. */
		ATTACH_URETPROBE_OFFSET(skel, lib, offsets->ssl_read, probe_SSL_read_exit);
		exit = skel->links.probe_SSL_read_exit != NULL;
		read_ok = enter && exit;
		if (!read_ok)
			attach_failures++;
	}
	core_write_attached |= write_ok;
	core_read_attached |= read_ok;
	caps.core_write = core_write_attached != 0;
	caps.core_read = core_read_attached != 0;
	if (write_ok) {
		caps.core_write_source = "SSL_write (file offset)";
		capture_caps_set_api(&caps, TLS_API_SSL_WRITE, TLS_API_ATTACHED,
							 offsets->source);
	} else if (offsets->ssl_write != 0) {
		capture_caps_set_api(&caps, TLS_API_SSL_WRITE, TLS_API_ATTACH_FAILED,
							 "file-offset attach failed");
	}
	if (read_ok) {
		caps.core_read_source = offsets->read_is_peek ?
			"SSL_peek (file offset)" : "SSL_read (file offset)";
		capture_caps_set_api(&caps, TLS_API_SSL_READ, TLS_API_ATTACHED,
							 offsets->read_is_peek ? "SSL_peek offset" :
							 "SSL_read offset");
	} else if (offsets->ssl_read != 0) {
		capture_caps_set_api(&caps, TLS_API_SSL_READ, TLS_API_ATTACH_FAILED,
							 "file-offset attach failed");
	}
	if (!write_ok && !read_ok)
		set_failure_class(TLS_ATTACH_UNKNOWN_BUILD);

	/* BoringSSL does not have SSL_write_ex/SSL_read_ex, skip those. */

	if (env.handshake && offsets->ssl_do_handshake != 0) {
		ATTACH_UPROBE_OFFSET(skel, lib, offsets->ssl_do_handshake,
							 probe_SSL_do_handshake_enter);
		ATTACH_URETPROBE_OFFSET(skel, lib, offsets->ssl_do_handshake,
								 probe_SSL_do_handshake_exit);
	}

	fprintf(stderr,
			"BoringSSL offset attach: write=%s read=%s (%s)\n",
			write_ok ? "ok" : "unavailable",
			read_ok ? "ok" : "unavailable",
			offsets->read_is_peek ? "SSL_peek" : "SSL_read");
	return (write_ok || read_ok) ? 0 : -ENOENT;
}

/*
 * Find the path of a library using ldconfig.
 */
char *find_library_path(const char *libname) {
	char cmd[128];
	static char path[512];
	FILE *fp;

	// Construct the ldconfig command with grep
	snprintf(cmd, sizeof(cmd), "ldconfig -p | grep %s", libname);

	// Execute the command and read the output
	fp = popen(cmd, "r");
	if (fp == NULL) {
		perror("Failed to run ldconfig");
		return NULL;
	}

	// Read the first line of output which should have the library path
	if (fgets(path, sizeof(path) - 1, fp) != NULL) {
		// Extract the path from the ldconfig output
		char *start = strrchr(path, '>');
		if (start && *(start + 1) == ' ') {
			memmove(path, start + 2, strlen(start + 2) + 1);
			char *end = strchr(path, '\n');
			if (end) {
				*end = '\0';  // Null-terminate the path
			}
			pclose(fp);
			return path;
		}
	}

	pclose(fp);
	return NULL;
}

// Global buffer allocated once and reused
static char *event_buf = NULL;


static bool comm_list_matches(const char *comm, const char *list);

/*
 * `-c` is a process selector, not the TLS thread name. Bun names its TLS
 * worker "HTTP Client", so comparing the event comm directly would silently
 * discard every captured event for a target whose main executable matches
 * `-c claude`. Resolve the process comm from /proc and fall back to the event
 * comm only when the process is gone.
 */
static bool event_process_matches_filter(const struct probe_SSL_data_t *event)
{
	char path[64];
	char comm[64];
	FILE *fp;

	if (!env.comm)
		return true;
	if (comm_list_matches(event->comm, env.comm))
		return true;
	snprintf(path, sizeof(path), "/proc/%d/comm", (int)event->pid);
	fp = fopen(path, "r");
	if (fp) {
		bool matched = false;
		if (fgets(comm, sizeof(comm), fp)) {
			comm[strcspn(comm, "\n")] = '\0';
			matched = comm_list_matches(comm, env.comm);
		}
		fclose(fp);
		if (matched)
			return true;
	}
	return comm_list_matches(event->comm, env.comm);
}

/* Emit one TLS event. Returns true only when the event was actually written,
 * so the capture-health counters never claim events that the process filter
 * dropped. */
static bool print_event(struct probe_SSL_data_t *event, const char *evt) {
	static unsigned long long start = 0;  // Use static to retain value across function calls
	unsigned int buf_size;

	// Safety check for global buffer
	if (!event_buf) {
		fprintf(stderr, "Error: global buffer not allocated\n");
		return false;
	}

	// Use the actual bytes copied from eBPF
	if (event->buf_filled == 1) {
		buf_size = event->buf_size;
		// Additional safety check to prevent buffer overflow
		if (buf_size > MAX_BUF_SIZE) {
			buf_size = MAX_BUF_SIZE;
		}
		if (buf_size > 0) {
			memcpy(event_buf, event->buf, buf_size);
			event_buf[buf_size] = '\0';  // Null terminate
		}
	} else {
		buf_size = 0;
	}

	if (!event_process_matches_filter(event)) {
		return false;
	}

	if (start == 0) {
		start = event->timestamp_ns;
	}

	char *rw_event[] = {
		"READ/RECV",
		"WRITE/SEND",
		"HANDSHAKE"
	};

	// Start JSON object
	printf("{");
	
	// Basic fields - always include all fields
	printf("\"function\":\"%s\",", rw_event[event->rw]);
	printf("\"timestamp_ns\":%llu,", event->timestamp_ns);
	printf("\"comm\":"); json_print_str(event->comm); printf(",");
	printf("\"pid\":%d,", event->pid);
	printf("\"len\":%u,", event->len);
	printf("\"buf_size\":%u,", buf_size);

	// Always include extra fields (UID, TID)
	printf("\"uid\":%d,", event->uid);
	printf("\"tid\":%d,", event->tid);
	/* Connection identity: same SSL* within a session, distinct across
	 * concurrent sessions multiplexed onto one tid. */
	printf("\"ssl_ptr\":%llu,", (unsigned long long)event->ssl_ptr);

	// Always include latency field
	if (event->delta_ns) {
		printf("\"latency_ms\":%.3f,", (double)event->delta_ns / 1000000);
	} else {
		printf("\"latency_ms\":0,");
	}

	// Always include handshake field
	printf("\"is_handshake\":%s,", event->is_handshake ? "true" : "false");

	/* Payload fields. `data` remains the legacy display field; `data_b64`
	 * is the authoritative byte representation (include/payload_json.h).
	 * Both fields are emitted here so `truncated`/`bytes_lost` are counted
	 * once, in raw bytes (base64 padding is never part of the payload). */
	json_print_payload_fields(stdout, (const unsigned char *)event_buf, buf_size,
				  event->len);

	// Close JSON object
	printf("}\n");
	// fflush deferred to main loop polling
	return true;
}

/*
 * Resolve the target executable when the caller did not pass --binary-path.
 *
 * Static BoringSSL links the TLS entry points into the agent binary itself, so
 * the library search for libssl.so finds nothing. Resolving /proc/<pid>/exe
 * (or the first process whose comm matches one of the -c names) lets the
 * BoringSSL pattern scan run without requiring a second CLI option.
 */
static int read_exe_path(pid_t pid, char *out, size_t out_len)
{
	char link[64];
	ssize_t n;

	snprintf(link, sizeof(link), "/proc/%d/exe", (int)pid);
	n = readlink(link, out, out_len - 1);
	if (n <= 0)
		return -1;
	out[n] = '\0';
	return 0;
}

static bool comm_list_matches(const char *comm, const char *list)
{
	char copy[256];
	char *save = NULL;
	char *token;

	if (!comm || !list || list[0] == '\0')
		return false;
	snprintf(copy, sizeof(copy), "%s", list);
	for (token = strtok_r(copy, ",", &save); token;
		 token = strtok_r(NULL, ",", &save)) {
		while (*token == ' ' || *token == '\t')
			token++;
		size_t len = strlen(token);
		while (len > 0 && (token[len - 1] == ' ' || token[len - 1] == '\t'))
			token[--len] = '\0';
		/* The kernel comm is truncated and comes from the executable
		 * basename: `claude.exe` must match the `claude` filter. */
		if (len > 0 && strncmp(comm, token, len) == 0 &&
			(comm[len] == '\0' || comm[len] == '.'))
			return true;
	}
	return false;
}

static int resolve_target_binary(char *out, size_t out_len)
{
	struct dirent *entry;
	DIR *proc;

	if (env.pid > 0)
		return read_exe_path(env.pid, out, out_len);
	if (!env.comm)
		return -1;

	proc = opendir("/proc");
	if (!proc)
		return -1;
	while ((entry = readdir(proc)) != NULL) {
		char path[64];
		char comm[64];
		FILE *fp;
		pid_t pid;

		if (entry->d_name[0] < '0' || entry->d_name[0] > '9')
			continue;
		pid = (pid_t)atoi(entry->d_name);
		if (pid <= 0)
			continue;
		snprintf(path, sizeof(path), "/proc/%d/comm", (int)pid);
		fp = fopen(path, "r");
		if (!fp)
			continue;
		if (!fgets(comm, sizeof(comm), fp)) {
			fclose(fp);
			continue;
		}
		fclose(fp);
		comm[strcspn(comm, "\n")] = '\0';
		if (!comm_list_matches(comm, env.comm))
			continue;
		if (read_exe_path(pid, out, out_len) == 0) {
			closedir(proc);
			return 0;
		}
	}
	closedir(proc);
	return -1;
}

/*
 * Wait briefly for the -c process to appear. `record -c claude` attaches the
 * probe before the user starts the agent; without this retry the static
 * BoringSSL binary would be resolved once, miss, and never be scanned.
 */
static int wait_for_target_binary(char *out, size_t out_len)
{
	const char *configured = getenv("MTAGENTLENS_TLS_TARGET_WAIT_MS");
	int wait_ms = configured ? atoi(configured) : (env.comm ? 5000 : 0);

	if (wait_ms < 0)
		wait_ms = 0;
	for (int elapsed = 0;; elapsed += 100) {
		if (resolve_target_binary(out, out_len) == 0)
			return 0;
		if (elapsed >= wait_ms)
			return -1;
		usleep(100 * 1000);
	}
}

static int handle_event(void *ctx, void *data, size_t data_sz) {
	struct probe_SSL_data_t *e = data;

	(void)ctx;
	(void)data_sz;
	if (e->is_handshake) {
		if (env.handshake && print_event(e, "ringbuf_SSL_do_handshake")) {
			caps.events_handshake++;
			caps.events_emitted++;
		}
	} else {
		if (print_event(e, "ringbuf_SSL_rw")) {
			if (e->rw == 1)
				caps.events_write++;
			else
				caps.events_read++;
			caps.events_emitted++;
		}
	}
	return 0;
}

int main(int argc, char **argv) {
	LIBBPF_OPTS(bpf_object_open_opts, open_opts);
	struct tls_capture_bpf *obj = NULL;
	struct ring_buffer *rb = NULL;
	int err;

	err = argp_parse(&argp, argc, argv, 0, NULL, NULL);
	if (err)
		return err;

	capture_caps_init(&caps);
	fingerprint_strict = getenv("MTAGENTLENS_TLS_FINGERPRINT_STRICT") != NULL;

	// Set locale for UTF-8 support
	setlocale(LC_ALL, "");

	libbpf_set_print(libbpf_print_fn);

	obj = tls_capture_bpf__open_opts(&open_opts);
	if (!obj) {
		FAIL("failed to open BPF object\n");
	}

	obj->rodata->targ_uid = env.uid;
	obj->rodata->targ_pid = env.pid == INVALID_PID ? 0 : env.pid;

	err = tls_capture_bpf__load(obj);
	if (err) {
		FAIL("failed to load BPF object: %d\n", err);
	}

	// Allocate global buffer once
	event_buf = malloc(MAX_BUF_SIZE + 1);
	if (!event_buf) {
		warn("failed to allocate event buffer\n");
		err = -ENOMEM;
		goto cleanup;
	}

	if (env.openssl) {
		char *openssl_path = find_library_path("libssl.so");
		if (verbose) {
			fprintf(stderr, "OpenSSL path: %s\n", openssl_path ? openssl_path : "not found");
		}
		if (openssl_path) {
			attach_openssl(obj, openssl_path);
		} else {
			warn("OpenSSL library not found\n");
			if (caps.failure_class == TLS_ATTACH_OK)
				caps.failure_class = TLS_ATTACH_SYMBOL_MISSING;
			if (!caps.failure_detail[0])
				snprintf(caps.failure_detail,
						 sizeof(caps.failure_detail),
						 "libssl.so was not found by ldconfig");
		}
	}
	if (env.gnutls) {
		char *gnutls_path = find_library_path("libgnutls.so");
		if (verbose) {
			fprintf(stderr, "GnuTLS path: %s\n", gnutls_path ? gnutls_path : "not found");
		}
		if (gnutls_path) {
			attach_gnutls(obj, gnutls_path);
		} else {
			warn("GnuTLS library not found\n");
		}
	}
	if (env.nss) {
		char *nss_path = find_library_path("libnspr4.so");
		if (verbose) {
			fprintf(stderr, "NSS path: %s\n", nss_path ? nss_path : "not found");
		}
		if (nss_path) {
			attach_nss(obj, nss_path);
		} else {
			warn("NSS library not found\n");
		}
	}

	// Handle custom binary path for statically-linked SSL (e.g., NVM Node.js, Bun apps).
	// With no explicit path, resolve /proc/<pid>/exe (or the -c process) so static
	// BoringSSL builds are not silently left unattached.
	char auto_target[PATH_MAX];
	const char *target_binary = env.extra_lib;
	if (!target_binary &&
		wait_for_target_binary(auto_target, sizeof(auto_target)) == 0) {
		target_binary = auto_target;
		if (verbose)
			fprintf(stderr, "Resolved target binary: %s\n", target_binary);
	}
	if (target_binary) {
		caps.target_resolved = true;
		snprintf(caps.target_path, sizeof(caps.target_path), "%.511s",
				 target_binary);
		if (verbose) {
			fprintf(stderr, "Attaching to binary: %s\n", target_binary);
		}
		/* First try symbol-based attachment (works for binaries with symbols,
		 * e.g. statically linked Node/OpenSSL). */
		LIBBPF_OPTS(bpf_uprobe_opts, test_opts, .func_name = "SSL_write",
					.retprobe = false);
		struct bpf_link *test_link = bpf_program__attach_uprobe_opts(
			obj->progs.probe_SSL_rw_enter, env.pid, target_binary, 0, &test_opts);
		if (test_link) {
			/* Symbol found - use standard symbol-based attachment. */
			bpf_link__destroy(test_link);
			caps.target_symbol_attach = true;
			if (verbose)
				fprintf(stderr, "Using symbol-based attachment for %s\n", target_binary);
			attach_openssl(obj, target_binary);
		} else {
			/* Stripped/static BoringSSL: resolve the build identity, consult
			 * the versioned fingerprint registry, and only fall back to the
			 * guarded byte-pattern families when the registry has no match. */
			struct tls_fp_registry registry = *tls_fp_builtin_registry();
			const char *registry_path =
				getenv("MTAGENTLENS_TLS_FINGERPRINT_REGISTRY");
			bool registry_ok = true;
			bool explicit_fp_failure = false;

			if (verbose)
				fprintf(stderr, "Symbols not found, trying BoringSSL pattern detection...\n");

			if (registry_path && registry_path[0]) {
				if (tls_fp_load_registry(&registry, registry_path) == 0) {
					caps.registry_external = true;
				} else {
					registry_ok = false;
					caps.fp.status = TLS_FP_RESOLVE_REGISTRY_ERROR;
					snprintf(caps.fp.detail, sizeof(caps.fp.detail), "%s",
							 registry.error);
					caps.fp_resolved = true;
					caps.failure_class = TLS_ATTACH_REGISTRY_ERROR;
					snprintf(caps.failure_detail, sizeof(caps.failure_detail),
							 "%s", registry.error);
					fprintf(stderr,
							"Fingerprint registry error: %s\n", registry.error);
					explicit_fp_failure = true;
				}
			}

			if (registry_ok) {
				if (tls_fp_identify(target_binary, &caps.identity) == 0) {
					caps.identity_known = true;
					tls_fp_resolve_in(&registry, target_binary,
									  &caps.identity, &caps.fp);
					caps.fp_resolved = true;
					if (caps.fp.status == TLS_FP_RESOLVE_MATCH) {
						struct boringssl_offsets fp_offsets = {
							.found = true,
							.ssl_write = caps.fp.entry->write_offset,
							.ssl_read = caps.fp.entry->read_offset,
							.ssl_do_handshake =
								caps.fp.entry->handshake_offset,
							.read_is_peek = caps.fp.entry->read_is_peek,
							.source = "fingerprint registry (verified)",
							.family = NULL,
						};
						fprintf(stderr,
								"Fingerprint registry verified %s; attaching by recorded offsets...\n",
								caps.fp.entry->id);
						attach_openssl_by_offset(obj, target_binary,
												 &fp_offsets);
					} else if (caps.fp.status ==
							   TLS_FP_RESOLVE_GUARD_MISMATCH) {
						caps.failure_class =
							TLS_ATTACH_FINGERPRINT_MISMATCH;
						snprintf(caps.failure_detail,
								 sizeof(caps.failure_detail), "%s",
								 caps.fp.detail);
						fprintf(stderr,
								"Fingerprint guard mismatch; refusing heuristic attach: %s\n",
								caps.fp.detail);
						explicit_fp_failure = true;
					} else if (caps.fp.status ==
							   TLS_FP_RESOLVE_IDENTITY_ERROR) {
						caps.failure_class = TLS_ATTACH_REGISTRY_ERROR;
						snprintf(caps.failure_detail,
								 sizeof(caps.failure_detail), "%s",
								 caps.fp.detail);
						fprintf(stderr, "Fingerprint identity error: %s\n",
								caps.fp.detail);
						explicit_fp_failure = true;
					}
				} else {
					caps.failure_class = TLS_ATTACH_TARGET_UNRESOLVED;
					snprintf(caps.failure_detail,
							 sizeof(caps.failure_detail),
							 "cannot read target binary identity");
				}
			}

			if (!explicit_fp_failure &&
				fingerprint_strict && !(caps.fp_resolved &&
				caps.fp.status == TLS_FP_RESOLVE_MATCH)) {
				caps.failure_class = TLS_ATTACH_UNKNOWN_BUILD;
				if (!caps.failure_detail[0])
					snprintf(caps.failure_detail,
							 sizeof(caps.failure_detail),
							 "strict fingerprint mode: no verified registry entry for this build");
				fprintf(stderr,
						"Fingerprint strict mode: unknown build; refusing heuristic pattern attach\n");
				explicit_fp_failure = true;
			}

			if (!explicit_fp_failure) {
				struct boringssl_offsets offsets =
					find_boringssl_offsets(target_binary);
				if (offsets.found) {
					fprintf(stderr, "BoringSSL detected! Attaching by offset...\n");
					if (offsets.family) {
						caps.pattern_family = offsets.family->id;
						caps.pattern_version = offsets.family->version;
						caps.pattern_evidence = offsets.family->evidence;
						caps.pattern_confidence =
							offsets.family->confidence;
					}
					attach_openssl_by_offset(obj, target_binary, &offsets);
				} else {
					warn("Failed to attach to %s: no SSL symbols or BoringSSL patterns found\n",
						 target_binary);
					if (caps.failure_class == TLS_ATTACH_OK)
						caps.failure_class = TLS_ATTACH_UNKNOWN_BUILD;
					if (!caps.failure_detail[0])
						snprintf(caps.failure_detail,
								 sizeof(caps.failure_detail),
								 "no SSL symbols and no validated BoringSSL pattern family matched");
				}
			}
		}
	} else if ((env.pid > 0 || env.comm) && attached_probes == 0) {
		/* The caller named a target process but it never resolved (or only
		 * library probes were configured and none matched). Keep the reason
		 * explicit so a zero-event run is not mistaken for "no traffic". */
		caps.failure_class = TLS_ATTACH_TARGET_UNRESOLVED;
		snprintf(caps.failure_detail, sizeof(caps.failure_detail),
				 "configured target process/binary could not be resolved");
	}

	sync_caps_counts();
	if (attached_probes == 0) {
		if (caps.failure_class == TLS_ATTACH_OK)
			caps.failure_class = TLS_ATTACH_NO_PROBE;
		/* The shape is the existing CAPTURE_HEALTH diagnostic object; the
		 * added reason_class/api/fingerprint/gaps fields are what distinguish
		 * "unhooked API", "fingerprint mismatch", "QUIC/HTTP3", "no traffic"
		 * and "permission/symbol missing" downstream. */
		capture_diag_fprint_error(stderr, &caps);
		err = -ENODEV;
		goto cleanup;
	}
	capture_diag_fprint_probes(stderr, &caps);

	rb = ring_buffer__new(bpf_map__fd(obj->maps.rb), handle_event, NULL, NULL);
	if (!rb) {
		err = -errno;
		FAIL("failed to open ring buffer: %d\n", err);
	}

	if (signal(SIGINT, sig_int) == SIG_ERR || signal(SIGTERM, sig_int) == SIG_ERR) {
		warn("can't set signal handler: %s\n", strerror(errno));
		err = 1;
		goto cleanup;
	}

	while (!exiting) {
		err = ring_buffer__poll(rb, PERF_POLL_TIMEOUT_MS);
		if (err < 0 && err != -EINTR) {
			FAIL("error polling ring buffer: %s\n", strerror(-err));
		}

		/* Periodically check dropped event counter (every ~10s since timeout=100ms) */
		static int poll_count = 0;
		poll_count++;
            if (poll_count % 50 == 0) fflush(stdout);
		if (poll_count % 100 == 0) {
			__u64 reasons[TLS_DROP_REASON_MAX] = {};
			__u64 dropped = 0;
			int map_fd = bpf_map__fd(obj->maps.dropped_events);
			int ok = map_fd >= 0;
			for (__u32 key = 0; ok && key < TLS_DROP_REASON_MAX; key++) {
				if (bpf_map_lookup_elem(map_fd, &key, &reasons[key]) != 0)
					ok = 0;
				else
					dropped += reasons[key];
			}
			if (ok && dropped > 0) {
				fprintf(stderr, "{\"event\":\"RINGBUF_STATS\",\"dropped_events\":%llu}\n",
					(unsigned long long)dropped);
			}
		}

		err = 0;
	}

    tls_capture_bpf__detach(obj);
    ring_buffer__consume(rb);
    fflush(stdout);
	/* Final statistics: drop counts + per-API calls + the zero-event
	 * attribution. Same TLS_RINGBUF_STATS event the collector already stores
	 * in CAPTURE_HEALTH.diagnostics; only fields were added. */
	{
		__u64 reasons[TLS_DROP_REASON_MAX] = {};
		__u64 dropped = 0;
		int map_fd = bpf_map__fd(obj->maps.dropped_events);
		bool ok = map_fd >= 0;
		int calls_fd = bpf_map__fd(obj->maps.api_calls);
		bool calls_ok = calls_fd >= 0;

		for (__u32 key = 0; ok && key < TLS_DROP_REASON_MAX; key++) {
			if (bpf_map_lookup_elem(map_fd, &key, &reasons[key]) != 0)
				ok = false;
			else
				dropped += reasons[key];
		}
		for (__u32 key = 0; calls_ok && key < TLS_COUNTER_MAX; key++) {
			if (bpf_map_lookup_elem(calls_fd, &key,
									&caps.api_calls[key]) != 0)
				calls_ok = false;
		}
		if (ok) {
			caps.dropped_total = dropped;
			caps.ringbuf_full_dropped = reasons[TLS_DROP_RINGBUF_FULL];
			caps.state_map_dropped = reasons[TLS_DROP_STATE_MAP_FAILED];
		}
		caps.counters_seen = calls_ok;
		sync_caps_counts();
		if (ok)
			capture_diag_fprint_stats(stderr, &caps);
	}

cleanup:
	if (event_buf) {
		free(event_buf);
		event_buf = NULL;
	}
	if (env.extra_lib) {
		free(env.extra_lib);
		env.extra_lib = NULL;
	}
	if (env.comm) {
		free(env.comm);
		env.comm = NULL;
	}
	ring_buffer__free(rb);
	tls_capture_bpf__destroy(obj);
	return err != 0;
}
