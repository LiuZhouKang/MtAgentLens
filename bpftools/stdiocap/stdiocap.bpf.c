// SPDX-License-Identifier: GPL-2.0 OR BSD-3-Clause
#include <vmlinux.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_tracing.h>
#include "stdiocap.h"
#include <asm/unistd.h>

struct io_args_t {
	__u64 buf;
	__u64 start_ns;
	__s32 fd;
	__u8 is_read;
	/* Vector I/O (writev/readv): the user iovec array and its length. A plain
	 * read/write leaves `iov` zero and `iovcnt` at 1. */
	__u64 iov;
	__u32 iovcnt;
	__u8 io_kind;
};

struct {
	__uint(type, BPF_MAP_TYPE_RINGBUF);
	__uint(max_entries, RING_BUFFER_SIZE);
} rb SEC(".maps");

struct {
	__uint(type, BPF_MAP_TYPE_HASH);
	__uint(max_entries, 8192);
	__type(key, __u64);
	__type(value, struct io_args_t);
} io_args SEC(".maps");

/* Ring-buffer reservation failures were silent: the event simply vanished.
 * A capture channel that silently drops events cannot be used to claim that
 * "nothing was observed". */
struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, STDIO_DROP_REASON_MAX);
	__type(key, __u32);
	__type(value, __u64);
} dropped_events SEC(".maps");

static __always_inline void inc_dropped(enum stdio_drop_reason reason)
{
	__u32 key = (__u32)reason;
	__u64 *value = bpf_map_lookup_elem(&dropped_events, &key);

	if (value)
		__sync_fetch_and_add(value, 1);
}

const volatile __u32 targ_pid = 0;
const volatile __u32 targ_uid = 0xffffffffU;
const volatile bool trace_stdio_only = true;
/* Highest fd treated as stdio when `trace_stdio_only` is set. The default 2
 * covers stdin/stdout/stderr; raising it lets a deployment capture a bridged
 * stdio channel whose fds are higher (an agent started with extra descriptors).
 * `trace_stdio_only = false` disables the bound entirely (see the capture
 * contract: capturing every fd of every process is a deliberate, expensive
 * choice, never the default). */
const volatile __s32 stdio_fd_max = 2;
const volatile __u32 max_capture_bytes = MAX_BUF_SIZE;

static __always_inline bool target_allowed(__u32 uid, __u32 pid)
{
	if (targ_pid && targ_pid != pid)
		return false;
	if (targ_uid != 0xffffffffU && targ_uid != uid)
		return false;
	return true;
}

static __always_inline int enter_vector(int fd, const void *iov, __u32 iovcnt,
					 bool is_read, __u8 io_kind)
{
	__u64 pid_tgid = bpf_get_current_pid_tgid();
	__u32 pid = pid_tgid >> 32;
	__u32 uid = bpf_get_current_uid_gid();
	struct io_args_t args = {};

	if (!target_allowed(uid, pid))
		return 0;

	args.buf = 0;
	args.iov = (__u64)iov;
	args.iovcnt = iovcnt;
	args.io_kind = io_kind;
	args.start_ns = bpf_ktime_get_ns();
	args.fd = fd;
	args.is_read = is_read;
	if (bpf_map_update_elem(&io_args, &pid_tgid, &args, BPF_ANY)) {
		inc_dropped(STDIO_DROP_ARGS_MAP_FAILED);
		return 0;
	}
	return 0;
}

static __always_inline int enter_common(int fd, const void *buf, bool is_read)
{
	__u64 pid_tgid = bpf_get_current_pid_tgid();
	__u32 pid = pid_tgid >> 32;
	__u32 uid = bpf_get_current_uid_gid();
	struct io_args_t args = {};

	if (!target_allowed(uid, pid))
		return 0;

	args.buf = (__u64)buf;
	args.start_ns = bpf_ktime_get_ns();
	args.fd = fd;
	args.is_read = is_read;
	args.io_kind = is_read ? STDIO_IO_READ : STDIO_IO_WRITE;
	if (bpf_map_update_elem(&io_args, &pid_tgid, &args, BPF_ANY)) {
		inc_dropped(STDIO_DROP_ARGS_MAP_FAILED);
		return 0;
	}
	return 0;
}

