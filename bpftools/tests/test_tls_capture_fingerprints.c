/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/*
 * Unit tests for the versioned fingerprint registry and the ELF identity /
 * symbol detection it keys on. No root, no eBPF, no target binary required.
 */
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

#include "tls_fingerprint.h"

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

/* ------------------------------------------------------------------ */
/* temp fixtures                                                       */
/* ------------------------------------------------------------------ */

static int make_temp_file(char *path, size_t path_size, size_t size)
{
	const char *dir = getenv("TMPDIR");
	int fd;

	if (!dir || dir[0] == '\0')
		dir = "/tmp";
	if (snprintf(path, path_size, "%s/mtl_fp_XXXXXX", dir) >= (int)path_size)
		return -1;
	fd = mkstemp(path);
	if (fd < 0)
		return -1;
	if (ftruncate(fd, (off_t)size) != 0) {
		close(fd);
		unlink(path);
		return -1;
	}
	return fd;
}

static int write_at(int fd, size_t offset, const void *data, size_t len)
{
	const unsigned char *p = data;

	while (len > 0) {
		ssize_t n = pwrite(fd, p, len, (off_t)offset);

		if (n < 0) {
			if (errno == EINTR)
				continue;
			return -1;
		}
		if (n == 0)
			return -1;
		p += n;
		offset += (size_t)n;
		len -= (size_t)n;
	}
	return 0;
}

static int create_registry_file(char *path, size_t path_size, const char *body)
{
	int fd = make_temp_file(path, path_size, 0);
	FILE *fp;

	if (fd < 0)
		return -1;
	close(fd);
	fp = fopen(path, "w");
	if (!fp) {
		unlink(path);
		return -1;
	}
	fputs(body, fp);
	fclose(fp);
	return 0;
}

static void format_guard_at(int fd, FILE *out, const char *key, size_t offset,
			    size_t len)
{
	unsigned char bytes[TLS_FP_GUARD_MAX_BYTES];
	size_t i;

	if (len > sizeof(bytes))
		len = sizeof(bytes);
	if (pread(fd, bytes, len, (off_t)offset) != (ssize_t)len)
		return;
	fprintf(out, "%s = \"0x%zx:", key, offset);
	for (i = 0; i < len; i++)
		fprintf(out, "%s%02x", i ? " " : "", bytes[i]);
	fputs("\"\n", out);
}

/* ------------------------------------------------------------------ */
/* SHA-256 / file identity                                             */
/* ------------------------------------------------------------------ */

static void test_sha256_vectors(void)
{
	char hex[TLS_FP_SHA256_HEX_LEN + 1];
	const char *long_msg =
		"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";

	tls_fp_sha256_buf("", 0, hex);
	check(strcmp(hex,
		     "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855") == 0,
	      "sha256(empty) vector");
	tls_fp_sha256_buf("abc", 3, hex);
	check(strcmp(hex,
		     "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") == 0,
	      "sha256(abc) vector");
	tls_fp_sha256_buf(long_msg, strlen(long_msg), hex);
	check(strcmp(hex,
		     "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1") == 0,
	      "sha256(long) vector");
}

static void test_file_identity(void)
{
	char path[256];
	char file_hex[TLS_FP_SHA256_HEX_LEN + 1];
	struct tls_fp_identity id;
	static const unsigned char payload[] = "identity-fixture";
	int fd;

	fd = make_temp_file(path, sizeof(path), sizeof(payload));
	if (fd < 0) {
		check(false, "identity fixture created");
		return;
	}
	if (write_at(fd, 0, payload, sizeof(payload)) != 0) {
		check(false, "identity fixture written");
		close(fd);
		unlink(path);
		return;
	}
	close(fd);

	check(tls_fp_identify(path, &id) == 0, "identify() reads the fixture");
	check(id.size == sizeof(payload), "identity records file size");
	tls_fp_sha256_file(path, file_hex);
	check(strcmp(file_hex, id.sha256) == 0,
	      "identify() sha256 equals tls_fp_sha256_file");
	check(!id.is_elf, "non-ELF fixture has is_elf=false");
	unlink(path);
}

/* ------------------------------------------------------------------ */
/* ELF build-id / symbol detection on the test executable itself       */
/* ------------------------------------------------------------------ */

