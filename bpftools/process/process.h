/* SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause) */
/* Copyright (c) 2020 Facebook */
/* Single source of truth for `struct event`: do not reintroduce a copy under
 * include/ — two copies silently diverge (this file and include/process.h
 * differed only by the field added for delete/truncate). */
#ifndef __PROCESS_H
#define __PROCESS_H

#include <stdbool.h>

#define TASK_COMM_LEN 16
#define MAX_FILENAME_LEN 127
#define MAX_COMMAND_FILTERS 10
#define MAX_TRACKED_PIDS 1024
#define MAX_COMMAND_LEN 256

enum filter_mode {
	FILTER_MODE_ALL = 0,      /* Trace all processes and all read/write operations */
	FILTER_MODE_PROC = 1,     /* Trace all processes but only read/write for tracked PIDs */
	FILTER_MODE_FILTER = 2,   /* Only trace processes matching filters and their read/write */
};

/* Loss reasons recorded in the dropped_events array map. Shared with the
 * userspace reader, which looks up every key and emits the split. */
enum drop_reason {
	DROP_RINGBUF_FULL = 0,       /* bpf_ringbuf_reserve returned NULL */
	DROP_PENDING_TABLE_FULL = 1, /* pending_syscalls update failed */
	DROP_USER_READ_FAILED = 2,   /* user pointer could not be read */
	/* A successful send-family syscall whose socket metadata (family/peer)
	 * was not available at sys_exit. Never silently report it as an event. */
	DROP_SEND_META_MISSING = 3,
	/* Loopback payload capture (ADR-0035): the send carried no payload
	 * pointer, or the user buffer could not be read at sys_exit.
	 * The metadata event still emits; the payload is dropped with a count. */
	DROP_PAYLOAD_READ_FAILED = 4,
	/* A successful recv-family syscall whose socket metadata was not
	 * available at sys_exit (ADR-0039 mirror of DROP_SEND_META_MISSING).
	 * Never silently report it as an event. */
	DROP_RECV_META_MISSING = 5,
	/* A send whose socket family this build does not model (ADR-0046).
	 * Previously discarded with no counter at all, which made an unmodelled
	 * transport indistinguishable from "no traffic". */
	DROP_UNMODELLED_FAMILY = 6,
	DROP_REASON_MAX = 7,
};

enum event_type {
	EVENT_TYPE_PROCESS = 0,
	EVENT_TYPE_BASH_READLINE = 1,
	EVENT_TYPE_FILE_OPERATION = 2,
	EVENT_TYPE_NETWORK_OPERATION = 3,
	/* A notice carrying the process context of a measured loss. It is not
	 * an action event and userspace only aggregates it. */
	EVENT_TYPE_CAPTURE_LOSS = 4,
	EVENT_TYPE_PROCESS_SNAPSHOT = 5,
	/* Loopback plaintext HTTP payload (ADR-0035). A standalone event so the
	 * 680-byte struct event never carries a payload buffer: adding one to
	 * the union would expand every event and overflow the 32 MiB ring buffer
	 * (see process.bpf.c ringbuf sizing note). These events are sparse
	 * (loopback traffic only) and carry the full HTTP plaintext. */
	EVENT_TYPE_NETWORK_PAYLOAD = 6,
};

/* What a NETWORK_OPERATION event describes. */
enum net_op_kind {
	NET_OP_CONNECT = 0,
	NET_OP_SENDTO = 1,
	NET_OP_SEND = 2,    /* send(2) on a connected socket */
	NET_OP_SENDMSG = 3, /* sendmsg(2); peer resolved from msg_name or socket */
	/* write(2)/writev(2) on a connected socket. libuv/Node and OpenSSL's
	 * socket BIO use this path, so send-family coverage alone misses them. */
	NET_OP_SOCKET_WRITE = 4,
	/* recv(2)/recvfrom(2)/recvmsg(2) on a connected socket (ADR-0039).
	 * The peer is resolved from the socket; the userspace buffer is staged
	 * at enter and emitted at exit when the peer is loopback. */
	NET_OP_RECV = 5,
};

/* Where a NETWORK_SEND peer came from. 0 means no peer was recoverable and the
 * JSON says so (`unsupported_family`) instead of fabricating host:port. */
