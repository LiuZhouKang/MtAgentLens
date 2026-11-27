// SPDX-License-Identifier: GPL-2.0 OR BSD-3-Clause
/* Copyright (c) 2020 Facebook */
#include "vmlinux.h"
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_tracing.h>
#include <bpf/bpf_core_read.h>
#include <bpf/bpf_endian.h>
#include "process.h"
#include <asm/unistd.h>

char LICENSE[] SEC("license") = "Dual BSD/GPL";

struct {
	__uint(type, BPF_MAP_TYPE_HASH);
	__uint(max_entries, 8192);
	__type(key, pid_t);
	__type(value, u64);
} exec_start SEC(".maps");

struct {
	__uint(type, BPF_MAP_TYPE_RINGBUF);
	/* 1MiB -> 8MiB -> 32MiB: 8MiB still overflowed while the single consumer
	 * stalls in the inline Observer LLM call (~12.3k events of ~680B). */
	__uint(max_entries, 512 * 1024 * 1024);
} rb SEC(".maps");

/* Every loss is counted at its cause (enum drop_reason lives in process.h,
 * shared with the userspace reader). A single total cannot distinguish a full
 * ring buffer from a failed userspace read; keep the sum for compatibility and
 * emit the per-reason split. */
struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, DROP_REASON_MAX);
	__type(key, __u32);
	__type(value, __u64);
} dropped_events SEC(".maps");


/* Connected-socket send metadata.
 *
 * send(2)/sendmsg(2) — and glibc's send() on a connected socket, which uses
 * sendto(NULL) — carry no usable sockaddr. A kprobe on sock_sendmsg records
 * the resolved family/peer for the current TID; the raw syscall exit turns a
 * staged send-family event into NETWORK_SEND only when this metadata says the
 * socket is AF_INET/AF_INET6. AF_UNIX and other local IPC stay filtered, so
 * adding send coverage does not change the egress noise boundary. */
struct send_meta {
    __u16 family;
    __u16 port;
    __u32 addr;
    __u8 addr6[16];
    __u8 supported;
    __u8 peer_source;
    /* AF_UNIX channel identity (ADR-0046): the socket inode, system-wide
     * unique and shared by both endpoints. 0 when unreadable. */
    __u64 unix_inode;
};

struct {
    __uint(type, BPF_MAP_TYPE_HASH);
    __uint(max_entries, 8192);
    __type(key, __u32);
    __type(value, struct send_meta);
} send_meta_map SEC(".maps");

struct {
    __uint(type, BPF_MAP_TYPE_ARRAY);
    __uint(max_entries, 6);
    __type(key, __u32);
    __type(value, struct send_miss_sample);
} send_miss_by_op SEC(".maps");

/* Writable from userspace after load: true only when the sock_sendmsg kprobe
 * attached. When false, send-family events are not staged at all and the
 * userspace diagnostic names the coverage gap instead of silently dropping. */
bool send_meta_ready = false;
/* Mirror map for the recv family (ADR-0039): socket metadata resolved by the
 * probe_sock_recvmsg kprobe, consumed at sys_exit to decide whether a staged
 * recv buffer belongs to a loopback peer (payload capture). Same value type
 * as send_meta; the two maps are kept separate so a recv cannot be attached to
 * a send metadata slot (TID reuse between the two probes is unsynchronised). */
struct {
    __uint(type, BPF_MAP_TYPE_HASH);
    __uint(max_entries, 8192);
    __type(key, __u32);
    __type(value, struct send_meta);
} recv_meta_map SEC(".maps");
/* Writable from userspace after load: true only when the probe_sock_recvmsg
 * kprobe attached. When false, recv buffers are never staged and the userspace
 * diagnostic names the coverage gap (mirror of send_meta_ready). */
bool recv_meta_ready = false;
/* Diagnostics: prove the recv kprobe is firing and the cache is written. */
__u64 recv_meta_probe_calls = 0;
__u64 recv_meta_probe_updates = 0;
/* write(2)/writev(2) on connected sockets (Node/libuv, OpenSSL socket BIO). */
bool socket_write_ready = false;
/* Diagnostics: prove the kprobe is firing and the cache is written. */
__u64 send_meta_probe_calls = 0;
__u64 send_meta_probe_updates = 0;
__u64 send_meta_miss_diag = 0;

const volatile unsigned long long min_duration_ns = 0;
/* nsfs device measured by the loader, never inferred from a PID number. */
const volatile unsigned long long pid_namespace_device = 0;
const volatile unsigned long long pid_namespace_inode = 0;

/* Iterator output is a fixed binary event, not a ring action or EXEC. */
struct {
    __uint(type, BPF_MAP_TYPE_PERCPU_ARRAY);
    __uint(max_entries, 1);
    __type(key, __u32);
    __type(value, struct event);
} snapshot_scratch SEC(".maps");

static __always_inline void snapshot_monitor_pid(struct event *e,
                                                 struct task_struct *task)
{
    struct pid *pid = BPF_CORE_READ(task, thread_pid);
    unsigned int level = BPF_CORE_READ(pid, level);
    e->pid_namespace.error = PID_NAMESPACE_UNAVAILABLE;
    if (!pid || level > 32 || !pid_namespace_device || !pid_namespace_inode)
        return;
    /* PID namespace levels are kernel-bounded. Read each upid through CO-RE
     * offsets/sizes; never copy a variable kernel layout onto a C stack type. */
    for (unsigned int i = 0; i < 33; i++) {
        if (i > level)
            break;
        const char *entry = (const char *)pid + bpf_core_field_offset(struct pid, numbers)
                          + i * bpf_core_type_size(struct upid);
        struct pid_namespace *ns = NULL;
        int nr = 0;
        if (bpf_probe_read_kernel(&ns, sizeof(ns), entry + bpf_core_field_offset(struct upid, ns)) || !ns)
            continue;
        if (BPF_CORE_READ(ns, ns.inum) != pid_namespace_inode)
            continue;
        if (bpf_probe_read_kernel(&nr, sizeof(nr), entry + bpf_core_field_offset(struct upid, nr)) || nr <= 0)
            return;
        e->pid_namespace.device = pid_namespace_device;
        e->pid_namespace.inode = pid_namespace_inode;
        e->pid_namespace.tgid = nr;
        e->pid_namespace.error = 0;
        return;
    }
}

SEC("iter/task")
int snapshot_tasks(struct bpf_iter__task *ctx)
{
    struct task_struct *task = ctx->task;
    struct event *e;
    __u32 key = 0;
    int pid, tgid;
    if (!task)
        return 0;
    pid = BPF_CORE_READ(task, pid);
    tgid = BPF_CORE_READ(task, tgid);
    if (pid <= 0 || pid != tgid || !BPF_CORE_READ(task, mm) || BPF_CORE_READ(task, exit_state))
        return 0;
    e = bpf_map_lookup_elem(&snapshot_scratch, &key);
    if (!e)
        return 0;
    __builtin_memset(e, 0, sizeof(*e));
    e->type = EVENT_TYPE_PROCESS_SNAPSHOT;
    e->pid = tgid;
    e->ppid = BPF_CORE_READ(task, real_parent, tgid);
    e->start_time_ns = BPF_CORE_READ(task, start_time);
    e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
    if (!e->start_time_ns)
        return 0;
    e->timestamp_ns = bpf_ktime_get_ns();
    bpf_core_read_str(e->comm, sizeof(e->comm), &task->comm);
    struct pid *pgrp = BPF_CORE_READ(task, signal, pids[PIDTYPE_PGID]);
    if (pgrp)
        e->pgid = BPF_CORE_READ(pgrp, numbers[0].nr);
    /* This is the iterated task, not current (the iterator reader). */
    e->cgroup_id = BPF_CORE_READ(task, cgroups, dfl_cgrp, kn, id);
    snapshot_monitor_pid(e, task);
    bpf_seq_write(ctx->meta->seq, e, sizeof(*e));
    return 0;
}


static __always_inline void fill_exec_pid_namespace(struct event *e,
                                                   struct task_struct *task)
{
    struct bpf_pidns_info mapped = {};
    unsigned long long inode = 0;
    long error;

