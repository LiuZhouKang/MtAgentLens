/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/*
 * Versioned fingerprint registry for statically linked TLS implementations.
 *
 * Two layers, deliberately separate:
 *
 *   1. Pattern families (`struct tls_fp_family`). Versioned prologue byte
 *      patterns derived from observed builds (Bun 1.3.x SSL_read, Bun 1.4.x
 *      SSL_peek, shared SSL_write). Adding a new family is adding table data,
 *      not new scanning code. These are the *guarded heuristic* layer: a
 *      family match is only accepted after the QUIC-method discriminator and
 *      an observed read/write delta validate it.
 *
 *   2. Build entries (`struct tls_fp_build_entry`). Exact-identity records
 *      keyed by SHA-256 (and/or ELF GNU build-id) with per-function file
 *      offsets and guard bytes read back from the target file. These are the
 *      *verified* layer: a match with passing guards promotes the capture to
 *      registry-verified; a guard mismatch is an explicit failure, never a
 *      silent fallback.
 *
 * Unknown builds stay explicit: `tls_fp_resolve_in()` returns
 * TLS_FP_RESOLVE_UNKNOWN_BUILD and callers must report that state. The
 * pattern layer may still attach (existing ADR-0020 behaviour) but only with
 * `confidence = observed/heuristic`, never as "verified".
 *
 * The build-entry file format is a strict TOML subset documented in
 * bpftools/CAPTURE_CONTRACT.md; see `tls_fp_load_registry()`.
 */
#ifndef __TLS_FINGERPRINT_H
#define __TLS_FINGERPRINT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define TLS_FP_SHA256_HEX_LEN 64
#define TLS_FP_BUILD_ID_HEX_MAX 128
#define TLS_FP_MAX_BUILD_ENTRIES 16
#define TLS_FP_MAX_GUARDS 4
#define TLS_FP_GUARD_MAX_BYTES 16
#define TLS_FP_PATTERN_MAX_BYTES 64
#define TLS_FP_MAX_DELTAS 4
#define TLS_FP_DETAIL_MAX 192

/* Confidence of a detection. VERIFIED requires an identity match plus guard
 * bytes; OBSERVED is a validated pattern family from a first-hand build;
 * HEURISTIC is anything weaker (never attached silently as verified). */
enum tls_fp_confidence {
	TLS_FP_CONFIDENCE_UNKNOWN = 0,
	TLS_FP_CONFIDENCE_HEURISTIC = 1,
	TLS_FP_CONFIDENCE_OBSERVED = 2,
	TLS_FP_CONFIDENCE_VERIFIED = 3,
};

enum tls_fp_entry_status {
	TLS_FP_STATUS_ACTIVE = 0,
	TLS_FP_STATUS_UNVERIFIED = 1,
	TLS_FP_STATUS_RETIRED = 2,
};

/* A byte window that must match the target file exactly. Offsets are absolute
 * file offsets. A guard is mandatory for every offset a build entry supplies:
 * an entry that cannot be re-validated is rejected by the loader. */
struct tls_fp_guard {
	uint64_t offset;
	uint8_t len;
	uint8_t bytes[TLS_FP_GUARD_MAX_BYTES];
	const char *label;
};

struct tls_fp_build_entry {
	char id[64];
	char runtime[32];
	char version[48];
	char arch[16];
	char evidence[192];
	char sha256[TLS_FP_SHA256_HEX_LEN + 1];
	char build_id[TLS_FP_BUILD_ID_HEX_MAX + 1];
	uint64_t size; /* 0 = any */
	uint64_t read_offset;
	uint64_t write_offset;
	uint64_t handshake_offset;
	bool read_is_peek;
	struct tls_fp_guard read_guards[TLS_FP_MAX_GUARDS];
	size_t read_guard_count;
	struct tls_fp_guard write_guards[TLS_FP_MAX_GUARDS];
	size_t write_guard_count;
	struct tls_fp_guard handshake_guards[TLS_FP_MAX_GUARDS];
	size_t handshake_guard_count;
	enum tls_fp_confidence confidence;
	enum tls_fp_entry_status status;
};

/* One versioned byte-pattern family. Patterns are plain data so the scanning
 * code in tls_capture.c stays independent of which builds are known. */
struct tls_fp_family {
	const char *id;
	const char *runtime;
	const char *version;
	const char *arch;
	const unsigned char *read_prologue;
	size_t read_prologue_len;
	bool read_is_peek;
	const unsigned char *write_prologue;
	size_t write_prologue_len;
	const unsigned char *handshake_prologue;
	size_t handshake_prologue_len;
	const uint64_t *write_read_deltas;
	size_t write_read_delta_count;
	uint64_t read_handshake_delta;
	const unsigned char *quic_check_a;
	size_t quic_check_a_len;
	const unsigned char *quic_check_b;
	size_t quic_check_b_len;
	bool quic_check_required;
	const char *evidence;
	enum tls_fp_confidence confidence;
	enum tls_fp_entry_status status;
};

