/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/*
 * Versioned fingerprint registry for statically linked TLS builds.
 *
 * The file intentionally contains no code lifted from another project: the
 * byte patterns below are observed prologue/discriminator constants (facts
 * about specific builds), and the ELF/SHA-256/registry machinery is written
 * against the public ELF and FIPS 180-4 specifications. See
 * THIRD-PARTY-NOTICES.md for the reference-only AgentSight note.
 */
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <elf.h>

#include "tls_fingerprint.h"

/* ------------------------------------------------------------------ */
/* small I/O helpers                                                   */
/* ------------------------------------------------------------------ */

static int pread_full_at(int fd, void *buf, size_t len, uint64_t offset)
{
	size_t done = 0;

	while (done < len) {
		ssize_t n = pread(fd, (unsigned char *)buf + done, len - done,
				  (off_t)(offset + done));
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

static uint32_t rd32(const unsigned char *p)
{
	return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
	       ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static uint64_t rd64(const unsigned char *p)
{
	return (uint64_t)rd32(p) | ((uint64_t)rd32(p + 4) << 32);
}

/* ------------------------------------------------------------------ */
/* SHA-256 (FIPS 180-4), generated round constants from the spec       */
/* ------------------------------------------------------------------ */

struct sha256_ctx {
	uint32_t h[8];
	uint64_t total;
	unsigned char block[64];
	size_t block_len;
};

static const uint32_t sha256_k[64] = {
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b,
	0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
	0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7,
	0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
	0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152,
	0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
	0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
	0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
	0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
	0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
	0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
	0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
	0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
};

static uint32_t rotr32(uint32_t x, unsigned n)
{
	return (x >> n) | (x << (32 - n));
}

static void sha256_init(struct sha256_ctx *ctx)
{
	ctx->h[0] = 0x6a09e667;
	ctx->h[1] = 0xbb67ae85;
	ctx->h[2] = 0x3c6ef372;
	ctx->h[3] = 0xa54ff53a;
	ctx->h[4] = 0x510e527f;
	ctx->h[5] = 0x9b05688c;
	ctx->h[6] = 0x1f83d9ab;
	ctx->h[7] = 0x5be0cd19;
	ctx->total = 0;
	ctx->block_len = 0;
}

static void sha256_block(struct sha256_ctx *ctx, const unsigned char *block)
{
	uint32_t w[64];
	uint32_t a, b, c, d, e, f, g, h;
	int i;

	for (i = 0; i < 16; i++)
		w[i] = ((uint32_t)block[4 * i] << 24) |
		       ((uint32_t)block[4 * i + 1] << 16) |
		       ((uint32_t)block[4 * i + 2] << 8) |
		       (uint32_t)block[4 * i + 3];
	for (i = 16; i < 64; i++) {
		uint32_t s0 = rotr32(w[i - 15], 7) ^ rotr32(w[i - 15], 18) ^
			      (w[i - 15] >> 3);
		uint32_t s1 = rotr32(w[i - 2], 17) ^ rotr32(w[i - 2], 19) ^
			      (w[i - 2] >> 10);
		w[i] = w[i - 16] + s0 + w[i - 7] + s1;
	}

	a = ctx->h[0];
	b = ctx->h[1];
	c = ctx->h[2];
	d = ctx->h[3];
	e = ctx->h[4];
	f = ctx->h[5];
	g = ctx->h[6];
	h = ctx->h[7];

	for (i = 0; i < 64; i++) {
		uint32_t s1 = rotr32(e, 6) ^ rotr32(e, 11) ^ rotr32(e, 25);
		uint32_t ch = (e & f) ^ ((~e) & g);
		uint32_t t1 = h + s1 + ch + sha256_k[i] + w[i];
		uint32_t s0 = rotr32(a, 2) ^ rotr32(a, 13) ^ rotr32(a, 22);
		uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
		uint32_t t2 = s0 + maj;

		h = g;
		g = f;
		f = e;
		e = d + t1;
		d = c;
		c = b;
		b = a;
		a = t1 + t2;
	}

	ctx->h[0] += a;
	ctx->h[1] += b;
	ctx->h[2] += c;
	ctx->h[3] += d;
	ctx->h[4] += e;
	ctx->h[5] += f;
	ctx->h[6] += g;
	ctx->h[7] += h;
}

static void sha256_update(struct sha256_ctx *ctx, const unsigned char *data,
			  size_t len)
{
	ctx->total += (uint64_t)len;
	while (len > 0) {
		size_t take = 64 - ctx->block_len;

		if (take > len)
			take = len;
		memcpy(ctx->block + ctx->block_len, data, take);
		ctx->block_len += take;
		data += take;
		len -= take;
		if (ctx->block_len == 64) {
			sha256_block(ctx, ctx->block);
			ctx->block_len = 0;
		}
	}
}

static void sha256_final(struct sha256_ctx *ctx, unsigned char out[32])
{
	uint64_t bits = ctx->total * 8;
	unsigned char pad = 0x80;
	unsigned char length_be[8];
	int i;

	for (i = 0; i < 8; i++)
		length_be[i] = (unsigned char)(bits >> (56 - 8 * i));
	sha256_update(ctx, &pad, 1);
	pad = 0;
	while (ctx->block_len != 56)
		sha256_update(ctx, &pad, 1);
	sha256_update(ctx, length_be, 8);

	for (i = 0; i < 8; i++) {
		out[4 * i] = (unsigned char)(ctx->h[i] >> 24);
		out[4 * i + 1] = (unsigned char)(ctx->h[i] >> 16);
		out[4 * i + 2] = (unsigned char)(ctx->h[i] >> 8);
		out[4 * i + 3] = (unsigned char)ctx->h[i];
	}
}

static void hex_encode(const unsigned char *in, size_t len, char *out,
		       size_t out_size)
{
	static const char digits[] = "0123456789abcdef";
	size_t i;

	if (out_size == 0)
		return;
	if (len * 2 + 1 > out_size)
		len = (out_size - 1) / 2;
	for (i = 0; i < len; i++) {
		out[2 * i] = digits[in[i] >> 4];
		out[2 * i + 1] = digits[in[i] & 0xf];
	}
	out[2 * i] = '\0';
}

int tls_fp_sha256_buf(const void *data, size_t len,
		      char out_hex[TLS_FP_SHA256_HEX_LEN + 1])
{
	struct sha256_ctx ctx;
	unsigned char digest[32];

	sha256_init(&ctx);
	sha256_update(&ctx, data, len);
	sha256_final(&ctx, digest);
	hex_encode(digest, sizeof(digest), out_hex, TLS_FP_SHA256_HEX_LEN + 1);
	return 0;
}

int tls_fp_sha256_file(const char *path, char out_hex[TLS_FP_SHA256_HEX_LEN + 1])
{
	enum { CHUNK = 256 * 1024 };
	unsigned char *buf;
	struct sha256_ctx ctx;
	unsigned char digest[32];
	int fd;
	ssize_t n;

	if (!path || !out_hex) {
		errno = EINVAL;
		return -1;
	}
	fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	buf = malloc(CHUNK);
	if (!buf) {
		close(fd);
		errno = ENOMEM;
		return -1;
	}
	sha256_init(&ctx);
	while ((n = read(fd, buf, CHUNK)) > 0)
		sha256_update(&ctx, buf, (size_t)n);
	free(buf);
	if (n < 0) {
		int saved = errno;

		close(fd);
		errno = saved;
		return -1;
	}
	close(fd);
	sha256_final(&ctx, digest);
	hex_encode(digest, sizeof(digest), out_hex, TLS_FP_SHA256_HEX_LEN + 1);
	return 0;
}

/* ------------------------------------------------------------------ */
/* ELF identity (build-id, arch, symbol presence)                      */
/* ------------------------------------------------------------------ */

static int read_elf_header(int fd, Elf64_Ehdr *eh, bool *is_elf)
{
	unsigned char raw[sizeof(Elf64_Ehdr)];

	*is_elf = false;
	if (pread_full_at(fd, raw, sizeof(raw), 0) != 0)
		return -1;
	if (memcmp(raw, ELFMAG, SELFMAG) != 0)
		return 0;
	*is_elf = true;
	if (raw[EI_CLASS] != ELFCLASS64 || raw[EI_DATA] != ELFDATA2LSB) {
		/* Only 64-bit little-endian targets are understood. */
		errno = ENOTSUP;
		return -1;
	}
	memcpy(eh, raw, sizeof(*eh));
	return 0;
}

static const char *elf_machine_arch(uint16_t machine)
{
	switch (machine) {
	case EM_X86_64:
		return "x86_64";
	case EM_AARCH64:
		return "aarch64";
	case EM_386:
		return "i386";
	case EM_ARM:
		return "arm";
	case EM_RISCV:
		return "riscv";
	case EM_PPC64:
		return "ppc64";
	default:
		return "elf-unknown";
	}
}

/* Parse one note buffer; sets *found when a GNU build-id note appears. */
static int note_scan_build_id(const unsigned char *buf, size_t len, char *out,
			      size_t out_size, bool *found)
{
	size_t pos = 0;

	while (pos + 12 <= len) {
		uint32_t namesz = rd32(buf + pos);
		uint32_t descsz = rd32(buf + pos + 4);
		uint32_t type = rd32(buf + pos + 8);
		size_t name_off = pos + 12;
		size_t desc_off, next;

		if (namesz > len - name_off)
			return -1;
		desc_off = name_off + ((namesz + 3u) & ~3u);
		if (desc_off > len || descsz > len - desc_off)
			return -1;
		next = desc_off + ((descsz + 3u) & ~3u);
		if (type == NT_GNU_BUILD_ID && namesz == 4 &&
		    memcmp(buf + name_off, "GNU", 4) == 0) {
			hex_encode(buf + desc_off, descsz, out, out_size);
			*found = true;
			return 0;
		}
		pos = next;
	}
	return 0;
}

static int load_section_headers(int fd, const Elf64_Ehdr *eh,
				Elf64_Shdr **sections, size_t *count)
{
	Elf64_Shdr *table;
	size_t n, i;

	*sections = NULL;
	*count = 0;
	if (eh->e_shoff == 0 || eh->e_shnum == 0)
		return 0;
	if (eh->e_shentsize != sizeof(Elf64_Shdr))
		return -1;
	n = eh->e_shnum;
	if (n > 4096)
		return -1;
	table = calloc(n, sizeof(*table));
	if (!table) {
		errno = ENOMEM;
		return -1;
	}
	if (pread_full_at(fd, table, n * sizeof(*table), eh->e_shoff) != 0) {
		free(table);
		return -1;
	}
	/* Re-serialize through the host struct; ELF64 is fixed layout. */
	for (i = 0; i < n; i++) {
		Elf64_Shdr parsed;
		const unsigned char *raw = (const unsigned char *)&table[i];

		memset(&parsed, 0, sizeof(parsed));
		parsed.sh_name = rd32(raw + 0);
		parsed.sh_type = rd32(raw + 4);
		parsed.sh_flags = rd64(raw + 8);
		parsed.sh_addr = rd64(raw + 16);
		parsed.sh_offset = rd64(raw + 24);
		parsed.sh_size = rd64(raw + 32);
		parsed.sh_link = rd32(raw + 40);
		parsed.sh_info = rd32(raw + 44);
		parsed.sh_addralign = rd64(raw + 48);
		parsed.sh_entsize = rd64(raw + 56);
		table[i] = parsed;
	}
	*sections = table;
	*count = n;
	return 0;
}

static int load_program_headers(int fd, const Elf64_Ehdr *eh,
				Elf64_Phdr **headers, size_t *count)
{
	Elf64_Phdr *table;
	size_t n, i;

	*headers = NULL;
	*count = 0;
	if (eh->e_phoff == 0 || eh->e_phnum == 0)
		return 0;
	if (eh->e_phentsize != sizeof(Elf64_Phdr))
		return -1;
	n = eh->e_phnum;
	if (n > 1024)
		return -1;
	table = calloc(n, sizeof(*table));
	if (!table) {
		errno = ENOMEM;
		return -1;
	}
	if (pread_full_at(fd, table, n * sizeof(*table), eh->e_phoff) != 0) {
		free(table);
		return -1;
	}
	for (i = 0; i < n; i++) {
		Elf64_Phdr parsed;
		const unsigned char *raw = (const unsigned char *)&table[i];

		memset(&parsed, 0, sizeof(parsed));
		parsed.p_type = rd32(raw + 0);
		parsed.p_flags = rd32(raw + 4);
		parsed.p_offset = rd64(raw + 8);
		parsed.p_vaddr = rd64(raw + 16);
		parsed.p_paddr = rd64(raw + 24);
		parsed.p_filesz = rd64(raw + 32);
		parsed.p_memsz = rd64(raw + 40);
		parsed.p_align = rd64(raw + 48);
		table[i] = parsed;
	}
	*headers = table;
	*count = n;
	return 0;
}

int tls_elf_build_id(const char *path, char *out_hex, size_t out_size, bool *found)
{
	Elf64_Ehdr eh;
	bool is_elf;
	int fd, rc = -1;

	if (!path || !out_hex || out_size < 2 || !found) {
		errno = EINVAL;
		return -1;
	}
	out_hex[0] = '\0';
	*found = false;
	fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	if (read_elf_header(fd, &eh, &is_elf) != 0)
		goto out;
	if (!is_elf) {
		rc = 0;
		goto out;
	}

	/* Preferred: PT_NOTE segments (survive section-header stripping). */
	{
		Elf64_Phdr *phdrs = NULL;
		size_t phnum = 0, i;

		if (load_program_headers(fd, &eh, &phdrs, &phnum) != 0 && errno != ENOTSUP)
			goto out;
		for (i = 0; phdrs && i < phnum && !*found; i++) {
			unsigned char *buf;
			size_t len;

			if (phdrs[i].p_type != PT_NOTE || phdrs[i].p_filesz == 0)
				continue;
			len = phdrs[i].p_filesz > 64 * 1024 ? 64 * 1024 : (size_t)phdrs[i].p_filesz;
			buf = malloc(len);
			if (!buf) {
				free(phdrs);
				errno = ENOMEM;
				goto out;
			}
			if (pread_full_at(fd, buf, len, phdrs[i].p_offset) != 0) {
				free(buf);
				free(phdrs);
				goto out;
			}
			if (note_scan_build_id(buf, len, out_hex, out_size, found) != 0) {
				free(buf);
				free(phdrs);
				errno = EINVAL;
				goto out;
			}
			free(buf);
		}
		free(phdrs);
	}

	/* Fallback: SHT_NOTE sections. */
	if (!*found) {
		Elf64_Shdr *sections = NULL;
		size_t shnum = 0, i;

		if (load_section_headers(fd, &eh, &sections, &shnum) != 0)
			goto out;
		for (i = 0; sections && i < shnum && !*found; i++) {
			unsigned char *buf;
			size_t len;

			if (sections[i].sh_type != SHT_NOTE || sections[i].sh_size == 0)
				continue;
			len = sections[i].sh_size > 64 * 1024 ? 64 * 1024 : (size_t)sections[i].sh_size;
			buf = malloc(len);
			if (!buf) {
				free(sections);
				errno = ENOMEM;
				goto out;
			}
			if (pread_full_at(fd, buf, len, sections[i].sh_offset) != 0) {
				free(buf);
				free(sections);
				goto out;
			}
			if (note_scan_build_id(buf, len, out_hex, out_size, found) != 0) {
				free(buf);
				free(sections);
				errno = EINVAL;
				goto out;
			}
			free(buf);
		}
		free(sections);
	}
	rc = 0;
out:
	close(fd);
	return rc;
}

/*
 * Look `symbol` up in SHT_SYMTAB and SHT_DYNSYM. The full string table of a
 * section is read once (capped); a symbol is "present" when its name matches
 * exactly, and `in_dynsym` records whether it is exported.
 */
int tls_elf_symbol_present(const char *path, const char *symbol, bool *found,
			   bool *in_dynsym)
{
	Elf64_Ehdr eh;
	Elf64_Shdr *sections = NULL;
	size_t shnum = 0, i;
	bool is_elf;
	int fd, rc = -1;

	if (!path || !symbol || !found || !in_dynsym) {
		errno = EINVAL;
		return -1;
	}
	*found = false;
	*in_dynsym = false;
	fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	if (read_elf_header(fd, &eh, &is_elf) != 0)
		goto out;
	if (!is_elf) {
		rc = 0;
		goto out;
	}
	if (load_section_headers(fd, &eh, &sections, &shnum) != 0)
		goto out;
	for (i = 0; i < shnum && !*found; i++) {
		Elf64_Shdr *sh = &sections[i];
		Elf64_Shdr *str_sh;
		unsigned char *strtab = NULL;
		size_t strtab_len;
		uint64_t sym_off;
		size_t sym_count, s;

		if (sh->sh_type != SHT_SYMTAB && sh->sh_type != SHT_DYNSYM)
			continue;
		if (sh->sh_entsize != sizeof(Elf64_Sym) || sh->sh_link >= shnum)
			continue;
		str_sh = &sections[sh->sh_link];
		if (str_sh->sh_type != SHT_STRTAB || str_sh->sh_size == 0)
			continue;
		/* Cap the string table read; larger tables fall back per symbol. */
		strtab_len = str_sh->sh_size > 16 * 1024 * 1024 ?
			     0 : (size_t)str_sh->sh_size;
		if (strtab_len > 0) {
			strtab = malloc(strtab_len);
			if (!strtab) {
				errno = ENOMEM;
				goto out;
			}
			if (pread_full_at(fd, strtab, strtab_len, str_sh->sh_offset) != 0) {
				free(strtab);
				goto out;
			}
		}
		sym_off = sh->sh_offset;
		sym_count = (size_t)(sh->sh_size / sizeof(Elf64_Sym));
		for (s = 0; s < sym_count; s++) {
			unsigned char raw[sizeof(Elf64_Sym)];
			uint32_t name_off;
			char name[256];
			size_t name_len = 0;

			if (pread_full_at(fd, raw, sizeof(raw),
					  sym_off + s * sizeof(Elf64_Sym)) != 0) {
				free(strtab);
				goto out;
			}
			name_off = rd32(raw + 0);
			if (name_off == 0)
				continue;
			if (strtab) {
				if (name_off >= strtab_len)
					continue;
				while (name_off + name_len < strtab_len &&
				       strtab[name_off + name_len] != '\0' &&
				       name_len + 1 < sizeof(name)) {
					name[name_len] = (char)strtab[name_off + name_len];
					name_len++;
				}
				name[name_len] = '\0';
			} else {
				if (name_off >= str_sh->sh_size)
					continue;
				while (name_len + 1 < sizeof(name)) {
					char c;

					if (pread_full_at(fd, &c, 1,
							  str_sh->sh_offset + name_off + name_len) != 0)
						goto out;
					if (c == '\0')
						break;
					name[name_len++] = c;
				}
				name[name_len] = '\0';
			}
			if (name_len > 0 && strcmp(name, symbol) == 0) {
				*found = true;
				*in_dynsym = sh->sh_type == SHT_DYNSYM;
				break;
			}
		}
		free(strtab);
	}
	rc = 0;
out:
	free(sections);
	close(fd);
	return rc;
}

int tls_file_find_string(const char *path, const char *needle, char *out,
			 size_t out_size, bool require_digit_after_needle, bool *found)
{
	enum { CHUNK = 256 * 1024, CARRY = 128 };
	unsigned char *buf;
	size_t needle_len;
	int fd;
	ssize_t n;
	size_t carry = 0;

	if (!path || !needle || !out || out_size == 0 || !found) {
		errno = EINVAL;
		return -1;
	}
	*found = false;
	out[0] = '\0';
	needle_len = strlen(needle);
	if (needle_len == 0 || needle_len > CARRY) {
		errno = EINVAL;
		return -1;
	}
	fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	buf = malloc(CHUNK + CARRY);
	if (!buf) {
		close(fd);
		errno = ENOMEM;
		return -1;
	}
	while ((n = read(fd, buf + carry, CHUNK)) > 0) {
		size_t total = carry + (size_t)n;
		size_t i, copy_len;

		for (i = 0; i + needle_len <= total; i++) {
			if (memcmp(buf + i, needle, needle_len) != 0)
				continue;
			if (require_digit_after_needle) {
				if (i + needle_len >= total ||
					!isdigit((unsigned char)buf[i + needle_len]))
					continue;
			}
			copy_len = 0;
			while (i + copy_len < total && copy_len + 1 < out_size) {
				unsigned char c = buf[i + copy_len];

				if (c == '\0' || c == '\n' || c == '\r' || c < 32)
					break;
				out[copy_len++] = (char)c;
			}
			out[copy_len] = '\0';
			*found = true;
			free(buf);
			close(fd);
			return 0;
		}
		carry = total < needle_len - 1 ? total : needle_len - 1;
		memmove(buf, buf + total - carry, carry);
	}
	free(buf);
	close(fd);
	if (n < 0)
		return -1;
	return 0;
}

int tls_detect_version_banner(const char *library_path, const char *prefix,
			      char *out, size_t out_size, bool *found)
{
	static const char *const crypto_siblings[] = {
		"libcrypto.so.3", "libcrypto.so", "libcrypto.so.1.1",
		"libcrypto-3-x86_64.so",
	};
	char dir[PATH_MAX];
	char candidate[PATH_MAX];
	const char *slash;
	size_t dirlen;
	bool hit = false;

	if (!library_path || !prefix || !out || out_size == 0 || !found) {
		errno = EINVAL;
		return -1;
	}
	*found = false;
	out[0] = '\0';
	if (tls_file_find_string(library_path, prefix, out, out_size, true,
				 &hit) != 0)
		return -1;
	if (hit) {
		*found = true;
		return 0;
	}
	slash = strrchr(library_path, '/');
	if (!slash)
		return 0;
	dirlen = (size_t)(slash - library_path) + 1;
	if (dirlen >= sizeof(dir))
		return 0;
	memcpy(dir, library_path, dirlen);
	dir[dirlen] = '\0';
	for (size_t i = 0; i < sizeof(crypto_siblings) /
			     sizeof(crypto_siblings[0]); i++) {
		if (snprintf(candidate, sizeof(candidate), "%s%s", dir,
			     crypto_siblings[i]) >= (int)sizeof(candidate))
			continue;
		if (access(candidate, R_OK) != 0)
			continue;
		if (tls_file_find_string(candidate, prefix, out, out_size, true,
					 &hit) != 0)
			continue;
		if (hit) {
			*found = true;
			return 0;
		}
	}
	return 0;
}

/* ------------------------------------------------------------------ */
/* built-in pattern families (versioned data, newest first)            */
/* ------------------------------------------------------------------ */

/* Bun 1.4.x / Claude Code 2.1.x: read entry is SSL_peek. */
static const unsigned char family_bun14_read[] = {
	0x55, 0x48, 0x89, 0xe5, 0x41, 0x57, 0x41, 0x56, 0x41, 0x54,
	0x53, 0x48, 0x83, 0xbf, 0x98, 0x00, 0x00, 0x00, 0x00, 0x0f,
	0x85
};
/* Bun 1.3.x: read entry is SSL_read. */
static const unsigned char family_bun13_read[] = {
	0x55, 0x48, 0x89, 0xe5, 0x41, 0x57, 0x41, 0x56, 0x53, 0x50,
	0x48, 0x83, 0xbf, 0x98, 0x00, 0x00, 0x00, 0x00, 0x74
};
/* Shared by Bun 1.3.x and 1.4.x. */
static const unsigned char family_boringssl_write[] = {
	0x55, 0x48, 0x89, 0xe5, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55,
	0x41, 0x54, 0x53, 0x48, 0x83, 0xec, 0x18, 0x41, 0x89, 0xd7,
	0x49, 0x89, 0xf6, 0x48, 0x89, 0xfb
};
static const unsigned char family_boringssl_handshake[] = {
	0x55, 0x48, 0x89, 0xe5, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55,
	0x41, 0x54, 0x53, 0x48, 0x83, 0xec, 0x28, 0x49, 0x89, 0xfc,
	0x48, 0x8b, 0x47, 0x30
};
/* ssl->quic_method lives at ssl+0x98 in these BoringSSL builds. */
static const unsigned char family_quic_rdi[] = {
	0x48, 0x83, 0xbf, 0x98, 0x00, 0x00, 0x00, 0x00
};
static const unsigned char family_quic_rbx[] = {
	0x48, 0x83, 0xbb, 0x98, 0x00, 0x00, 0x00, 0x00
};
static const uint64_t family_bun13_deltas[] = { 0xCA0, 0xC70 };
static const uint64_t family_bun14_deltas[] = { 0xE60, 0xCA0, 0xC70 };

static const struct tls_fp_family families[] = {
	{
		.id = "bun-1.4-boringssl",
		.runtime = "bun-boringssl",
		.version = "Bun 1.4.x / Claude Code 2.1.x",
		.arch = "x86_64",
		.read_prologue = family_bun14_read,
		.read_prologue_len = sizeof(family_bun14_read),
		.read_is_peek = true,
		.write_prologue = family_boringssl_write,
		.write_prologue_len = sizeof(family_boringssl_write),
		.handshake_prologue = family_boringssl_handshake,
		.handshake_prologue_len = sizeof(family_boringssl_handshake),
		.write_read_deltas = family_bun14_deltas,
		.write_read_delta_count = sizeof(family_bun14_deltas) /
					  sizeof(family_bun14_deltas[0]),
		.read_handshake_delta = 0x6F0,
		.quic_check_a = family_quic_rdi,
		.quic_check_a_len = sizeof(family_quic_rdi),
		.quic_check_b = family_quic_rbx,
		.quic_check_b_len = sizeof(family_quic_rbx),
		.quic_check_required = true,
		.evidence = "docs/adr/0020-multi-strategy-tls-capture.md (real Claude Code 2.1.319 run, 2026-11-10)",
		.confidence = TLS_FP_CONFIDENCE_OBSERVED,
		.status = TLS_FP_STATUS_ACTIVE,
	},
	{
		.id = "bun-1.3-boringssl",
		.runtime = "bun-boringssl",
		.version = "Bun 1.3.x",
		.arch = "x86_64",
		.read_prologue = family_bun13_read,
		.read_prologue_len = sizeof(family_bun13_read),
		.read_is_peek = false,
		.write_prologue = family_boringssl_write,
		.write_prologue_len = sizeof(family_boringssl_write),
		.handshake_prologue = family_boringssl_handshake,
		.handshake_prologue_len = sizeof(family_boringssl_handshake),
		.write_read_deltas = family_bun13_deltas,
		.write_read_delta_count = sizeof(family_bun13_deltas) /
					  sizeof(family_bun13_deltas[0]),
		.read_handshake_delta = 0x6F0,
		.quic_check_a = family_quic_rdi,
		.quic_check_a_len = sizeof(family_quic_rdi),
		.quic_check_b = family_quic_rbx,
		.quic_check_b_len = sizeof(family_quic_rbx),
		.quic_check_required = true,
		.evidence = "docs/adr/0020-multi-strategy-tls-capture.md (Bun 1.3 profile build)",
		.confidence = TLS_FP_CONFIDENCE_OBSERVED,
		.status = TLS_FP_STATUS_ACTIVE,
	},
};

const struct tls_fp_family *tls_fp_families(size_t *count)
{
	if (count)
		*count = sizeof(families) / sizeof(families[0]);
	return families;
}

/* ------------------------------------------------------------------ */
/* built-in exact-build registry (empty until a build is verified)     */
/* ------------------------------------------------------------------ */

static const struct tls_fp_registry builtin_registry = {
	.count = 0,
	.external_loaded = false,
};

const struct tls_fp_registry *tls_fp_builtin_registry(void)
{
	return &builtin_registry;
}

/* ------------------------------------------------------------------ */
/* strict TOML-subset registry loader                                  */
/* ------------------------------------------------------------------ */

static char *trim_space(char *s)
{
	while (*s == ' ' || *s == '\t')
		s++;
	if (*s == '\0')
		return s;
	{
		char *end = s + strlen(s);

		while (end > s && (end[-1] == ' ' || end[-1] == '\t' ||
				   end[-1] == '\r' || end[-1] == '\n'))
			*--end = '\0';
	}
	return s;
}

static void strip_comment(char *line)
{
	bool quoted = false;
	char *p = line;

	for (; *p; p++) {
		if (*p == '"') {
			if (p > line && p[-1] == '\\' && !quoted)
				continue;
			quoted = !quoted;
			continue;
		}
		if (*p == '#' && !quoted) {
			*p = '\0';
			return;
		}
	}
}

static int parse_quoted(const char *value, char *out, size_t out_size)
{
	size_t len = 0;
	const char *p = value;

	while (*p == ' ' || *p == '\t')
		p++;
	if (*p != '"')
		return -1;
	p++;
	while (*p && *p != '"') {
		char c = *p++;

		if (c == '\\' && *p) {
			char esc = *p++;

			if (esc == 'n')
				c = '\n';
			else if (esc == 't')
				c = '\t';
			else if (esc == 'r')
				c = '\r';
			else
				c = esc;
		}
		if (len + 1 >= out_size)
			return -1;
		out[len++] = c;
	}
	if (*p != '"')
		return -1;
	p++;
	while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n')
		p++;
	if (*p != '\0')
		return -1;
	if (out_size == 0)
		return -1;
	out[len] = '\0';
	return 0;
}

static int parse_u64(const char *value, uint64_t *out)
{
	char *end = NULL;
	unsigned long long parsed;

	while (*value == ' ' || *value == '\t')
		value++;
	if (*value == '\0')
		return -1;
	errno = 0;
	parsed = strtoull(value, &end, 0);
	if (errno != 0 || end == value)
		return -1;
	while (*end == ' ' || *end == '\t' || *end == '\r' || *end == '\n')
		end++;
	if (*end != '\0')
		return -1;
	*out = (uint64_t)parsed;
	return 0;
}

static int parse_bool(const char *value, bool *out)
{
	char buf[16];
	size_t i;

	while (*value == ' ' || *value == '\t')
		value++;
	for (i = 0; i + 1 < sizeof(buf) && value[i] &&
		    value[i] != ' ' && value[i] != '\t' && value[i] != '\r' &&
		    value[i] != '\n'; i++)
		buf[i] = value[i];
	buf[i] = '\0';
	if (i == 0)
		return -1;
	if (strcmp(buf, "true") == 0) {
		*out = true;
		return 0;
	}
	if (strcmp(buf, "false") == 0) {
		*out = false;
		return 0;
	}
	return -1;
}

static int hex_nibble(char c)
{
	if (c >= '0' && c <= '9')
		return c - '0';
	if (c >= 'a' && c <= 'f')
		return c - 'a' + 10;
	if (c >= 'A' && c <= 'F')
		return c - 'A' + 10;
	return -1;
}

static int parse_hex_string(const char *value, char *out, size_t out_size,
			    bool allow_empty)
{
	const char *p = value;
	size_t len = 0;

	while (*p == ' ' || *p == '\t')
		p++;
	if (*p == '"') {
		if (parse_quoted(value, out, out_size) != 0)
			return -1;
		len = strlen(out);
	} else {
		while (*p == ' ' || *p == '\t')
			p++;
		if (*p == '\0')
			return allow_empty ? 0 : -1;
		while (*p && *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n') {
			if (len + 1 >= out_size)
				return -1;
			out[len++] = *p++;
		}
		out[len] = '\0';
	}
	if (len == 0)
		return allow_empty ? 0 : -1;
	if (len % 2 != 0)
		return -1;
	for (size_t i = 0; i < len; i++)
		if (hex_nibble(out[i]) < 0)
			return -1;
	return 0;
}

/* "0x2f8eaf0:55 48 89 e5" (optional "|label" suffix). */
static int parse_guard(const char *value, struct tls_fp_guard *guard)
{
	char buf[256];
	char *colon, *bytes_part, *save = NULL, *token;
	size_t len = 0;

	if (parse_quoted(value, buf, sizeof(buf)) != 0)
		return -1;
	colon = strchr(buf, ':');
	if (!colon)
		return -1;
	*colon = '\0';
	if (parse_u64(buf, &guard->offset) != 0)
		return -1;
	bytes_part = colon + 1;
	{
		char *bar = strchr(bytes_part, '|');

		if (bar)
			*bar = '\0';
	}
	for (token = strtok_r(bytes_part, " \t", &save); token;
	     token = strtok_r(NULL, " \t", &save)) {
		unsigned long parsed;
		char *end = NULL;

		if (len >= TLS_FP_GUARD_MAX_BYTES)
			return -1;
		errno = 0;
		parsed = strtoul(token, &end, 16);
		if (errno != 0 || end == token || *end != '\0' || parsed > 0xff)
			return -1;
		guard->bytes[len++] = (uint8_t)parsed;
	}
	if (len == 0)
		return -1;
	guard->len = (uint8_t)len;
	guard->label = NULL;
	return 0;
}

static void registry_error(struct tls_fp_registry *reg, const char *path,
			   int line, const char *message)
{
	if (line > 0)
		snprintf(reg->error, sizeof(reg->error), "%s:%d: %s", path, line,
			 message);
	else
		snprintf(reg->error, sizeof(reg->error), "%s: %s", path, message);
}

/*
 * Validate one completed entry. Active entries need an identity, guards for
 * every supplied offset, and evidence. Returns 0 or -1 with `why` set.
 */
static int finalize_entry(const struct tls_fp_build_entry *entry,
			  const char **why)
{
	if (entry->id[0] == '\0') {
		*why = "entry is missing id";
		return -1;
	}
	if (entry->sha256[0] == '\0' && entry->build_id[0] == '\0') {
		*why = "entry needs sha256 and/or build_id (version alone cannot identify a build)";
		return -1;
	}
	if (entry->read_offset && entry->read_guard_count == 0) {
		*why = "read_offset supplied without guard_read";
		return -1;
	}
	if (entry->write_offset && entry->write_guard_count == 0) {
		*why = "write_offset supplied without guard_write";
		return -1;
	}
	if (entry->handshake_offset && entry->handshake_guard_count == 0) {
		*why = "handshake_offset supplied without guard_handshake";
		return -1;
	}
	if (!entry->read_offset && !entry->write_offset) {
		*why = "entry supplies no read or write offset";
		return -1;
	}
	if (entry->evidence[0] == '\0') {
		*why = "entry is missing evidence";
		return -1;
	}
	return 0;
}

int tls_fp_load_registry(struct tls_fp_registry *reg, const char *path)
{
	FILE *fp;
	char line[1024];
	int line_no = 0;
	struct tls_fp_build_entry *current = NULL;
	bool saw_fingerprint = false;

	if (!reg || !path) {
		errno = EINVAL;
		return -1;
	}
	memset(reg, 0, sizeof(*reg));
	snprintf(reg->external_path, sizeof(reg->external_path), "%s", path);
	fp = fopen(path, "r");
	if (!fp) {
		registry_error(reg, path, 0, strerror(errno));
		return -1;
	}
	while (fgets(line, sizeof(line), fp)) {
		char *trimmed;
		char *eq;
		char key_buf[128];
		char value_buf[512];
		const char *why = NULL;
		char *token;

		line_no++;
		if (strlen(line) == sizeof(line) - 1 && line[sizeof(line) - 2] != '\n') {
			registry_error(reg, path, line_no, "line too long");
			goto fail;
		}
		strip_comment(line);
		trimmed = trim_space(line);
		if (*trimmed == '\0')
			continue;
		if (strcmp(trimmed, "[[fingerprint]]") == 0) {
			if (current) {
				if (finalize_entry(current, &why) != 0) {
					registry_error(reg, path, line_no, why);
					goto fail;
				}
			}
			if (reg->count >= TLS_FP_MAX_BUILD_ENTRIES) {
				registry_error(reg, path, line_no, "too many [[fingerprint]] entries");
				goto fail;
			}
			current = &reg->entries[reg->count++];
			memset(current, 0, sizeof(*current));
			current->confidence = TLS_FP_CONFIDENCE_VERIFIED;
			current->status = TLS_FP_STATUS_ACTIVE;
			saw_fingerprint = true;
			continue;
		}
		if (!current) {
			registry_error(reg, path, line_no, "expected [[fingerprint]] header before keys");
			goto fail;
		}
		eq = strchr(trimmed, '=');
		if (!eq) {
			registry_error(reg, path, line_no, "expected key = value");
			goto fail;
		}
		*eq = '\0';
		token = trim_space(trimmed);
		snprintf(key_buf, sizeof(key_buf), "%s", token);
		{
			char *v = trim_space(eq + 1);

			/* Strip a trailing inline comment already handled; copy value. */
			snprintf(value_buf, sizeof(value_buf), "%s", v);
		}
		if (strcmp(key_buf, "id") == 0) {
			if (parse_quoted(value_buf, current->id, sizeof(current->id)) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "runtime") == 0) {
			if (parse_quoted(value_buf, current->runtime, sizeof(current->runtime)) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "version") == 0) {
			if (parse_quoted(value_buf, current->version, sizeof(current->version)) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "arch") == 0) {
			if (parse_quoted(value_buf, current->arch, sizeof(current->arch)) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "evidence") == 0) {
			if (parse_quoted(value_buf, current->evidence, sizeof(current->evidence)) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "sha256") == 0) {
			if (parse_hex_string(value_buf, current->sha256,
					     sizeof(current->sha256), true) != 0)
				goto bad_value;
			if (current->sha256[0] != '\0' &&
			    strlen(current->sha256) != TLS_FP_SHA256_HEX_LEN)
				goto bad_value;
		} else if (strcmp(key_buf, "build_id") == 0) {
			if (parse_hex_string(value_buf, current->build_id,
					     sizeof(current->build_id), true) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "size") == 0) {
			if (parse_u64(value_buf, &current->size) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "read_offset") == 0) {
			if (parse_u64(value_buf, &current->read_offset) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "write_offset") == 0) {
			if (parse_u64(value_buf, &current->write_offset) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "handshake_offset") == 0) {
			if (parse_u64(value_buf, &current->handshake_offset) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "read_is_peek") == 0) {
			if (parse_bool(value_buf, &current->read_is_peek) != 0)
				goto bad_value;
		} else if (strcmp(key_buf, "confidence") == 0) {
			char name[24];

			if (parse_quoted(value_buf, name, sizeof(name)) != 0)
				goto bad_value;
			if (strcmp(name, "verified") == 0)
				current->confidence = TLS_FP_CONFIDENCE_VERIFIED;
			else if (strcmp(name, "observed") == 0)
				current->confidence = TLS_FP_CONFIDENCE_OBSERVED;
			else if (strcmp(name, "heuristic") == 0)
				current->confidence = TLS_FP_CONFIDENCE_HEURISTIC;
			else if (strcmp(name, "unknown") == 0)
				current->confidence = TLS_FP_CONFIDENCE_UNKNOWN;
			else
				goto bad_value;
		} else if (strcmp(key_buf, "status") == 0) {
			char name[24];

			if (parse_quoted(value_buf, name, sizeof(name)) != 0)
				goto bad_value;
			if (strcmp(name, "active") == 0)
				current->status = TLS_FP_STATUS_ACTIVE;
			else if (strcmp(name, "unverified") == 0)
				current->status = TLS_FP_STATUS_UNVERIFIED;
			else if (strcmp(name, "retired") == 0)
				current->status = TLS_FP_STATUS_RETIRED;
			else
				goto bad_value;
		} else if (strcmp(key_buf, "guard_read") == 0 ||
			   strcmp(key_buf, "guard_write") == 0 ||
			   strcmp(key_buf, "guard_handshake") == 0) {
			struct tls_fp_guard *slot;
			size_t *count;

			if (strcmp(key_buf, "guard_read") == 0) {
				slot = current->read_guards;
				count = &current->read_guard_count;
			} else if (strcmp(key_buf, "guard_write") == 0) {
				slot = current->write_guards;
				count = &current->write_guard_count;
			} else {
				slot = current->handshake_guards;
				count = &current->handshake_guard_count;
			}
			if (*count >= TLS_FP_MAX_GUARDS) {
				registry_error(reg, path, line_no, "too many guards");
				goto fail;
			}
			if (parse_guard(value_buf, &slot[*count]) != 0) {
				registry_error(reg, path, line_no,
					       "malformed guard (want \"0xOFFSET:aa bb cc\")");
				goto fail;
			}
			(*count)++;
		} else {
			registry_error(reg, path, line_no, "unknown key");
			goto fail;
		}
		continue;
bad_value:
		registry_error(reg, path, line_no, "malformed value");
		goto fail;
	}
	if (!saw_fingerprint) {
		registry_error(reg, path, 0, "no [[fingerprint]] entries found");
		goto fail;
	}
	if (current) {
		const char *why = NULL;

		if (finalize_entry(current, &why) != 0) {
			registry_error(reg, path, line_no, why);
			goto fail;
		}
	}
	fclose(fp);
	reg->external_loaded = true;
	return 0;
fail:
	fclose(fp);
	reg->count = 0;
	return -1;
}

/* ------------------------------------------------------------------ */
/* identity, guard validation, resolution                              */
/* ------------------------------------------------------------------ */

int tls_fp_identify(const char *path, struct tls_fp_identity *id)
{
	Elf64_Ehdr eh;
	bool is_elf = false, found = false;
	struct stat st;
	int fd;

	if (!path || !id) {
		errno = EINVAL;
		return -1;
	}
	memset(id, 0, sizeof(*id));
	if (stat(path, &st) != 0)
		return -1;
	id->size = (uint64_t)st.st_size;
	if (tls_fp_sha256_file(path, id->sha256) != 0)
		return -1;
	fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	if (read_elf_header(fd, &eh, &is_elf) == 0 && is_elf) {
		id->is_elf = true;
		snprintf(id->arch, sizeof(id->arch), "%s",
			 elf_machine_arch(eh.e_machine));
	}
	close(fd);
	if (id->is_elf) {
		if (tls_elf_build_id(path, id->build_id, sizeof(id->build_id),
				     &found) == 0 && found)
			id->has_build_id = true;
	}
	return 0;
}

int tls_fp_validate_guards(const char *path, const struct tls_fp_guard *guards,
			   size_t guard_count, char *first_mismatch,
			   size_t mismatch_size)
{
	int fd;
	int mismatches = 0;

	if (!path || (!guards && guard_count)) {
		errno = EINVAL;
		return -1;
	}
	if (first_mismatch && mismatch_size > 0)
		first_mismatch[0] = '\0';
	fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	for (size_t i = 0; i < guard_count; i++) {
		unsigned char buf[TLS_FP_GUARD_MAX_BYTES];

		if (guards[i].len == 0 || guards[i].len > TLS_FP_GUARD_MAX_BYTES)
			continue;
		if (pread_full_at(fd, buf, guards[i].len, guards[i].offset) != 0) {
			close(fd);
			return -1;
		}
		if (memcmp(buf, guards[i].bytes, guards[i].len) != 0) {
			if (mismatches == 0 && first_mismatch && mismatch_size > 0)
				snprintf(first_mismatch, mismatch_size,
					 "guard at 0x%llx does not match",
					 (unsigned long long)guards[i].offset);
			mismatches++;
		}
	}
	close(fd);
	return mismatches;
}

static int validate_entry_guards(const char *path,
				 const struct tls_fp_build_entry *entry,
				 struct tls_fp_resolve *res)
{
	char mismatch[TLS_FP_DETAIL_MAX / 2];
	int total_checked = 0;
	int total_failed = 0;
	int rc;

	if (entry->read_offset) {
		rc = tls_fp_validate_guards(path, entry->read_guards,
					    entry->read_guard_count, mismatch,
					    sizeof(mismatch));
		if (rc < 0)
			return -1;
		total_checked += (int)entry->read_guard_count;
		total_failed += rc;
	}
	if (entry->write_offset) {
		rc = tls_fp_validate_guards(path, entry->write_guards,
					    entry->write_guard_count, mismatch,
					    sizeof(mismatch));
		if (rc < 0)
			return -1;
		total_checked += (int)entry->write_guard_count;
		total_failed += rc;
	}
	if (entry->handshake_offset) {
		rc = tls_fp_validate_guards(path, entry->handshake_guards,
					    entry->handshake_guard_count, mismatch,
					    sizeof(mismatch));
		if (rc < 0)
			return -1;
		total_checked += (int)entry->handshake_guard_count;
		total_failed += rc;
	}
	res->guards_checked = total_checked;
	res->guards_failed = total_failed;
	if (total_failed > 0) {
		snprintf(res->detail, sizeof(res->detail),
			 "identity matched %.24s but %d/%d guard bytes differ",
			 entry->id, total_failed, total_checked);
	}
	return total_failed;
}

static bool identity_matches(const struct tls_fp_build_entry *entry,
			     const struct tls_fp_identity *id)
{
	if (entry->status == TLS_FP_STATUS_RETIRED)
		return false;
	if (entry->size != 0 && entry->size != id->size)
		return false;
	if (entry->sha256[0] != '\0')
		return strcmp(entry->sha256, id->sha256) == 0;
	if (entry->build_id[0] != '\0' && id->has_build_id)
		return strcmp(entry->build_id, id->build_id) == 0;
	return false;
}

int tls_fp_resolve_in(const struct tls_fp_registry *reg, const char *target_path,
		      struct tls_fp_identity *id, struct tls_fp_resolve *res)
{
	if (!reg || !target_path || !id || !res) {
		errno = EINVAL;
		return -1;
	}
	memset(res, 0, sizeof(*res));
	if (reg->error[0] != '\0' && !reg->external_loaded) {
		res->status = TLS_FP_RESOLVE_REGISTRY_ERROR;
		snprintf(res->detail, sizeof(res->detail), "%s", reg->error);
		return 0;
	}
	for (size_t i = 0; i < reg->count; i++) {
		const struct tls_fp_build_entry *entry = &reg->entries[i];
		int failed;

		if (!identity_matches(entry, id))
			continue;
		failed = validate_entry_guards(target_path, entry, res);
		if (failed < 0) {
			res->status = TLS_FP_RESOLVE_IDENTITY_ERROR;
			snprintf(res->detail, sizeof(res->detail),
				 "failed to read guards for %s: %s", entry->id,
				 strerror(errno));
			return 0;
		}
		if (failed > 0) {
			res->status = TLS_FP_RESOLVE_GUARD_MISMATCH;
			res->entry = NULL;
			return 0;
		}
		res->status = TLS_FP_RESOLVE_MATCH;
		res->entry = entry;
		snprintf(res->detail, sizeof(res->detail),
			 "identity matched registry entry %s", entry->id);
		return 0;
	}
	res->status = TLS_FP_RESOLVE_UNKNOWN_BUILD;
	snprintf(res->detail, sizeof(res->detail),
		 "no registry entry matches sha256=%.64s",
		 id->sha256[0] ? id->sha256 : "unknown");
	return 0;
}

/* ------------------------------------------------------------------ */
/* names                                                               */
/* ------------------------------------------------------------------ */

const char *tls_fp_resolve_status_name(enum tls_fp_resolve_status status)
{
	switch (status) {
	case TLS_FP_RESOLVE_MATCH:
		return "verified";
	case TLS_FP_RESOLVE_UNKNOWN_BUILD:
		return "unknown_build";
	case TLS_FP_RESOLVE_GUARD_MISMATCH:
		return "guard_mismatch";
	case TLS_FP_RESOLVE_IDENTITY_ERROR:
		return "identity_error";
	case TLS_FP_RESOLVE_REGISTRY_ERROR:
		return "registry_error";
	}
	return "unknown";
}

const char *tls_fp_confidence_name(enum tls_fp_confidence confidence)
{
	switch (confidence) {
	case TLS_FP_CONFIDENCE_VERIFIED:
		return "verified";
	case TLS_FP_CONFIDENCE_OBSERVED:
		return "observed";
	case TLS_FP_CONFIDENCE_HEURISTIC:
		return "heuristic";
	case TLS_FP_CONFIDENCE_UNKNOWN:
		return "unknown";
	}
	return "unknown";
}

const char *tls_fp_entry_status_name(enum tls_fp_entry_status status)
{
	switch (status) {
	case TLS_FP_STATUS_ACTIVE:
		return "active";
	case TLS_FP_STATUS_UNVERIFIED:
		return "unverified";
	case TLS_FP_STATUS_RETIRED:
		return "retired";
	}
	return "unknown";
}