    e->pid_namespace.error = PID_NAMESPACE_UNAVAILABLE;
    if (!pid_namespace_device)
        return;
    if (BPF_CORE_READ_INTO(&inode, task, nsproxy, pid_ns_for_children, ns.inum)
        || !inode)
        return;
    /* for_children can differ from the active namespace after unshare().
     * The helper validates dev/inode against the active namespace; failure
     * must stay unknown rather than claiming the future child namespace. */
    error = bpf_get_ns_current_pid_tgid(pid_namespace_device, inode,
                                      &mapped, sizeof(mapped));
    if (error) {
        e->pid_namespace.error = error;
        return;
    }
    if (!mapped.tgid)
        return;
    e->pid_namespace.error = 0;
    e->pid_namespace.device = pid_namespace_device;
    e->pid_namespace.inode = inode;
    e->pid_namespace.tgid = mapped.tgid;
}


static __always_inline void inc_dropped(enum drop_reason reason)
{
	__u32 key = (__u32)reason;
	__u64 *cnt = bpf_map_lookup_elem(&dropped_events, &key);

	if (cnt)
		__sync_fetch_and_add(cnt, 1);
}

/* Failed reads need their original process context before userspace filtering.
 * A missing notice remains in the global counter and therefore unattributed. */
static __always_inline void report_user_read_failed(int syscall_id, const void *src)
{
    struct event *e;
    struct task_struct *task;

    inc_dropped(DROP_USER_READ_FAILED);
    e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
    if (!e)
        return;
    __builtin_memset(e, 0, sizeof(*e));
    e->type = EVENT_TYPE_CAPTURE_LOSS;
    e->capture_loss_reason = DROP_USER_READ_FAILED;
    e->pid = bpf_get_current_pid_tgid() >> 32;
    e->timestamp_ns = bpf_ktime_get_ns();
    task = (struct task_struct *)bpf_get_current_task();
    e->ppid = BPF_CORE_READ(task, real_parent, tgid);
    e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
    e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
    e->file_op.flags = syscall_id;
    e->syscall_ret = (long long)(unsigned long long)src;
    bpf_get_current_comm(&e->comm, sizeof(e->comm));
    bpf_ringbuf_submit(e, 0);
}

/* Read a user path string without dropping the event when the string is
 * longer than the destination buffer: bpf_probe_read_user_str() returns
 * -ENAMETOOLONG instead of a prefix. Fall back to a bounded byte read and
 * NUL-terminate, so an over-long path truncates instead of becoming a lost
 * action (real Claude Code runs produced 92 such notices in 140 s). */
static __always_inline int read_user_path(char *dst, size_t size, const char *src)
{
    if (bpf_probe_read_user_str(dst, size, src) >= 0)
        return 0;
    if (!size)
        return -1;
    /* Reading a fixed 127-byte prefix from a pointer near a page boundary
     * faults into the next (possibly unmapped) page. Bound the fallback to the
     * current page: a truncated prefix is recoverable, a lost action is not. */
    /* Use only constant-length reads so the verifier can bound the stack write.
     * A 127-byte read that would cross the page boundary is shortened to a
     * small constant prefix; the action survives with a truncated path. */
    unsigned long offset = (unsigned long)src & 4095UL;
    size_t take = size - 1;
    if (offset > 4096UL - take) {
        take = 32;
        if (offset > 4096UL - take)
            take = 1;
    }
    if (bpf_probe_read_user(dst, take, src) < 0) {
        /* Final diagnostic/robustness step: if even one byte is unreadable the
         * pointer is genuinely invalid; otherwise keep the action with a
         * minimal prefix rather than reporting it as lost. */
        if (bpf_probe_read_user(dst, 1, src) < 0)
            return -1;
        dst[1] = '\0';
        return 0;
    }
    dst[take] = '\0';
    return 0;
}

/* Pending entry arguments are keyed by TID until raw_syscalls/sys_exit.
 * A failed allocation is a measured capture loss, never a successful action. */
struct {
    __uint(type, BPF_MAP_TYPE_HASH);
    __uint(max_entries, 8192);
    __type(key, __u32);
    __type(value, struct event);
} pending_syscalls SEC(".maps");

/* True when an AF_INET/AF_INET6 peer address is a loopback address:
 * 127.0.0.0/8 for IPv4 (stored network byte order), ::1 for IPv6. */
static __always_inline bool is_loopback_peer(__u16 family, __u32 addr,
                                             const __u8 addr6[16])
{
    if (family == MTL_AF_INET) {
        /* 127.0.0.1 in network byte order stored little-endian is
         * 0x0100007f on x86; the high byte is the first octet. Any
         * 127.x.x.x is loopback, so mask the first octet. */
        return (addr & 0x000000ffU) == 0x7fU;
    }
    if (family == MTL_AF_INET6) {
        /* ::1 is all zeros except the last byte. */
        int i;
        for (i = 0; i < 15; i++)
            if (addr6[i] != 0)
                return false;
        return addr6[15] == 1;
    }
    return false;
}

/* Emit a loopback HTTP payload event (ADR-0035).
 *
 * Called from complete_syscall after the send-family metadata is resolved,
 * only when the peer is loopback and a userspace buffer pointer was staged.
 * The payload event is a separate ring-buffer entry; the normal NETWORK_SEND
 * event is emitted exactly as before whether or not a payload follows.
 */
static __always_inline void emit_loopback_payload(struct event *meta_event,
                                                  const void *user_buf,
                                                  __u32 requested_len,
                                                  bool recv_dir)
{
    struct payload_event *pe;
    pid_t pid = bpf_get_current_pid_tgid() >> 32;
    struct task_struct *task;
    __u32 copy_len;

    if (!user_buf || requested_len == 0)
        return;
    /* Reserve the full entry (header + buf). The buf bytes that are not
     * copied stay untouched; buf_size bounds what consumers read, so a
     * 8 KiB memset is unnecessary and would fail BPF compilation (clang
     * turns a large __builtin_memset into a libcall). Only the header is
     * zeroed; tls_capture uses the same header-zero + bounded-buf pattern. */
    pe = bpf_ringbuf_reserve(&rb, sizeof(*pe), 0);
    if (!pe) {
        inc_dropped(DROP_RINGBUF_FULL);
        return;
    }
    __builtin_memset(pe, 0,
                     __builtin_offsetof(struct payload_event, buf));
    pe->type = EVENT_TYPE_NETWORK_PAYLOAD;
    pe->recv_dir = recv_dir;
    pe->pid = pid;
    pe->ppid = 0;
    pe->timestamp_ns = bpf_ktime_get_ns();
    task = (struct task_struct *)bpf_get_current_task();
    pe->ppid = BPF_CORE_READ(task, real_parent, tgid);
    pe->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
    pe->parent_start_time_ns = BPF_CORE_READ(task, real_parent,
                                             group_leader, start_time);
    bpf_get_current_comm(&pe->comm, sizeof(pe->comm));
    pe->family = meta_event->net_op.family;
    pe->port = meta_event->net_op.port;
    pe->addr = meta_event->net_op.addr;
    pe->len = requested_len;
    copy_len = requested_len > MAX_PAYLOAD_LEN ? MAX_PAYLOAD_LEN : requested_len;
    pe->buf_size = copy_len;
    if (copy_len > 0) {
        if (bpf_probe_read_user(pe->buf, copy_len, user_buf) < 0) {
            inc_dropped(DROP_PAYLOAD_READ_FAILED);
            bpf_ringbuf_discard(pe, 0);
            return;
        }
    }
    bpf_ringbuf_submit(pe, 0);
}

static __always_inline int stage_syscall(struct event *e)
{
    __u32 tid = (__u32)bpf_get_current_pid_tgid();
    if (bpf_map_update_elem(&pending_syscalls, &tid, e, BPF_ANY))
        inc_dropped(DROP_PENDING_TABLE_FULL);
    bpf_ringbuf_discard(e, 0);
    return 0;
}

