// SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause)
#ifndef __STDIOCAP_H
#define __STDIOCAP_H

#define MAX_BUF_SIZE 8192
#define RING_BUFFER_SIZE (1024 * 1024)
#define TASK_COMM_LEN 16

/* Loss reasons in the dropped_events array map (shared with userspace). */
enum stdio_drop_reason {
	STDIO_DROP_RINGBUF_FULL = 0,
	STDIO_DROP_ARGS_MAP_FAILED = 1,
	STDIO_DROP_LOOKUP_MISSED = 2,
	/* A vector I/O (writev/readv) whose iovec array or a segment buffer could
	 * not be read. The event is still emitted with what was captured and this
	 * counter records the shortfall, so a truncated vector write is never
	 * mistaken for a complete one. */
	STDIO_DROP_IOV_READ_FAILED = 3,
	STDIO_DROP_REASON_MAX = 4,
};

struct stdiocap_event_t {
	__u64 timestamp_ns;
	__u64 delta_ns;
	__u32 pid;
	__u32 tid;
	__u32 uid;
	__s32 fd;
	__u32 len;
	__u32 buf_size;
	__u8 is_read;
	/* 1 when bpf_probe_read_user failed; buf_size is then 0. */
	__u8 copy_failed;
	/* Which syscall produced this event (enum stdio_io_kind). A vector write
	 * and a plain write are both "stdout bytes" to a consumer, but knowing the
	 * kind is what lets a reader tell a single write from a multi-segment
	 * vector, and lets the drop counters stay interpretable. */
	__u8 io_kind;
	/* Number of iovec segments the syscall carried (1 for read/write). */
	__u8 iov_count;
	char comm[TASK_COMM_LEN];
	__u8 buf[MAX_BUF_SIZE];
};

/* The syscall family that produced a stdio event. */
enum stdio_io_kind {
	STDIO_IO_WRITE = 0,
	STDIO_IO_READ = 1,
	STDIO_IO_WRITEV = 2,
	STDIO_IO_READV = 3,
	STDIO_IO_KIND_MAX = 4,
};

#endif /* __STDIOCAP_H */