static void test_elf_self_detection(void)
{
	char exe[512];
	char build_id[TLS_FP_BUILD_ID_HEX_MAX + 1];
	bool found = false;
	bool sym_found = false, in_dynsym = false;
	ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);

	if (n <= 0) {
		check(false, "/proc/self/exe readable");
		return;
	}
	exe[n] = '\0';

	check(tls_elf_build_id(exe, build_id, sizeof(build_id), &found) == 0,
	      "build-id read does not error on ELF64");
	check(found && build_id[0] != '\0',
	      "test executable carries a GNU build-id");

	check(tls_elf_symbol_present(exe, "main", &sym_found, &in_dynsym) == 0,
	      "symbol scan does not error on ELF64");
	check(sym_found, "symbol scan finds main in the test executable");

	sym_found = true;
	check(tls_elf_symbol_present(exe, "mtl_symbol_that_does_not_exist",
				     &sym_found, &in_dynsym) == 0,
	      "absent symbol scan does not error");
	check(!sym_found, "symbol scan rejects an absent symbol");
}

static void test_version_string_scan(void)
{
	char path[256];
	char out[96];
	bool found = false;
	int fd;
	static const char content[] =
		"padding\0OpenSSL 3.0.16 23 Apr 2024\0more";

	fd = make_temp_file(path, sizeof(path), sizeof(content));
	if (fd < 0) {
		check(false, "version-string fixture created");
		return;
	}
	if (write_at(fd, 0, content, sizeof(content)) != 0) {
		check(false, "version-string fixture written");
		close(fd);
		unlink(path);
		return;
	}
	close(fd);

	check(tls_file_find_string(path, "OpenSSL ", out, sizeof(out), true, &found) == 0 &&
	      found,
	      "finds the OpenSSL version string");
	check(strcmp(out, "OpenSSL 3.0.16 23 Apr 2024") == 0,
	      "version string stops at NUL");

	found = true;
	check(tls_file_find_string(path, "LibreSSL ", out, sizeof(out), true, &found) == 0 &&
	      !found,
	      "absent version string reports found=false");
	unlink(path);
}

/* ------------------------------------------------------------------ */
/* built-in pattern-family registry                                    */
/* ------------------------------------------------------------------ */

static void test_builtin_families(void)
{
	const struct tls_fp_family *families;
	size_t count = 0;

	families = tls_fp_families(&count);
	check(families != NULL && count >= 2,
	      "built-in registry has Bun 1.3 and 1.4 families");
	if (!families || count < 2)
		return;
	check(families[0].read_is_peek,
	      "newest family reads through SSL_peek (Bun 1.4)");
	check(!families[1].read_is_peek,
	      "older family reads through SSL_read (Bun 1.3)");
	for (size_t i = 0; i < count; i++) {
		check(families[i].write_prologue != NULL &&
			  families[i].write_prologue_len > 0,
		      "every family has a guarded SSL_write prologue");
		check(families[i].write_read_delta_count > 0 &&
			  families[i].write_read_deltas != NULL,
		      "every family has observed read/write deltas");
		check(families[i].quic_check_required &&
			  families[i].quic_check_a != NULL,
		      "every family requires the QUIC discriminator");
		check(families[i].evidence != NULL &&
			  families[i].evidence[0] != '\0',
		      "every family carries an evidence reference");
		check(families[i].confidence != TLS_FP_CONFIDENCE_UNKNOWN,
		      "every family declares a confidence level");
	}
}

/* ------------------------------------------------------------------ */
/* registry loader + guard validation                                  */
/* ------------------------------------------------------------------ */

static int write_registry(char *path, size_t path_size, const char *sha256,
			  const char *guard_read, const char *guard_write,
			  const char *extra)
{
	char body[2048];

	if (snprintf(body, sizeof(body),
		     "[[fingerprint]]\n"
		     "id = \"fixture-build\"\n"
		     "runtime = \"bun-boringssl\"\n"
		     "version = \"fixture 1.0\"\n"
		     "arch = \"x86_64\"\n"
		     "sha256 = \"%s\"\n"
		     "read_offset = 0x200\n"
		     "write_offset = 0x100\n"
		     "read_is_peek = false\n"
		     "confidence = \"verified\"\n"
		     "status = \"active\"\n"
		     "evidence = \"test-fixture\"\n"
		     "%s%s%s",
		     sha256, guard_read, guard_write, extra ? extra : "") >=
	    (int)sizeof(body))
		return -1;
	return create_registry_file(path, path_size, body);
}