SEC("tp/raw_syscalls/sys_exit")
int complete_syscall(struct trace_event_raw_sys_exit *ctx)
{
    /* Capture the return value before any map work, for the same reason as
     * `enter_syscall` (ADR-0191): once register allocation changes, a later
     * `ctx->ret` load can be lowered to `r = r6 + off` and the verifier rejects
     * it with the opaque `-EACCES`. It happens to compile cleanly today, which
     * makes the fragility invisible until someone adds code above it. */
    long syscall_ret = ctx->ret;
    __u32 tid = (__u32)bpf_get_current_pid_tgid();
    struct event *pending = bpf_map_lookup_elem(&pending_syscalls, &tid);
    if (!pending)
        return 0;
    struct event *e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
    if (!e) {
        inc_dropped(DROP_RINGBUF_FULL);
        bpf_map_delete_elem(&pending_syscalls, &tid);
        return 0;
    }
    __builtin_memcpy(e, pending, sizeof(*e));
    /* raw_syscalls/sys_enter sees the path page before the syscall faults it
     * in; bpf_probe_read_user cannot fault, so the enter read fails for a
     * not-yet-resident page even though openat() itself succeeds. Retry after
     * the syscall, when getname() has made the bytes resident. */
    if (e->type == EVENT_TYPE_FILE_OPERATION && e->file_op.op == FILE_OP_OPEN &&
        e->file_op.filepath[0] == '\0' && e->syscall_ret != 0) {
        unsigned long long retry = (unsigned long long)e->syscall_ret;
        char path[MAX_FILENAME_LEN] = {};
        if (read_user_path(path, sizeof(path), (const char *)(unsigned long)retry) < 0) {
            report_user_read_failed((int)ctx->id, (const void *)(unsigned long)retry);
            bpf_ringbuf_discard(e, 0);
            bpf_map_delete_elem(&pending_syscalls, &tid);
            return 0;
        }
        __builtin_memcpy(e->file_op.filepath, path, sizeof(path));
    }
    e->syscall_ret = syscall_ret;
    e->syscall_completed = true;
    if (e->type == EVENT_TYPE_FILE_OPERATION && e->file_op.op == FILE_OP_OPEN)
        e->file_op.fd = syscall_ret >= 0 ? syscall_ret : -1;
    /* REVERTED (ADR-0126): an fd->path map populated here dropped events in 4 of 5
     * captures (0 / 4,574 / 7,122 / 22,044 / 19,955). The update runs on every
     * open, and at ~5k events/s that cost is enough to refill the ringbuf. Content
     * capture needs a cheaper design than "one map write per open". */
    /* send-family events have no sockaddr: resolve the socket family/peer
     * from the sock_sendmsg kprobe metadata before deciding to emit. */
    if (e->type == EVENT_TYPE_NETWORK_OPERATION &&
        (e->net_op.op == NET_OP_SEND || e->net_op.op == NET_OP_SENDMSG ||
         (e->net_op.op == NET_OP_SENDTO && e->net_op.family == 0))) {
        struct send_meta *meta = bpf_map_lookup_elem(&send_meta_map, &tid);
        if (meta) {
            if (meta->family != MTL_AF_INET &&
                meta->family != MTL_AF_INET6 &&
                meta->family != MTL_AF_UNIX) {
                /* A transport this build does not model. It is *counted*
                 * (DROP_UNMODELLED_FAMILY) rather than dropped silently:
                 * "we did not model it" is a coverage fact, and the old
                 * "filtered by design" wording hid it entirely (ADR-0046). */
                inc_dropped(DROP_UNMODELLED_FAMILY);
                bpf_map_delete_elem(&send_meta_map, &tid);
                bpf_ringbuf_discard(e, 0);
                bpf_map_delete_elem(&pending_syscalls, &tid);
                return 0;
            }
            /* AF_UNIX is a first-class channel now: keep the event and carry
             * the socket inode so userspace can key the channel on it. */
            if (meta->family == MTL_AF_UNIX) {
                e->net_op.unix_family = 1;
                e->net_op.unix_inode = meta->unix_inode;
            }
            e->net_op.family = meta->family;
            e->net_op.supported = meta->supported;
            e->net_op.addr = meta->addr;
            e->net_op.port = meta->port;
            e->net_op.peer_source = meta->peer_source;
            __builtin_memcpy(e->net_op.addr6, meta->addr6,
                             sizeof(e->net_op.addr6));
            /* Loopback payload capture (ADR-0035): only when the socket peer
             * resolved to a loopback address and a userspace buffer pointer
             * was staged at enter. Everything else emits NETWORK_SEND exactly
             * as before — the payload path never changes the metadata event. */
            if (e->net_op.payload_ptr != 0 &&
                is_loopback_peer(e->net_op.family, e->net_op.addr,
                                 e->net_op.addr6)) {
                emit_loopback_payload(
                    e, (const void *)(unsigned long)e->net_op.payload_ptr,
                    e->net_op.len, false);
            }
            bpf_map_delete_elem(&send_meta_map, &tid);
        } else {
            /* A successful send-family syscall that reached the socket layer
             * must have metadata. Missing it is a measured loss, never an
             * invented event. Failed syscalls (EBADF, ENOTSOCK, ...) never
             * reach sock_sendmsg and are silently filtered. */
            if (e->syscall_ret >= 0) {
                __u32 op_key = e->net_op.op;
                struct send_miss_sample *sample =
                    bpf_map_lookup_elem(&send_miss_by_op, &op_key);

                inc_dropped(DROP_SEND_META_MISSING);
                send_meta_miss_diag++;
                if (sample) {
                    if (sample->count == 0) {
                        sample->pid = e->pid;
                        sample->op = e->net_op.op;
                        bpf_get_current_comm(&sample->comm,
                                             sizeof(sample->comm));
                    }
                    sample->count++;
                }
            }
            bpf_ringbuf_discard(e, 0);
            bpf_map_delete_elem(&pending_syscalls, &tid);
            return 0;
        }
    }
    if (e->type == EVENT_TYPE_NETWORK_OPERATION &&
        (e->net_op.op == NET_OP_SEND || e->net_op.op == NET_OP_SENDMSG ||
         e->net_op.op == NET_OP_SENDTO))
        bpf_map_delete_elem(&send_meta_map, &tid);

    /* recv-family loopback payload capture (ADR-0039). The staged user buffer
     * is filled by the syscall, so the emitted bytes are [0, ret) — ret is
     * the number of bytes actually received. The peer is resolved from the
     * recv_meta kprobe; a non-loopback peer (or a failed syscall) discards. */
    if (e->type == EVENT_TYPE_NETWORK_OPERATION && e->net_op.op == NET_OP_RECV) {
        struct send_meta *meta = bpf_map_lookup_elem(&recv_meta_map, &tid);
        if (meta) {
            e->net_op.family = meta->family;
            e->net_op.supported = meta->supported;
            e->net_op.addr = meta->addr;
            e->net_op.port = meta->port;
            e->net_op.peer_source = meta->peer_source;
            __builtin_memcpy(e->net_op.addr6, meta->addr6,
                             sizeof(e->net_op.addr6));
            if (e->net_op.payload_ptr != 0 && e->syscall_ret > 0 &&
                is_loopback_peer(e->net_op.family, e->net_op.addr,
                                 e->net_op.addr6)) {
                emit_loopback_payload(
                    e, (const void *)(unsigned long)e->net_op.payload_ptr,
                    (__u32)e->syscall_ret, true);
            }
            bpf_map_delete_elem(&recv_meta_map, &tid);
        } else {
            /* A successful recv reaching the socket layer must have metadata;
             * missing it is a measured loss (mirror of the send path). */
            if (e->syscall_ret >= 0)
                inc_dropped(DROP_RECV_META_MISSING);
            bpf_map_delete_elem(&recv_meta_map, &tid);
        }
    }
    bpf_map_delete_elem(&pending_syscalls, &tid);
    bpf_ringbuf_submit(e, 0);
    return 0;
}

/*
 * Bash readline uretprobe handler.
 *
 * The section name is a bare label: it must NOT carry an absolute path.
 * `SEC("uretprobe//usr/bin/bash:readline")` made libbpf resolve the binary at
 * load time, and libbpf aborts the entire attach sequence on the first failure
 * while this program is `progs[0]` — so on a system without /usr/bin/bash
 * (NixOS, musl-only images) `process_bpf__attach` failed and none of the
 * exec/exit/open programs were attached either. The collector's userspace
 * resolves the real bash path and attaches this probe by hand (see
 * `attach_bash_readline` in process.c).
 */
SEC("uretprobe/readline")
int BPF_URETPROBE(bash_readline, const void *ret)
{
	struct event *e;
	struct task_struct *task;
	char comm[TASK_COMM_LEN];
	u32 pid;

	if (!ret)
		return 0;

	/* Check if this is actually bash */
	bpf_get_current_comm(&comm, sizeof(comm));
	if (comm[0] != 'b' || comm[1] != 'a' || comm[2] != 's' || comm[3] != 'h' || comm[4] != 0)
		return 0;

	pid = bpf_get_current_pid_tgid() >> 32;

	/* Reserve sample from BPF ringbuf */
	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	/* Fill out the sample with bash readline data */
	e->type = EVENT_TYPE_BASH_READLINE;
	e->pid = pid;
	e->ppid = 0; /* Not relevant for bash commands */
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	/* pid-reuse protection. These must be populated on EVERY event type:
	 * a reused ring-buffer slot otherwise leaks whatever the previous
	 * occupant wrote, and the consumer takes that value as the process's
	 * real start time — corrupting ProcessId identity downstream. */
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));
	bpf_probe_read_user_str(&e->command, sizeof(e->command), ret);

	/* Submit to user-space for post-processing */
	bpf_ringbuf_submit(e, 0);
	return 0;
}