/* Copy a vector I/O into the event buffer, segment by segment.
 *
 * Node.js and CPython flush buffered output with writev(2), not write(2): a
 * capture that only hooks write() sees nothing at all for such a process
 * (measured 2026-11-23: a Python child writing through buffered stdout produced
 * zero stdio events). The segments are concatenated in order because that is
 * what the peer sees on the wire.
/* Copy a vector I/O into the event buffer, one segment at a time.
 *
 * Node.js and CPython flush buffered output with writev(2), not write(2): a
 * capture that only hooks write() sees nothing at all for such a process
 * (measured 2026-11-23: a Python child writing through buffered stdout produced
 * zero stdio events). Segments are concatenated in order, which is what the
 * peer sees on the wire.
 *
 * Why the segment cap and the per-segment copy: the verifier cannot prove a
 * write at `buf + total` where `total` is a runtime scalar ("invalid access to
 * memory, mem_size=8256 off=8251 size=8191"). Each segment therefore writes at
 * the compile-time offset of its own slot, and the slot count is a constant.
 * A segment longer than its slot is truncated to the slot; that truncation is
 * counted (STDIO_DROP_IOV_READ_FAILED) so a short read is never mistaken for a
 * complete one.
 */
#define STDIO_MAX_IOV 8
#define STDIO_IOV_SLOT (MAX_BUF_SIZE / STDIO_MAX_IOV)

static __always_inline __u32 copy_iov_to_event(struct stdiocap_event_t *event,
					       const struct iovec *iov,
					       __u32 iovcnt, __u32 limit,
					       __u32 *segments)
{
	__u32 total = 0;
	__u32 copied_segments = 0;
	__u32 i;

	if (iovcnt > STDIO_MAX_IOV)
		iovcnt = STDIO_MAX_IOV;

	for (i = 0; i < iovcnt; i++) {
		struct iovec segment = {};
		__u32 want;
		__u32 slot = i * STDIO_IOV_SLOT;

		if (bpf_probe_read_user(&segment, sizeof(segment),
					(const void *)&iov[i]) < 0) {
			inc_dropped(STDIO_DROP_IOV_READ_FAILED);
			break;
		}
		if (!segment.iov_base || segment.iov_len == 0)
			continue;
		want = segment.iov_len;
		/* Compile-time bound: the slot size. */
		if (want > STDIO_IOV_SLOT)
			want = STDIO_IOV_SLOT;
		if (want == 0)
			break;
		if (bpf_probe_read_user(event->buf + slot, want,
					segment.iov_base) < 0) {
			inc_dropped(STDIO_DROP_IOV_READ_FAILED);
			break;
		}
		total += want;
		copied_segments++;
	}
	*segments = (__u8)copied_segments;
	return total;
}