enum net_peer_source {
	NET_PEER_NONE = 0,
	NET_PEER_SOCKADDR = 1, /* explicit dest_addr / msg_name from userspace */
	NET_PEER_SOCKET = 2,   /* connected-socket 4-tuple read from struct sock */
};

/* Address families this probe reports. Both AF_INET and AF_INET6 are decoded;
 * `supported = 0` means the address could not be read (short addrlen or a
 * failed user copy), and the JSON marks `unsupported_family` rather than
 * inventing an address. Other families (AF_UNIX et al.) are local IPC and are
 * dropped in the BPF program before the ring buffer. */
#define MTL_AF_INET 2
#define MTL_AF_INET6 10
/* AF_UNIX: local IPC (MCP stdio bridge, local model gateways). Modeled as a
 * channel kind since ADR-0046 instead of being filtered out. */
#define MTL_AF_UNIX 1

struct net_op_data {
	unsigned short family;  /* AF_INET / AF_INET6 (host byte order) */
	unsigned char op;       /* enum net_op_kind */
	unsigned char supported; /* 1 = addr/port parsed (AF_INET and AF_INET6) */
	unsigned int addr;      /* IPv4 address, network byte order as read */
	unsigned short port;    /* port, host byte order (bpf_ntohs applied) */
	unsigned char addr6[16]; /* IPv6 address, network byte order as read */
	/* send(2)/sendmsg(2) carry no sockaddr argument on a connected socket.
	 * The fd and requested byte count come from the syscall; the peer comes
	 * from the socket itself (kernel side) when it can be determined. */
	int sockfd;              /* -1 when the syscall did not carry an fd */
	unsigned int len;        /* requested payload bytes (0 when unknown) */
	unsigned char peer_source; /* enum net_peer_source */
	/* Userspace payload pointer for a send-family syscall whose socket is a
	 * loopback AF_INET peer (ADR-0035). Captured at sys_enter from the
	 * syscall args, read at sys_exit after the send completed. The entry
	 * stays inside the 680-byte struct event budget — union members share
	 * MAX_FILENAME_LEN bytes, and this pointer is 4 bytes on x86-64. */
	unsigned long long payload_ptr; /* nonzero when a loopback send is pending */
	/* AF_UNIX socket identity (ADR-0046).
	 *
	 * A Unix-socket channel is identified by the *socket inode*, which is
	 * system-wide unique and shared by both endpoints. `sun_path` differs
	 * between client and server (and is empty for abstract sockets), so the
	 * path is descriptive only; the inode is the identity. Zero means the
	 * inode could not be read — userspace then records the channel as
	 * identity-degraded instead of inventing a key. */
	unsigned long long unix_inode;
	/* 1 when the peer is AF_UNIX (SOCK_STREAM or SOCK_DGRAM). */
	unsigned char unix_family;
};

/* What a FILE_OPERATION event describes.
 *
 * `is_open` only distinguished open from close. Deleting or truncating a file
 * is neither; printing those as FILE_OPEN makes the action layer record the
 * wrong operation (and loses the destructive signal entirely). */
enum file_op_kind {
	FILE_OP_OPEN = 0,
	FILE_OP_DELETE = 1,
	FILE_OP_TRUNCATE = 2,
	FILE_OP_RENAME = 3,
	/* Content-level I/O (ADR-0195). The event carries the descriptor and the byte
	 * count; the path is resolved in user space from the open events. */
	FILE_OP_READ = 4,
	FILE_OP_WRITE = 5,
	FILE_OP_CLOSE = 6,
	/* `dup2`/`dup3` copy a descriptor onto a target number. The target inherits the
	 * source's path, so user space can alias the mapping instead of leaving the new
	 * number unattributed (ADR-0205). */
	FILE_OP_DUP = 7,
};

/* PID namespace mapping reported on EXEC. The BPF side reads the inode from
 * the task's pid_ns_for_children and only sets error=0 when that inode matches
 * the active namespace and its nsfs device matches the loader observation. */
/* Local acquisition unavailable, distinct from the helper's -EINVAL/-ENOENT. */
enum pid_namespace_error {
    PID_NAMESPACE_UNAVAILABLE = -61, /* -ENODATA */
};

struct pid_namespace_context {
	unsigned long long device;
	unsigned long long inode;
	unsigned int tgid;
	int error;
};