struct tls_fp_identity {
	uint64_t size;
	char sha256[TLS_FP_SHA256_HEX_LEN + 1];
	char build_id[TLS_FP_BUILD_ID_HEX_MAX + 1];
	char arch[16];
	bool is_elf;
	bool has_build_id;
};

enum tls_fp_resolve_status {
	TLS_FP_RESOLVE_MATCH = 0,
	TLS_FP_RESOLVE_UNKNOWN_BUILD = 1,
	TLS_FP_RESOLVE_GUARD_MISMATCH = 2,
	TLS_FP_RESOLVE_IDENTITY_ERROR = 3,
	TLS_FP_RESOLVE_REGISTRY_ERROR = 4,
};

struct tls_fp_resolve {
	enum tls_fp_resolve_status status;
	const struct tls_fp_build_entry *entry; /* valid iff status == MATCH */
	int guards_checked;
	int guards_failed;
	char detail[TLS_FP_DETAIL_MAX];
};

struct tls_fp_registry {
	struct tls_fp_build_entry entries[TLS_FP_MAX_BUILD_ENTRIES];
	size_t count;
	bool external_loaded;
	char external_path[256];
	char error[TLS_FP_DETAIL_MAX];
};

/* Built-in pattern families (newest first). Always non-NULL; count > 0. */
const struct tls_fp_family *tls_fp_families(size_t *count);

/* Built-in exact-build entries. Empty by default (honest: no build identity
 * has been verified in-tree yet); external registries add entries. */
const struct tls_fp_registry *tls_fp_builtin_registry(void);

/*
 * Load a strict-TOML-subset registry file. Returns 0 on success, -1 on any
 * parse/IO/validation error and fills reg->error. Loading *replaces* the
 * caller's entries; callers normally start from *tls_fp_builtin_registry()
 * and append. See CAPTURE_CONTRACT.md for the accepted keys.
 */
int tls_fp_load_registry(struct tls_fp_registry *reg, const char *path);

/* File identity: size, full SHA-256, ELF GNU build-id (if present), arch. */
int tls_fp_identify(const char *path, struct tls_fp_identity *id);

/* Match identity against the registry and validate every guard of the entry
 * against `target_path` (the file the offsets refer to). */
int tls_fp_resolve_in(const struct tls_fp_registry *reg, const char *target_path,
		      struct tls_fp_identity *id, struct tls_fp_resolve *res);

/* Read back `guard_count` guards; returns number of mismatches, -1 on IO error. */
int tls_fp_validate_guards(const char *path, const struct tls_fp_guard *guards,
			   size_t guard_count, char *first_mismatch,
			   size_t mismatch_size);

int tls_fp_sha256_file(const char *path, char out_hex[TLS_FP_SHA256_HEX_LEN + 1]);
int tls_fp_sha256_buf(const void *data, size_t len,
		      char out_hex[TLS_FP_SHA256_HEX_LEN + 1]);

/* ELF queries. Return 0 on success, -1 on IO/malformed file. `found` is false
 * when the file is not an ELF or the symbol/build-id is absent. */
int tls_elf_build_id(const char *path, char *out_hex, size_t out_size, bool *found);
int tls_elf_symbol_present(const char *path, const char *symbol, bool *found,
			   bool *in_dynsym);
/* Find an ASCII needle in the file and copy the printable run starting at it.
 * `require_digit_after_needle` rejects lookalike banners (e.g. the literal
 * "OpenSSL default" is not a version banner). */
int tls_file_find_string(const char *path, const char *needle, char *out,
			 size_t out_size, bool require_digit_after_needle,
			 bool *found);

/*
 * Detect a TLS runtime version banner starting with `prefix` (e.g. "OpenSSL ").
 * OpenSSL 3.x stores OPENSSL_VERSION_TEXT in libcrypto, not libssl, so the
 * library file is scanned first and then its libcrypto siblings in the same
 * directory. Returns 0 on success (found may be false), -1 on IO error.
 */
int tls_detect_version_banner(const char *library_path, const char *prefix,
			      char *out, size_t out_size, bool *found);

const char *tls_fp_resolve_status_name(enum tls_fp_resolve_status status);
const char *tls_fp_confidence_name(enum tls_fp_confidence confidence);
const char *tls_fp_entry_status_name(enum tls_fp_entry_status status);

#endif /* __TLS_FINGERPRINT_H */