SEC("tp/sched/sched_process_exec")
int handle_exec(struct trace_event_raw_sched_process_exec *ctx)
{
	struct task_struct *task;
	unsigned fname_off;
	struct event *e;
	pid_t pid;
	u64 ts;

	/* Get process info */
	pid = bpf_get_current_pid_tgid() >> 32;
	task = (struct task_struct *)bpf_get_current_task();

	/* remember time exec() was executed for this PID */
	ts = bpf_ktime_get_ns();
	bpf_map_update_elem(&exec_start, &pid, &ts, BPF_ANY);

	/* don't emit exec events when minimum duration is specified */
	if (min_duration_ns)
		return 0;

	/* reserve sample from BPF ringbuf */
	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	/* fill out the sample with data */
	e->type = EVENT_TYPE_PROCESS;
	e->exit_event = false;
	e->syscall_completed = true;
	e->syscall_ret = 0;
	e->pid = pid;
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->timestamp_ns = ts;
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	fname_off = ctx->__data_loc_filename & 0xFFFF;
	bpf_probe_read_str(&e->filename, sizeof(e->filename), (void *)ctx + fname_off);

	/* Capture full command line with arguments from mm->arg_start */
	struct mm_struct *mm = BPF_CORE_READ(task, mm);
	unsigned long arg_start = BPF_CORE_READ(mm, arg_start);
	unsigned long arg_end = BPF_CORE_READ(mm, arg_end);
	unsigned long arg_len = arg_end - arg_start;

	/* Limit to buffer size */
	if (arg_len > MAX_COMMAND_LEN - 1)
		arg_len = MAX_COMMAND_LEN - 1;

	/* Read command line from userspace memory.
	 *
	 * `bpf_probe_read_user_str` stops at the first NUL, which is the end of
	 * argv[0]: every event carried only the program name and the argument
	 * list — the part that identifies the action — was lost. Read the raw
	 * argv block instead and turn the separators into spaces.
	 */
	if (arg_len > 0) {
		unsigned long read_len = arg_len < MAX_COMMAND_LEN - 1 ? arg_len : MAX_COMMAND_LEN - 1;
		long ret = bpf_probe_read_user(e->full_command, read_len, (void *)arg_start);
		if (ret < 0) {
			/* Fallback to just comm if we can't read cmdline */
			bpf_probe_read_kernel_str(&e->full_command, sizeof(e->full_command), e->comm);
		} else {
			/* Replace null bytes with spaces for readability */
			for (int i = 0; i < MAX_COMMAND_LEN - 1 && i < read_len; i++) {
				if (e->full_command[i] == '\0')
					e->full_command[i] = ' ';
			}
			e->full_command[read_len] = '\0';
		}
	} else {
		/* No arguments, use comm */
		bpf_probe_read_kernel_str(&e->full_command, sizeof(e->full_command), e->comm);
	}

    /* Read process-group and cgroup identity at exec time. Both are in the
     * initial/kernel PID namespace, matching the event's pid/ppid. Failed
     * reads leave the zero from the memset above, which the emitter reports
     * as null rather than inventing a value. */
    struct pid *pgid_pointer = BPF_CORE_READ(task, signal, pids[PIDTYPE_PGID]);
    if (pgid_pointer)
        e->pgid = BPF_CORE_READ(pgid_pointer, numbers[0].nr);
    e->cgroup_id = bpf_get_current_cgroup_id();

    fill_exec_pid_namespace(e, task);
	/* successfully submit it to user-space for post-processing */
	bpf_ringbuf_submit(e, 0);
	return 0;
}

SEC("tp/sched/sched_process_exit")
int handle_exit(struct trace_event_raw_sched_process_template* ctx)
{
	struct task_struct *task;
	struct event *e;
	pid_t pid, tid;
	u64 id, ts, *start_ts, duration_ns = 0;

	/* get PID and TID of exiting thread/process */
	id = bpf_get_current_pid_tgid();
	pid = id >> 32;
	tid = (u32)id;
    bpf_map_delete_elem(&pending_syscalls, &tid);

	/* ignore thread exits */
	if (pid != tid)
		return 0;

	/* if we recorded start of the process, calculate lifetime duration */
	start_ts = bpf_map_lookup_elem(&exec_start, &pid);
	ts = bpf_ktime_get_ns();
	if (start_ts)
		duration_ns = ts - *start_ts;
	else if (min_duration_ns)
		return 0;
	bpf_map_delete_elem(&exec_start, &pid);

	/* if process didn't live long enough, return early */
	if (min_duration_ns && duration_ns < min_duration_ns)
		return 0;

	/* reserve sample from BPF ringbuf */
	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	/* fill out the sample with data */
	task = (struct task_struct *)bpf_get_current_task();

	e->type = EVENT_TYPE_PROCESS;
	e->exit_event = true;
	e->duration_ns = duration_ns;
	e->pid = pid;
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->timestamp_ns = ts;
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	e->exit_code = (BPF_CORE_READ(task, exit_code) >> 8) & 0xff;
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	/* send data to user-space for post-processing */
	bpf_ringbuf_submit(e, 0);
	return 0;
}

/* Syscall tracepoint for openat */
static __always_inline int trace_openat(struct trace_event_raw_sys_enter *ctx, int syscall_id)
{
	struct event *e;
	pid_t pid;
	struct task_struct *task;
	char filepath[MAX_FILENAME_LEN] = {};
	int dfd, flags;
	const char *filename;

	pid = bpf_get_current_pid_tgid() >> 32;

	/* Get syscall arguments */
	dfd = (int)ctx->args[0];
	filename = (const char *)ctx->args[1];
	flags = (int)ctx->args[2];

	/* Read filename from user space; a path-not-resident read is retried
	 * at syscall exit, after the kernel copied the path from user memory. */
	const char *retry_path = 0;
	if (read_user_path(filepath, sizeof(filepath), filename) < 0)
		retry_path = filename;

	/* Reserve sample from BPF ringbuf */
	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	/* Fill out the event */
	e->type = EVENT_TYPE_FILE_OPERATION;
	e->pid = pid;
	e->ppid = 0;
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	/* pid-reuse protection. These must be populated on EVERY event type:
	 * a reused ring-buffer slot otherwise leaks whatever the previous
	 * occupant wrote, and the consumer takes that value as the process's
	 * real start time — corrupting ProcessId identity downstream. */
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	/* Copy filepath and set file open details */
	__builtin_memcpy(e->file_op.filepath, filepath, sizeof(filepath));
	e->file_op.fd = -1; /* Will be set on return if needed */
	e->file_op.flags = flags;
	e->file_op.is_open = true;
	e->file_op.op = FILE_OP_OPEN;
	e->file_op.filepath2[0] = '\0';

	/* Submit to user-space; a path-not-resident read is retried at exit. */
	e->syscall_ret = (long long)(unsigned long long)retry_path;
	return stage_syscall(e);
}

/* read(2)/pread64(2)/write(2)/pwrite64(2).
 *
 * These carry no path: the descriptor is what identifies the file, and user space
 * resolves it from the `fd` field the open events already carry (ADR-0193/0194). That
 * avoids a kernel-side fd->path map, which cost 4 of 5 captures in ADR-0125.
 *
 * Only the byte count is recorded, not the buffer contents: content capture would need
 * a second probe at exit and would put file data in the ring buffer (ADR-0124).
 *
 * This is the highest-frequency hook in the program; `read` + `write` are ~29% of all
 * syscalls (ADR-0171), which is why the ring buffer is sized for it (ADR-0195). */
static __always_inline int trace_io(struct trace_event_raw_sys_enter *ctx, int syscall_id, int op)
{
	struct event *e;
	pid_t pid;
	struct task_struct *task;
	int fd;

	pid = bpf_get_current_pid_tgid() >> 32;
	fd = (int)ctx->args[0];

	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	e->type = EVENT_TYPE_FILE_OPERATION;
	e->pid = pid;
	e->ppid = 0;
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	/* pid-reuse protection, required on every event type (see trace_openat). */
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	/* No path: the descriptor is the identity. `syscall_ret` is filled at exit. */
	e->file_op.filepath[0] = '\0';
	e->file_op.filepath2[0] = '\0';
	e->file_op.fd = fd;
	e->file_op.flags = 0;
	e->file_op.is_open = false;
	e->file_op.op = op;

	return stage_syscall(e);
}