struct event {
	enum event_type type;
	int pid;
	int ppid;
	unsigned exit_code;
	unsigned long long duration_ns;
	unsigned long long timestamp_ns;
	unsigned long long start_time_ns;       /* process start time (for pid reuse prevention) */
	unsigned long long parent_start_time_ns; /* parent process start time */
	long long syscall_ret;
	bool syscall_completed;
	int pgid;                                /* process group ID (unifies subprocesses) */
	char comm[TASK_COMM_LEN];
	char full_command[MAX_COMMAND_LEN];     /* full command line with args */

	/* Enrichment fields (kernel-side causal context) */
	unsigned long long cgroup_id;            /* cgroup v2 ID (team/container boundary) */
	unsigned int uid;                        /* user ID */
	unsigned int gid;                        /* group ID */
	unsigned long long seq_number;           /* per-process syscall sequence counter */
	unsigned int parent_uid;                 /* parent user ID (causal attribution) */
	unsigned long long parent_cgroup_id;     /* parent cgroup ID (team boundary) */

	union {
		char filename[MAX_FILENAME_LEN];     /* for process events */
		char command[MAX_COMMAND_LEN];       /* for bash readline events */
		struct {                             /* for file operation events */
			char filepath[MAX_FILENAME_LEN];
			/* Destination path for FILE_OP_RENAME; empty otherwise. */
			char filepath2[MAX_FILENAME_LEN];
			int fd;
			int flags;
			bool is_open;  /* true for open/openat, false for close */
			int op;        /* enum file_op_kind */
		} file_op;
		struct net_op_data net_op;           /* for network operation events */
		/* enum drop_reason for EVENT_TYPE_CAPTURE_LOSS. An int in the
		 * existing union keeps sizeof(struct event) unchanged. */
		int capture_loss_reason;
	};
	bool exit_event;
	struct pid_namespace_context pid_namespace;
};

/* Loopback plaintext HTTP payload event (ADR-0035).
 *
 * Emitted only for AF_INET/AF_INET6 sends to a loopback peer. It reuses the
 * first fields of struct event so userspace can route it by type without
 * guessing; `buf` carries the HTTP plaintext (request line + headers + body
 * prefix), `buf_size` the copied length. MAX_PAYLOAD_LEN is a compile-time
 * constant so bpf_ringbuf_reserve can size the entry statically, exactly like
 * tls_capture's MAX_BUF_SIZE.
 */
#define MAX_PAYLOAD_LEN 8192

struct payload_event {
	/* Must stay byte-identical to struct event through `comm` so userspace
	 * can cast this to `const struct event *` and read the shared header
	 * (type, timestamp, comm, …) without layout drift — the same reason the
	 * header is the single source of truth for struct event. Only the fields
	 * after `comm` are payload-specific; buf stays last like tls_capture. */
	enum event_type type;
	int pid;
	int ppid;
	unsigned exit_code;
	unsigned long long duration_ns;
	unsigned long long timestamp_ns;
	unsigned long long start_time_ns;
	unsigned long long parent_start_time_ns;
	long long syscall_ret;
	bool syscall_completed;
	int pgid;
	char comm[TASK_COMM_LEN];
	unsigned short family;
	unsigned short port;
	unsigned int addr;      /* IPv4 loopback peer, network byte order */
	unsigned int len;       /* requested bytes (may exceed buf_size) */
	unsigned int buf_size;  /* bytes actually copied into buf */
	/* Direction of the captured payload (ADR-0039): false = request (send
	 * path), true = response (recv path). Userspace needs this to pair
	 * request and response bodies for HTTP stream reassembly. */
	bool recv_dir;
	/* Dropped when a payload carried no buffer pointer or the user read
	 * failed; counted at the drop site, never fabricated. */
	unsigned char buf[MAX_PAYLOAD_LEN];
};

/* Diagnostic sample for a successful send-family syscall whose socket
 * metadata was missing at exit (see PROCESS_SEND_META_STATS). */
struct send_miss_sample {
	unsigned long long count;
	unsigned int pid;
	unsigned short op;
	char comm[TASK_COMM_LEN];
};

struct command_filter {
	char comm[TASK_COMM_LEN];
};

struct pid_info {
	pid_t pid;
	pid_t ppid;
	bool is_tracked;
};

#endif /* __PROCESS_H */