static void test_registry_verified_match_and_guards(void)
{
	char fixture[256], registry_path[256], guard_read[128], guard_write[128];
	struct tls_fp_identity id;
	struct tls_fp_registry registry;
	struct tls_fp_resolve res;
	static const unsigned char read_bytes[4] = { 0xde, 0xad, 0xbe, 0xef };
	static const unsigned char write_bytes[3] = { 0x11, 0x22, 0x33 };
	int fd;

	fd = make_temp_file(fixture, sizeof(fixture), 4096);
	if (fd < 0) {
		check(false, "registry fixture created");
		return;
	}
	if (write_at(fd, 0x200, read_bytes, sizeof(read_bytes)) != 0 ||
		write_at(fd, 0x100, write_bytes, sizeof(write_bytes)) != 0) {
		check(false, "registry fixture written");
		close(fd);
		unlink(fixture);
		return;
	}
	close(fd);

	check(tls_fp_identify(fixture, &id) == 0, "fixture identity computed");
	snprintf(guard_read, sizeof(guard_read), "guard_read = \"0x200:de ad be ef\"\n");
	snprintf(guard_write, sizeof(guard_write), "guard_write = \"0x100:11 22 33\"\n");
	check(write_registry(registry_path, sizeof(registry_path), id.sha256,
			     guard_read, guard_write, NULL) == 0,
	      "registry file written");
	check(tls_fp_load_registry(&registry, registry_path) == 0,
	      "registry loads");
	check(registry.count == 1, "registry contains one entry");

	check(tls_fp_resolve_in(&registry, fixture, &id, &res) == 0,
	      "resolve runs");
	check(res.status == TLS_FP_RESOLVE_MATCH,
	      "identity+guards resolve to a verified match");
	check(res.entry && strcmp(res.entry->id, "fixture-build") == 0,
	      "resolved entry id is reported");
	check(res.guards_checked == 2 && res.guards_failed == 0,
	      "both guards were validated");

	unlink(fixture);
	unlink(registry_path);
}

static void test_registry_guard_mismatch_is_explicit(void)
{
	char fixture[256], registry_path[256], guard_read[128], guard_write[128];
	struct tls_fp_identity id;
	struct tls_fp_registry registry;
	struct tls_fp_resolve res;
	static const unsigned char read_bytes[4] = { 0xde, 0xad, 0xbe, 0xef };
	static const unsigned char write_bytes[3] = { 0x11, 0x22, 0x33 };
	static const unsigned char tampered[3] = { 0x11, 0x22, 0x00 };
	int fd;

	fd = make_temp_file(fixture, sizeof(fixture), 4096);
	if (fd < 0) {
		check(false, "mismatch fixture created");
		return;
	}
	write_at(fd, 0x200, read_bytes, sizeof(read_bytes));
	write_at(fd, 0x100, write_bytes, sizeof(write_bytes));
	close(fd);
	tls_fp_identify(fixture, &id);

	snprintf(guard_read, sizeof(guard_read), "guard_read = \"0x200:de ad be ef\"\n");
	snprintf(guard_write, sizeof(guard_write), "guard_write = \"0x100:11 22 33\"\n");
	write_registry(registry_path, sizeof(registry_path), id.sha256, guard_read,
		       guard_write, NULL);
	tls_fp_load_registry(&registry, registry_path);

	/* Same identity, one changed byte: must fail closed, not fall back. */
	fd = open(fixture, O_RDWR);
	check(fd >= 0 && write_at(fd, 0x100, tampered, sizeof(tampered)) == 0,
	      "tamper guard bytes");
	if (fd >= 0)
		close(fd);

	check(tls_fp_resolve_in(&registry, fixture, &id, &res) == 0,
	      "guard-mismatch resolve runs");
	check(res.status == TLS_FP_RESOLVE_GUARD_MISMATCH,
	      "guard mismatch is an explicit failure");
	check(res.guards_failed >= 1 && res.entry == NULL,
	      "guard mismatch does not yield an attachable entry");

	unlink(fixture);
	unlink(registry_path);
}