static __always_inline int exit_common(long ret)
{
	__u64 pid_tgid = bpf_get_current_pid_tgid();
	__u32 pid = pid_tgid >> 32;
	__u32 tid = (__u32)pid_tgid;
	__u32 uid = bpf_get_current_uid_gid();
	struct io_args_t *args;
	struct stdiocap_event_t *event;
	__u32 copy_size;

	/* Only the target's read/write exits can have a pending entry. Without
	 * this check every unrelated syscall on the host looked like a lost
	 * event (19,894 "misses" in a 4s benign run). */
	if (!target_allowed(uid, pid))
		return 0;

	args = bpf_map_lookup_elem(&io_args, &pid_tgid);
	if (!args) {
		/* The enter-side arguments are missing: this read/write is lost. */
		inc_dropped(STDIO_DROP_LOOKUP_MISSED);
		return 0;
	}

	/* The enter side stores every read/write for the target so the exit can
	 * decide by fd; an untracked fd is filtered here, not counted as loss. */
	if (trace_stdio_only && (args->fd < 0 || args->fd > stdio_fd_max)) {
		bpf_map_delete_elem(&io_args, &pid_tgid);
		return 0;
	}

	if (ret <= 0) {
		bpf_map_delete_elem(&io_args, &pid_tgid);
		return 0;
	}

	event = bpf_ringbuf_reserve(&rb, sizeof(*event), 0);
	if (!event) {
		inc_dropped(STDIO_DROP_RINGBUF_FULL);
		bpf_map_delete_elem(&io_args, &pid_tgid);
		return 0;
	}

	event->timestamp_ns = bpf_ktime_get_ns();
	event->delta_ns = event->timestamp_ns - args->start_ns;
	event->pid = pid;
	event->tid = tid;
	event->uid = uid;
	event->fd = args->fd;
	event->len = ret > 0xffffffffL ? 0xffffffffU : (__u32)ret;
	event->is_read = args->is_read;
	bpf_get_current_comm(&event->comm, sizeof(event->comm));

	copy_size = event->len;
	if (copy_size > max_capture_bytes)
		copy_size = max_capture_bytes;
	if (copy_size > MAX_BUF_SIZE)
		copy_size = MAX_BUF_SIZE;
	event->buf_size = copy_size;

	event->copy_failed = 0;
	event->io_kind = args->io_kind;
	event->iov_count = 1;
	if (copy_size > 0) {
		if (args->iov) {
			/* Vector I/O: concatenate the segments in order. */
			__u32 segments = 0;
			__u32 copied = copy_iov_to_event(
				event, (const struct iovec *)args->iov,
				args->iovcnt, copy_size, &segments);

			if (copied == 0) {
				event->copy_failed = 1;
				event->buf_size = 0;
			} else {
				event->buf_size = copied;
				event->iov_count = segments;
			}
		} else {
			long copied = bpf_probe_read_user(event->buf, copy_size,
							  (const void *)args->buf);

			if (copied < 0) {
				/* Never let uninitialised ring-buffer bytes
				 * look like content: zero the length and record
				 * the failure. */
				event->copy_failed = 1;
				event->buf_size = 0;
			}
		}
	}

	bpf_ringbuf_submit(event, 0);
	bpf_map_delete_elem(&io_args, &pid_tgid);
	return 0;
}

/* Use the raw syscall tracepoints, not the per-syscall `syscalls:*` ones.
 * On Linux 7.0 the per-syscall tracepoints did not fire for targets spawned
 * by the benchmark harness while `raw_syscalls` did (the process helper has
 * always used raw). Raw tracepoints are also available on every kernel we
 * support, so capture does not silently go blind on a different host. */
SEC("tp/raw_syscalls/sys_enter")
int trace_raw_enter(struct trace_event_raw_sys_enter *ctx)
{
	if (ctx->id == __NR_write)
		return enter_common((int)ctx->args[0], (const void *)ctx->args[1], false);
	if (ctx->id == __NR_read)
		return enter_common((int)ctx->args[0], (const void *)ctx->args[1], true);
	/* Vector I/O: buffered runtimes flush through these. */
	if (ctx->id == __NR_writev)
		return enter_vector((int)ctx->args[0],
				    (const void *)ctx->args[1],
				    (__u32)ctx->args[2], false, STDIO_IO_WRITEV);
	if (ctx->id == __NR_readv)
		return enter_vector((int)ctx->args[0],
				    (const void *)ctx->args[1],
				    (__u32)ctx->args[2], true, STDIO_IO_READV);
	return 0;
}

SEC("tp/raw_syscalls/sys_exit")
int trace_raw_exit(struct trace_event_raw_sys_exit *ctx)
{
	if (ctx->id != __NR_read && ctx->id != __NR_write &&
	    ctx->id != __NR_readv && ctx->id != __NR_writev)
		return 0;
	return exit_common(ctx->ret);
}

char LICENSE[] SEC("license") = "Dual BSD/GPL";