/* dup2(2)/dup3(2): `args[0]` is the source descriptor, `args[1]` the target.
 *
 * The target ends up referring to the same file, so user space aliases the mapping.
 * `dup` (no target) is not hooked: its descriptor number is only known at exit and the
 * extra probe is not worth the event for how rarely agents call it (ADR-0205). */
static __always_inline int trace_dup(struct trace_event_raw_sys_enter *ctx, int syscall_id)
{
	struct event *e;
	pid_t pid;
	struct task_struct *task;

	pid = bpf_get_current_pid_tgid() >> 32;

	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	e->type = EVENT_TYPE_FILE_OPERATION;
	e->pid = pid;
	e->ppid = 0;
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	e->file_op.filepath[0] = '\0';
	e->file_op.filepath2[0] = '\0';
	/* Source descriptor; the target travels in `flags` because the struct has no
	 * second descriptor field and adding one would change every event's size. */
	e->file_op.fd = (int)ctx->args[0];
	e->file_op.flags = (int)ctx->args[1];
	e->file_op.is_open = false;
	e->file_op.op = FILE_OP_DUP;

	return stage_syscall(e);
}

/* Syscall tracepoint for open */
static __always_inline int trace_open(struct trace_event_raw_sys_enter *ctx, int syscall_id)
{
	struct event *e;
	pid_t pid;
	struct task_struct *task;
	char filepath[MAX_FILENAME_LEN] = {};
	int flags;
	const char *filename;

	pid = bpf_get_current_pid_tgid() >> 32;

	/* Get syscall arguments */
	filename = (const char *)ctx->args[0];
	flags = (int)ctx->args[1];

	/* Read filename from user space */
	const char *retry_path = 0;
	if (read_user_path(filepath, sizeof(filepath), filename) < 0)
		retry_path = filename;

	/* Reserve sample from BPF ringbuf */
	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	/* Fill out the event */
	e->type = EVENT_TYPE_FILE_OPERATION;
	e->pid = pid;
	e->ppid = 0;
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	/* pid-reuse protection. These must be populated on EVERY event type:
	 * a reused ring-buffer slot otherwise leaks whatever the previous
	 * occupant wrote, and the consumer takes that value as the process's
	 * real start time — corrupting ProcessId identity downstream. */
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	/* Copy filepath and set file open details */
	__builtin_memcpy(e->file_op.filepath, filepath, sizeof(filepath));
	e->file_op.fd = -1;
	e->file_op.flags = flags;
	e->file_op.is_open = true;
	e->file_op.op = FILE_OP_OPEN;
	e->file_op.filepath2[0] = '\0';

	/* Submit to user-space; a path-not-resident read is retried at exit. */
	e->syscall_ret = (long long)(unsigned long long)retry_path;
	return stage_syscall(e);
}

/*
 * File mutations: unlinkat(2) and truncate(2).
 *
 * The action layer already routes FILE_DELETE / FILE_TRUNCATE and the
 * classifier maps them to FileDelete / FileWrite, but no producer existed, so
 * no run ever contained one of these actions (0 rows across 301 archived
 * databases). Both syscalls carry a user-space pathname; the event reuses the
 * FILE_OPERATION schema with an explicit `op`.
 */
static __always_inline int trace_mutation(const char *filename, int op, int syscall_id)
{
	struct event *e;
	pid_t pid = bpf_get_current_pid_tgid() >> 32;
	struct task_struct *task;
	char filepath[MAX_FILENAME_LEN] = {};

	if (read_user_path(filepath, sizeof(filepath), filename) < 0) {
		report_user_read_failed(syscall_id, filename);
		return 0;
	}

	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	e->type = EVENT_TYPE_FILE_OPERATION;
	e->pid = pid;
	e->ppid = 0;
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	/* pid-reuse protection: populate on EVERY event type. */
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	__builtin_memcpy(e->file_op.filepath, filepath, sizeof(filepath));
	e->file_op.fd = -1;
	e->file_op.flags = 0;
	e->file_op.is_open = true; /* not a close event */
	e->file_op.op = op;
	e->file_op.filepath2[0] = '\0';

	return stage_syscall(e);
}

static __always_inline int trace_unlinkat(struct trace_event_raw_sys_enter *ctx)
{
	/* unlinkat(int dirfd, const char *pathname, int flags). Reading a
	 * constant argument index inside the handler keeps the ctx pointer
	 * unmodified; the verifier rejects `ctx + variable_offset`. */
	return trace_mutation((const char *)ctx->args[1], FILE_OP_DELETE, (int)ctx->id);
}

static __always_inline int trace_unlink(struct trace_event_raw_sys_enter *ctx)
{
	/* unlink(const char *pathname). glibc's unlink(2) does NOT go through
	 * unlinkat: without this probe, deletes from `os.unlink`, `rm` on some
	 * libcs and every raw unlink syscall were invisible. */
	return trace_mutation((const char *)ctx->args[0], FILE_OP_DELETE, (int)ctx->id);
}

static __always_inline int trace_rmdir(struct trace_event_raw_sys_enter *ctx)
{
	/* rmdir(const char *pathname) — directory removal is a file mutation. */
	return trace_mutation((const char *)ctx->args[0], FILE_OP_DELETE, (int)ctx->id);
}

static __always_inline int trace_truncate(struct trace_event_raw_sys_enter *ctx)
{
	/* truncate(const char *path, off_t length) */
	return trace_mutation((const char *)ctx->args[0], FILE_OP_TRUNCATE, (int)ctx->id);
}

/*
 * rename(2) / renameat2(2): the source is the sensitive resource ("this file
 * moved"), the destination is where it went. The event carries both; the
 * action layer has no rename type yet, so it records the source as a write
 * to the destination's parent operation (see ADR 0007).
 */
static __always_inline int trace_rename_paths(const char *old_filename,
					      const char *new_filename,
					      int syscall_id)
{
	struct event *e;
	pid_t pid = bpf_get_current_pid_tgid() >> 32;
	struct task_struct *task;
	char oldpath[MAX_FILENAME_LEN] = {};
	char newpath[MAX_FILENAME_LEN] = {};

	if (read_user_path(oldpath, sizeof(oldpath), old_filename) < 0) {
		report_user_read_failed(syscall_id, old_filename);
		return 0;
	}
	if (read_user_path(newpath, sizeof(newpath), new_filename) < 0) {
		report_user_read_failed(syscall_id, new_filename);
		return 0;
	}

	e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
	if (!e) {
		inc_dropped(DROP_RINGBUF_FULL);
		return 0;
	}

	__builtin_memset(e, 0, sizeof(*e));

	e->type = EVENT_TYPE_FILE_OPERATION;
	e->pid = pid;
	e->ppid = 0;
	e->exit_code = 0;
	e->duration_ns = 0;
	e->timestamp_ns = bpf_ktime_get_ns();
	e->exit_event = false;
	task = (struct task_struct *)bpf_get_current_task();
	e->ppid = BPF_CORE_READ(task, real_parent, tgid);
	e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
	e->parent_start_time_ns = BPF_CORE_READ(task, real_parent, group_leader, start_time);
	bpf_get_current_comm(&e->comm, sizeof(e->comm));

	__builtin_memcpy(e->file_op.filepath, oldpath, sizeof(oldpath));
	__builtin_memcpy(e->file_op.filepath2, newpath, sizeof(newpath));
	e->file_op.fd = -1;
	e->file_op.flags = 0;
	e->file_op.is_open = true;
	e->file_op.op = FILE_OP_RENAME;

	return stage_syscall(e);
}

static __always_inline int trace_renameat2(struct trace_event_raw_sys_enter *ctx)
{
	/* renameat2(int olddirfd, const char *oldname,
	 *           int newdirfd, const char *newname, unsigned int flags) */
	return trace_rename_paths((const char *)ctx->args[1], (const char *)ctx->args[3], (int)ctx->id);
}

static __always_inline int trace_renameat(struct trace_event_raw_sys_enter *ctx)
{
	/* renameat(int olddirfd, const char *oldname,
	 *          int newdirfd, const char *newname) — the non-2 variant is
	 * still used by some libcs and direct syscallers. */
	return trace_rename_paths((const char *)ctx->args[1], (const char *)ctx->args[3], (int)ctx->id);
}