static void test_registry_unknown_build_and_bad_entries(void)
{
	char fixture[256], registry_path[256], guard_read[128], guard_write[128];
	struct tls_fp_identity id;
	struct tls_fp_registry registry;
	struct tls_fp_resolve res;
	static const unsigned char read_bytes[4] = { 1, 2, 3, 4 };
	static const unsigned char write_bytes[3] = { 5, 6, 7 };
	char zeros[TLS_FP_SHA256_HEX_LEN + 1];
	int fd;

	fd = make_temp_file(fixture, sizeof(fixture), 4096);
	if (fd < 0) {
		check(false, "unknown-build fixture created");
		return;
	}
	write_at(fd, 0x200, read_bytes, sizeof(read_bytes));
	write_at(fd, 0x100, write_bytes, sizeof(write_bytes));
	close(fd);
	tls_fp_identify(fixture, &id);

	memset(zeros, '0', TLS_FP_SHA256_HEX_LEN);
	zeros[TLS_FP_SHA256_HEX_LEN] = '\0';
	snprintf(guard_read, sizeof(guard_read), "guard_read = \"0x200:01 02 03 04\"\n");
	snprintf(guard_write, sizeof(guard_write), "guard_write = \"0x100:05 06 07\"\n");
	write_registry(registry_path, sizeof(registry_path), zeros, guard_read,
		       guard_write, NULL);
	tls_fp_load_registry(&registry, registry_path);
	check(tls_fp_resolve_in(&registry, fixture, &id, &res) == 0 &&
	      res.status == TLS_FP_RESOLVE_UNKNOWN_BUILD,
	      "unmatched identity is an explicit unknown_build");
	unlink(registry_path);

	/* An entry without an identity cannot be matched by version alone. */
	write_registry(registry_path, sizeof(registry_path), "",
			   guard_read, guard_write, NULL);
	check(tls_fp_load_registry(&registry, registry_path) == -1,
	      "identity-less entry is rejected");
	check(strstr(registry.error, "sha256") != NULL,
	      "rejection names the missing identity");
	unlink(registry_path);

	/* An entry without guards must never become attachable. */
	write_registry(registry_path, sizeof(registry_path), id.sha256, "", "",
			   NULL);
	check(tls_fp_load_registry(&registry, registry_path) == -1,
	      "guard-less entry is rejected");
	check(strstr(registry.error, "guard_read") != NULL,
	      "rejection names the missing guard");
	unlink(registry_path);

	/* Unknown keys are errors, not ignored. */
	write_registry(registry_path, sizeof(registry_path), id.sha256,
			   guard_read, guard_write, "bogus_key = \"x\"\n");
	check(tls_fp_load_registry(&registry, registry_path) == -1,
	      "unknown registry key is rejected");
	check(strstr(registry.error, "unknown key") != NULL,
	      "rejection names the unknown key");
	unlink(registry_path);

	unlink(fixture);
}