static __always_inline int trace_rename(struct trace_event_raw_sys_enter *ctx)
{
	/* rename(const char *oldname, const char *newname) */
	return trace_rename_paths((const char *)ctx->args[0], (const char *)ctx->args[1], (int)ctx->id);
}

/* Resolve the peer for a connected socket from struct sock. Only used when
 * the syscall carried no sockaddr (send/sendmsg/connected sendto). A zero
 * dport means the socket was never connected, so no peer is claimed. */
static __always_inline void meta_peer_from_sk(struct send_meta *m,
                                              struct sock *sk, __u16 family)
{
    __be16 dport = BPF_CORE_READ(sk, __sk_common.skc_dport);

    if (dport == 0)
        return;
    if (family == MTL_AF_INET) {
        __be32 daddr = BPF_CORE_READ(sk, __sk_common.skc_daddr);

        m->port = bpf_ntohs(dport);
        m->addr = daddr;
        m->supported = 1;
        m->peer_source = NET_PEER_SOCKET;
    } else if (family == MTL_AF_INET6) {
        struct in6_addr daddr6 = {};

        BPF_CORE_READ_INTO(&daddr6, sk, __sk_common.skc_v6_daddr);
        m->port = bpf_ntohs(dport);
        __builtin_memcpy(m->addr6, &daddr6, sizeof(daddr6));
        m->supported = 1;
        m->peer_source = NET_PEER_SOCKET;
    }
}

/* Explicit destination from msg_name (unconnected UDP sendmsg, explicit
 * sendto). The user pointer may be NULL for connected sockets. */
static __always_inline void meta_peer_from_sockaddr(struct send_meta *m,
                                                    const void *addr,
                                                    int addrlen, __u16 family)
{
    unsigned short name_family = 0;

    if (!addr || addrlen < 2)
        return;
    if (bpf_probe_read_user(&name_family, sizeof(name_family), addr) < 0)
        return;
    if (name_family != family)
        return;
    if (family == MTL_AF_INET && addrlen >= 16) {
        unsigned short port_be = 0;
        unsigned int addr_v4 = 0;

        if (bpf_probe_read_user(&port_be, sizeof(port_be),
                                (const char *)addr + 2) == 0 &&
            bpf_probe_read_user(&addr_v4, sizeof(addr_v4),
                                (const char *)addr + 4) == 0) {
            m->port = bpf_ntohs(port_be);
            m->addr = addr_v4;
            m->supported = 1;
            m->peer_source = NET_PEER_SOCKADDR;
        }
    } else if (family == MTL_AF_INET6 && addrlen >= 24) {
        unsigned short port_be = 0;

        if (bpf_probe_read_user(&port_be, sizeof(port_be),
                                (const char *)addr + 2) == 0 &&
            bpf_probe_read_user(m->addr6, sizeof(m->addr6),
                                (const char *)addr + 8) == 0) {
            m->port = bpf_ntohs(port_be);
            m->supported = 1;
            m->peer_source = NET_PEER_SOCKADDR;
        }
    }
}

/* Resolve the AF_UNIX channel identity (ADR-0046).
 *
 * `sun_path` differs between client and server and is empty for abstract
 * sockets, so it cannot identify a channel. The socket inode is system-wide
 * unique and shared by both endpoints — `/proc/net/unix` keys on it too — so it
 * is the identity. Returns 0 when any hop is unreadable; userspace then records
 * the channel as identity-degraded rather than inventing a key.
 *
 * CO-RE field paths verified against this kernel's BTF:
 * struct sock::sk_socket, struct socket::file, struct file::f_inode,
 * struct inode::i_ino.
 */
static __always_inline __u64 unix_socket_inode(struct sock *sk)
{
    struct socket *sock;
    struct file *file;
    struct inode *inode;

    if (!sk)
        return 0;
    sock = BPF_CORE_READ(sk, sk_socket);
    if (!sock)
        return 0;
    file = BPF_CORE_READ(sock, file);
    if (!file)
        return 0;
    inode = BPF_CORE_READ(file, f_inode);
    if (!inode)
        return 0;
    return (__u64)BPF_CORE_READ(inode, i_ino);
}

/* kprobe on the common kernel entry point of send/sendto/sendmsg. It supplies
 * the socket family and peer that the syscall arguments do not carry. */
SEC("kprobe")
int BPF_KPROBE(probe_sock_sendmsg, struct socket *sock, struct msghdr *msg)
{
    __u32 tid = (__u32)bpf_get_current_pid_tgid();
    struct sock *sk;
    struct send_meta meta = {};

    send_meta_probe_calls++;
    if (!send_meta_ready)
        return 0;
    if (!sock)
        return 0;
    sk = BPF_CORE_READ(sock, sk);
    if (!sk)
        return 0;

    meta.family = (__u16)BPF_CORE_READ(sk, __sk_common.skc_family);
    meta.peer_source = NET_PEER_NONE;
    if (meta.family == MTL_AF_UNIX)
        meta.unix_inode = unix_socket_inode(sk);
    if (msg) {
        void *name = BPF_CORE_READ(msg, msg_name);
        int namelen = BPF_CORE_READ(msg, msg_namelen);

        meta_peer_from_sockaddr(&meta, name, namelen, meta.family);
    }
    if (!meta.supported)
        meta_peer_from_sk(&meta, sk, meta.family);

    if (bpf_map_update_elem(&send_meta_map, &tid, &meta, BPF_ANY) == 0)
        send_meta_probe_updates++;
    return 0;
}

/* kprobe on the common READ path: recv/recvfrom/recvmsg on a connected socket.
 * Resolves the peer (family/addr/port) from the socket, mirroring
 * probe_sock_sendmsg. On sys_exit the staged recv buffer is emitted as a
 * loopback payload only when this metadata says the peer is on the loopback
 * interface (ADR-0039). The msghdr argument exists for recvmsg; the peer is
 * read from the socket itself, so a connected socket never needs msg_name. */
SEC("kprobe")
int BPF_KPROBE(probe_sock_recvmsg, struct socket *sock, struct msghdr *msg)
{
    __u32 tid = (__u32)bpf_get_current_pid_tgid();
    struct sock *sk;
    struct send_meta meta = {};

    recv_meta_probe_calls++;
    if (!recv_meta_ready)
        return 0;
    if (!sock)
        return 0;
    sk = BPF_CORE_READ(sock, sk);
    if (!sk)
        return 0;

    meta.family = (__u16)BPF_CORE_READ(sk, __sk_common.skc_family);
    meta.peer_source = NET_PEER_NONE;
    if (meta.family == MTL_AF_UNIX)
        meta.unix_inode = unix_socket_inode(sk);
    /* recvmsg may carry no msg_name; the connected socket peer is sufficient
     * for loopback classification. Fall back to the socket only. */
    meta_peer_from_sk(&meta, sk, meta.family);

    if (bpf_map_update_elem(&recv_meta_map, &tid, &meta, BPF_ANY) == 0)
        recv_meta_probe_updates++;
    return 0;
}

/* Common NETWORK_OPERATION event allocation for connect and send-family. */
static __always_inline struct event *network_event_begin(__u8 op)
{
    struct event *e;
    pid_t pid = bpf_get_current_pid_tgid() >> 32;
    struct task_struct *task;

    e = bpf_ringbuf_reserve(&rb, sizeof(*e), 0);
    if (!e) {
        inc_dropped(DROP_RINGBUF_FULL);
        return NULL;
    }

    __builtin_memset(e, 0, sizeof(*e));
    e->type = EVENT_TYPE_NETWORK_OPERATION;
    e->pid = pid;
    e->ppid = 0;
    e->exit_code = 0;
    e->duration_ns = 0;
    e->timestamp_ns = bpf_ktime_get_ns();
    e->exit_event = false;
    task = (struct task_struct *)bpf_get_current_task();
    e->ppid = BPF_CORE_READ(task, real_parent, tgid);
    e->start_time_ns = BPF_CORE_READ(task, group_leader, start_time);
    e->parent_start_time_ns = BPF_CORE_READ(task, real_parent,
                                            group_leader, start_time);
    bpf_get_current_comm(&e->comm, sizeof(e->comm));
    e->net_op.op = op;
    e->net_op.sockfd = -1;
    return e;
}

/*
 * write(2)/writev(2) on a connected socket.
 *
 * send/sendto/sendmsg do not go through write_iter, so this hook cannot
 * duplicate the send-family events above. It closes the egress gap for
 * runtimes that write to a socket descriptor directly: libuv/Node streams and
 * OpenSSL's BIO_s_socket (plaintext userspace TLS clients). AF_UNIX and file
 * writes never reach sock_write_iter with an INET socket, so the egress noise
 * boundary is unchanged.
 */