static void test_registry_build_id_keying(void)
{
	char exe[512];
	char registry_path[256];
	char build_id[TLS_FP_BUILD_ID_HEX_MAX + 1];
	char body[2048];
	bool found = false;
	struct tls_fp_registry registry;
	struct tls_fp_resolve res;
	struct tls_fp_identity id;
	int fd;
	ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);

	if (n <= 0) {
		check(false, "/proc/self/exe readable for build-id test");
		return;
	}
	exe[n] = '\0';
	if (tls_elf_build_id(exe, build_id, sizeof(build_id), &found) != 0 ||
		!found) {
		check(false, "test executable build-id available");
		return;
	}
	fd = open(exe, O_RDONLY);
	if (fd < 0) {
		check(false, "test executable open");
		return;
	}
	{
		FILE *fp = fopen("/tmp/mtl_fp_buildid_registry.toml", "w");

		if (!fp) {
			close(fd);
			check(false, "build-id registry file created");
			return;
		}
		snprintf(registry_path, sizeof(registry_path), "%s",
				 "/tmp/mtl_fp_buildid_registry.toml");
		fputs("[[fingerprint]]\n"
			  "id = \"self-build\"\n"
			  "runtime = \"bun-boringssl\"\n"
			  "version = \"test-executable\"\n"
			  "arch = \"x86_64\"\n", fp);
		fprintf(fp, "build_id = \"%s\"\n", build_id);
		fputs("write_offset = 0x100\n", fp);
		format_guard_at(fd, fp, "guard_write", 0x100, 8);
		fputs("confidence = \"verified\"\n"
			  "status = \"active\"\n"
			  "evidence = \"test-fixture\"\n", fp);
		fclose(fp);
	}
	close(fd);
	(void)body;

	check(tls_fp_identify(exe, &id) == 0, "self identity computed");
	check(strcmp(id.build_id, build_id) == 0,
	      "identity carries the GNU build-id");
	check(tls_fp_load_registry(&registry, registry_path) == 0,
	      "build-id registry loads with guard");
	check(tls_fp_resolve_in(&registry, exe, &id, &res) == 0 &&
	      res.status == TLS_FP_RESOLVE_MATCH,
	      "build-id identity matches without a sha256 key");
	unlink(registry_path);
}

/*
 * Optional first-hand check against a real libssl.so. Gated by an env var (like
 * the existing real-ELF offset test) so the suite stays deterministic; run:
 *   MTAGENTLENS_LIBSSL=/usr/lib/x86_64-linux-gnu/libssl.so.3 \
 *     .output/bin/test_tls_capture_fingerprints
 */
static void test_real_libssl_detection(void)
{
	const char *lib = getenv("MTAGENTLENS_LIBSSL");
	bool found = false, in_dynsym = false;
	char version[96];
	char build_id[TLS_FP_BUILD_ID_HEX_MAX + 1];
	bool have_build_id = false;

	if (!lib || lib[0] == '\0') {
		printf("SKIP: set MTAGENTLENS_LIBSSL to a readable libssl ELF\n");
		return;
	}
	check(tls_elf_symbol_present(lib, "SSL_write", &found, &in_dynsym) == 0 &&
		  found,
	      "real libssl exports SSL_write");
	check(tls_elf_symbol_present(lib, "SSL_read", &found, &in_dynsym) == 0 &&
		  found,
	      "real libssl exports SSL_read");
	check(tls_elf_symbol_present(lib, "SSL_write_ex", &found, &in_dynsym) == 0 &&
		  found,
	      "real libssl exports SSL_write_ex");
	/* Presence is reported, never assumed: 3.3+ only. */
	(void)tls_elf_symbol_present(lib, "SSL_write_ex2", &found, &in_dynsym);
	printf("  real libssl SSL_write_ex2 present: %s\n", found ? "yes" : "no");
	(void)tls_elf_symbol_present(lib, "SSL_sendfile", &found, &in_dynsym);
	printf("  real libssl SSL_sendfile present: %s\n", found ? "yes" : "no");
	check(tls_detect_version_banner(lib, "OpenSSL ", version,
					sizeof(version), &found) == 0,
	      "real libssl+libcrypto version scan does not error");
	check(found && strncmp(version, "OpenSSL ", 8) == 0,
	      "real OpenSSL version banner detected via libcrypto sibling");
	if (found)
		printf("  real libssl version: %s\n", version);
	check(tls_elf_build_id(lib, build_id, sizeof(build_id),
				   &have_build_id) == 0,
	      "real libssl build-id scan does not error");
	if (have_build_id)
		printf("  real libssl build-id: %s\n", build_id);
}

int main(void)
{
	printf("== tls_capture fingerprint registry tests ==\n");

	test_sha256_vectors();
	test_file_identity();
	test_elf_self_detection();
	test_version_string_scan();
	test_builtin_families();
	test_registry_verified_match_and_guards();
	test_registry_guard_mismatch_is_explicit();
	test_registry_unknown_build_and_bad_entries();
	test_registry_build_id_keying();
	test_real_libssl_detection();

	printf("\n%d passed, %d failed\n", tests_passed, tests_failed);
	return tests_failed == 0 ? 0 : 1;
}