SEC("kprobe")
int BPF_KPROBE(probe_sock_write_iter, struct kiocb *iocb,
               struct iov_iter *from)
{
    struct file *file;
    struct socket *sock;
    struct sock *sk;
    struct send_meta meta = {};
    struct event *e;
    pid_t pid = bpf_get_current_pid_tgid() >> 32;
    __u64 count = 0;

    if (!socket_write_ready || !pid || !iocb)
        return 0;
    file = BPF_CORE_READ(iocb, ki_filp);
    if (!file)
        return 0;
    /* sock_write_iter is only installed on socket file_operations, so
     * private_data is the struct socket. */
    sock = BPF_CORE_READ(file, private_data);
    if (!sock)
        return 0;
    sk = BPF_CORE_READ(sock, sk);
    if (!sk)
        return 0;
    meta.family = (__u16)BPF_CORE_READ(sk, __sk_common.skc_family);
    if (meta.family != MTL_AF_INET && meta.family != MTL_AF_INET6)
        return 0;
    meta.peer_source = NET_PEER_NONE;
    meta_peer_from_sk(&meta, sk, meta.family);
    if (from)
        count = BPF_CORE_READ(from, count);

    e = network_event_begin(NET_OP_SOCKET_WRITE);
    if (!e)
        return 0;
    e->net_op.family = meta.family;
    e->net_op.supported = meta.supported;
    e->net_op.addr = meta.addr;
    e->net_op.port = meta.port;
    e->net_op.peer_source = meta.peer_source;
    __builtin_memcpy(e->net_op.addr6, meta.addr6, sizeof(e->net_op.addr6));
    e->net_op.len = count > 0xffffffffULL ? 0xffffffffU : (__u32)count;
    /* The hook runs before the transfer, so no syscall return is known.
     * Emitting outcome=unknown is honest; the consumer still gets pid/peer. */
    e->syscall_completed = false;
    bpf_ringbuf_submit(e, 0);
    return 0;
}


/*
 * Network egress.
 *
 * connect(2)/sendto(2) are the two syscalls through which a process reaches a
 * remote peer with an explicit address. The tracepoint arguments are user
 * pointers, so every read goes through bpf_probe_read_user.
 *
 * Only AF_INET and AF_INET6 are reported. AF_UNIX and the rest are local IPC,
 * not egress. AF_INET6 has no decoder yet: the event says AF_INET6 and marks
 * `unsupported_family` — it never invents an address.
 *
 * Noise: connect is per-connection and sendto is per-datagram (DNS, QUIC).
 * The userspace side applies the same PID tracking as file operations; the
 * measured volume budget is in docs/evaluation/network-noise-budget.json.
 */
static __always_inline int trace_network(const void *addr, __u32 addrlen, __u8 op, int syscall_id)
{
	struct event *e;
	unsigned short family = 0;
	struct net_op_data net = {};
	__u32 tid = (__u32)bpf_get_current_pid_tgid();

	/* A stale cache entry from this TID's previous send-family call must not
	 * be attributed to this one if the current kprobe does not fire. */
	bpf_map_delete_elem(&send_meta_map, &tid);

	if (!addr || addrlen < 2)
		return 0;

	/* sockaddr.sa_family is the first 16 bits. A failed read loses the
	 * connect/send destination; count it instead of returning silently. */
	if (bpf_probe_read_user(&family, sizeof(family), addr) < 0) {
		report_user_read_failed(syscall_id, addr);
		return 0;
	}
	if (family != MTL_AF_INET && family != MTL_AF_INET6)
		return 0;

	/* The kernel ignores or rejects addresses shorter than the family's
	 * sockaddr: `sendto(..., addr, 0)` uses the connected peer and never
	 * reads the address, and a too-short buffer fails with EINVAL. Reading
	 * offset 2/4 from those bytes would report a destination the caller
	 * never provided. Drop them instead. */
	if (family == MTL_AF_INET && addrlen < 16)
		return 0;
	if (family == MTL_AF_INET6 && addrlen < 24)
		return 0;

	net.family = family;
	net.op = op;
	net.sockfd = -1;

	if (family == MTL_AF_INET) {
		/* struct sockaddr_in: sin_family @0, sin_port @2, sin_addr @4. */
		unsigned short port_be = 0;
		unsigned int addr_v4 = 0;

		if (bpf_probe_read_user(&port_be, sizeof(port_be),
					(const char *)addr + 2) == 0 &&
		    bpf_probe_read_user(&addr_v4, sizeof(addr_v4),
					(const char *)addr + 4) == 0) {
			net.port = bpf_ntohs(port_be);
			net.addr = addr_v4; /* network byte order, as read */
			net.supported = 1;
		}
	} else if (family == MTL_AF_INET6) {
		/* struct sockaddr_in6: sin6_family @0, sin6_port @2,
		 * sin6_flowinfo @4, sin6_addr @8 (16 bytes), scope @24. */
		unsigned short port_be = 0;

		if (bpf_probe_read_user(&port_be, sizeof(port_be),
					(const char *)addr + 2) == 0 &&
		    bpf_probe_read_user(net.addr6, sizeof(net.addr6),
					(const char *)addr + 8) == 0) {
			net.port = bpf_ntohs(port_be);
			net.supported = 1;
		}
	}

	e = network_event_begin(op);
	if (!e)
		return 0;
	e->net_op = net;

	return stage_syscall(e);
}

static __always_inline int trace_connect(struct trace_event_raw_sys_enter *ctx)
{
	/* connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen) */
	return trace_network((const void *)ctx->args[1], (__u32)ctx->args[2],
			     NET_OP_CONNECT, (int)ctx->id);
}

/* Sum iovec lengths for sendmsg(2) from the userspace msghdr (bounded to 8
 * iovecs; a larger vectored write is clamped, never guessed). */
static __always_inline __u32 sendmsg_total_len(const void *umsg)
{
    void *iov = NULL;
    unsigned long iovlen = 0;
    __u32 total = 0;
    int i;

    if (!umsg)
        return 0;
    if (bpf_probe_read_user(&iov, sizeof(iov),
                            (const char *)umsg + 16) != 0)
        return 0;
    if (bpf_probe_read_user(&iovlen, sizeof(iovlen),
                            (const char *)umsg + 24) != 0)
        return 0;
    if (!iov)
        return 0;

#pragma unroll
    for (i = 0; i < 8; i++) {
        __u64 len = 0;

        if ((unsigned long)i >= iovlen)
            break;
        if (bpf_probe_read_user(&len, sizeof(len),
                                (const char *)iov + i * 16 + 8) != 0)
            break;
        if (len > 0x7fffffffULL)
            len = 0x7fffffffULL;
        if (total > 0x7fffffffU - (__u32)len)
            total = 0x7fffffffU;
        else
            total += (__u32)len;
    }
    return total;
}

/* Stage a send-family event whose family/peer is only known after the kernel
 * socket layer runs (send(2), sendmsg(2), sendto(NULL)). The exit hook fills
 * the peer from send_meta_map or drops the event (AF_UNIX / no metadata). */
static __always_inline int stage_socket_send(__u8 op, int sockfd, __u32 len,
                                      const void *buf)
{
    __u32 tid = (__u32)bpf_get_current_pid_tgid();
    struct event *e;

    if (!send_meta_ready)
        return 0;
    bpf_map_delete_elem(&send_meta_map, &tid);
    e = network_event_begin(op);
    if (!e)
        return 0;
    e->net_op.op = op;
    e->net_op.sockfd = sockfd;
    e->net_op.len = len;
    /* Loopback payload capture (ADR-0035): remember the userspace buffer only
     * when the destination is a loopback peer; the peer is resolved at
     * sys_exit from the socket, so the pointer is staged and consumed there.
     * A NULL buf (some sendmsg paths) is a skipped capture, counted at exit. */
    e->net_op.payload_ptr = (unsigned long long)(unsigned long)buf;
    return stage_syscall(e);
}

/* Stage a recv-family syscall for loopback payload capture (ADR-0039).
 *
 * Unlike send, the userspace buffer is *empty* at enter and is filled by the
 * syscall; the emitted bytes are therefore read at sys_exit when the data is
 * resident. We stage the buffer pointer and the maximum length so exit can
 * copy the received bytes [0, ret) into the payload event. The recv metadata
 * (peer/loopback) comes from the probe_sock_recvmsg kprobe, mirrored from the
 * send path. */
static __always_inline int stage_socket_recv(int sockfd, __u32 len,
                                             const void *buf)
{
    __u32 tid = (__u32)bpf_get_current_pid_tgid();
    struct event *e;

    if (!recv_meta_ready)
        return 0;
    bpf_map_delete_elem(&recv_meta_map, &tid);
    e = network_event_begin(NET_OP_RECV);
    if (!e)
        return 0;
    e->net_op.op = NET_OP_RECV;
    e->net_op.sockfd = sockfd;
    e->net_op.len = len;
    /* The buffer pointer is staged unconditionally; the peer is resolved at
     * sys_exit and only a loopback peer emits a payload (mirror of send). */
    e->net_op.payload_ptr = (unsigned long long)(unsigned long)buf;
    return stage_syscall(e);
}

static __always_inline int trace_recvfrom(struct trace_event_raw_sys_enter *ctx)
{
    /* recvfrom(int sockfd, void *buf, size_t len, int flags,
     *          struct sockaddr *src_addr, socklen_t *addrlen)
     * The src_addr belongs to the caller's buffer; the connected socket peer
     * is resolved from the socket at exit, so buf/len are all we stage. */
    return stage_socket_recv((int)ctx->args[0], (__u32)ctx->args[2],
                             (const void *)ctx->args[1]);
}

static __always_inline int trace_recv(struct trace_event_raw_sys_enter *ctx)
{
    /* recv(int sockfd, void *buf, size_t len, int flags) */
    return stage_socket_recv((int)ctx->args[0], (__u32)ctx->args[2],
                             (const void *)ctx->args[1]);
}

/* Forward declaration: defined after the recv family (sendmsg_first_iov sits
 * below trace_recvmsg). recvmsg uses the same userspace-msghdr helpers. */
static __always_inline const void *sendmsg_first_iov(const void *umsg);

static __always_inline int trace_recvmsg(struct trace_event_raw_sys_enter *ctx)
{
    /* recvmsg(int sockfd, struct msghdr *msg, int flags).
     * Use the first iovec base and aggregate length of the *userspace* msghdr
     * (glibc layout, same offsets as sendmsg_first_iov/sendmsg_total_len). */
    return stage_socket_recv((int)ctx->args[0],
                             sendmsg_total_len((const void *)ctx->args[1]),
                             sendmsg_first_iov((const void *)ctx->args[1]));
}

static __always_inline int trace_sendto(struct trace_event_raw_sys_enter *ctx)
{
	/* sendto(int sockfd, const void *buf, size_t len, int flags,
	 *        const struct sockaddr *dest_addr, socklen_t addrlen)
	 *
	 * glibc implements send(2) on a connected socket as sendto(..., NULL, 0),
	 * so a NULL dest_addr is not "nothing to capture": it is the most common
	 * connected-socket send path (Python/Node/etc.). Resolve its peer from
	 * the socket at exit instead of returning early. */
	const void *addr = (const void *)ctx->args[4];
	__u32 addrlen = (__u32)ctx->args[5];

	if (addr && addrlen >= 2)
		return trace_network(addr, addrlen, NET_OP_SENDTO, (int)ctx->id);
	return stage_socket_send(NET_OP_SENDTO, (int)ctx->args[0],
				 (__u32)ctx->args[2], (const void *)ctx->args[1]);
}

static __always_inline int trace_send(struct trace_event_raw_sys_enter *ctx)
{
	/* send(int sockfd, const void *buf, size_t len, int flags) */
	return stage_socket_send(NET_OP_SEND, (int)ctx->args[0],
				 (__u32)ctx->args[2], (const void *)ctx->args[1]);
}

/* Return the first iovec base of a *userspace* struct msghdr, or NULL.
 * sendmsg(2) receives the glibc layout (msg_iov at offset 16, iov_base at
 * iov[0]), not the kernel vmlinux msghdr — reading the kernel layout here
 * would mis-read the user pointer. The offsets match sendmsg_total_len below.
 * Only the first iovec is read: httpx sends one contiguous HTTP payload, so
 * the first iov carries the request; a missing or unreadable iov skips the
 * payload capture (counted at exit), never fabricates one. */
__always_inline const void *sendmsg_first_iov(const void *umsg)
{
    void *iov = NULL;

    if (!umsg)
        return NULL;
    if (bpf_probe_read_user(&iov, sizeof(iov),
                            (const char *)umsg + 16) != 0)
        return NULL;
    if (!iov)
        return NULL;
    {
        void *base = NULL;

        if (bpf_probe_read_user(&base, sizeof(base), iov) != 0)
            return NULL;
        return base;
    }
}

static __always_inline int trace_sendmsg(struct trace_event_raw_sys_enter *ctx)
{
	/* sendmsg(int sockfd, const struct msghdr *msg, int flags) */
	return stage_socket_send(NET_OP_SENDMSG, (int)ctx->args[0],
				 sendmsg_total_len((const void *)ctx->args[1]),
				 sendmsg_first_iov((const void *)ctx->args[1]));
}

/* One architecture-provided syscall-number dispatch keeps entry/exit on the
 * same raw tracepoint ABI (specific syscall tracepoints may add fields). */
SEC("tp/raw_syscalls/sys_enter")
int enter_syscall(struct trace_event_raw_sys_enter *ctx)
{
    /* Capture the syscall id before anything else touches `ctx`.
     *
     * The verifier rejects "dereference of modified ctx ptr" when a later
     * `ctx->id` load is lowered to `r = r6 + 8`. Inserting any code above the
     * switch can trigger that lowering, so a hot tracepoint that reads `ctx`
     * after doing other work fails to load with -EACCES and no useful message.
     * That is exactly how ADR-0172's syscall census broke the loader, and why
     * it took a verifier log to find (ADR-0191). Reading the id first keeps the
     * pointer pristine and makes the program extensible. */
    int syscall_id = (int)ctx->id;
    switch (syscall_id) {
#ifdef __NR_close
    case __NR_close: return trace_io(ctx, syscall_id, FILE_OP_CLOSE);
#endif
#ifdef __NR_dup2
    case __NR_dup2: return trace_dup(ctx, syscall_id);
#endif
#ifdef __NR_dup3
    case __NR_dup3: return trace_dup(ctx, syscall_id);
#endif
#ifdef __NR_read
    case __NR_read: return trace_io(ctx, syscall_id, FILE_OP_READ);
#endif
#ifdef __NR_pread64
    case __NR_pread64: return trace_io(ctx, syscall_id, FILE_OP_READ);
#endif
#ifdef __NR_write
    case __NR_write: return trace_io(ctx, syscall_id, FILE_OP_WRITE);
#endif
#ifdef __NR_pwrite64
    case __NR_pwrite64: return trace_io(ctx, syscall_id, FILE_OP_WRITE);
#endif
#ifdef __NR_openat
    case __NR_openat: return trace_openat(ctx, syscall_id);
#endif
#ifdef __NR_open
    case __NR_open: return trace_open(ctx, (int)ctx->id);
#endif
#ifdef __NR_unlinkat
    case __NR_unlinkat: return trace_unlinkat(ctx);
#endif
#ifdef __NR_unlink
    case __NR_unlink: return trace_unlink(ctx);
#endif
#ifdef __NR_rmdir
    case __NR_rmdir: return trace_rmdir(ctx);
#endif
#ifdef __NR_truncate
    case __NR_truncate: return trace_truncate(ctx);
#endif
#ifdef __NR_renameat2
    case __NR_renameat2: return trace_renameat2(ctx);
#endif
#ifdef __NR_renameat
    case __NR_renameat: return trace_renameat(ctx);
#endif
#ifdef __NR_rename
    case __NR_rename: return trace_rename(ctx);
#endif
#ifdef __NR_connect
    case __NR_connect: return trace_connect(ctx);
#endif
#ifdef __NR_sendto
    case __NR_sendto: return trace_sendto(ctx);
#endif
#ifdef __NR_send
    case __NR_send: return trace_send(ctx);
#endif
#ifdef __NR_sendmsg
    case __NR_sendmsg: return trace_sendmsg(ctx);
#endif
#ifdef __NR_recvfrom
    case __NR_recvfrom: return trace_recvfrom(ctx);
#endif
#ifdef __NR_recv
    case __NR_recv: return trace_recv(ctx);
#endif
#ifdef __NR_recvmsg
    case __NR_recvmsg: return trace_recvmsg(ctx);
#endif
    default: return 0;
    }
}
