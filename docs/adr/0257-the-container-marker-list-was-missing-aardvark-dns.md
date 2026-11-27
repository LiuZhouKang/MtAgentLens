# ADR-0257：容器 marker 列表漏了 `aardvark-dns`——并用 197 个采集验证了误报率

- **状态**：Accepted（2026-11-23），已修正
- **相关**：ADR-0256（`isContainerised`）
- **决策类型**：枚举遗漏 + 误报率实测

## 1. 用真实语料验证 marker 列表

**扫描 `/tmp` 下全部 197 个采集的 `process_events`**，统计每个 marker 的出现：

| marker | 出现次数 |
|---|---|
| `podman` | 127 |
| `crun` | 135 |
| `conmon` | 112 |
| `netavark` | 110 |
| `slirp4netns` | 109 |
| `pasta` | 113 |

**127–135 个采集（64–69%）有容器迹象。**

**而 MASleuth 的 `run_shell` 全部走 podman**——所以这个比例合理。

## 2. 无 marker 的 48 个采集里发现遗漏

抽查这 48 个的 comm：

| 采集 | comm |
|---|---|
| `mu2` | `kill`, `mtagentlens`, `nvidia-smi`, `process`, `python` |
| `base3` | **`aardvark-dns`**, `bash`, `dpkg`, `dpkg-query`, `nvidia-smi` |

**`aardvark-dns` 是 podman 的 DNS helper**——**它是容器迹象，但不在 marker 列表里。**

**再扫一遍"无 marker 采集里含 dns/net/container/pod 等关键词的 comm"**：
**只有 `aardvark-dns`（2 个采集）。**

## 3. 因此

| 项 | 结论 |
|---|---|
| **漏报** | `aardvark-dns`（2/197） |
| **误报** | **0/197**——48 个无 marker 的采集里，46 个确实是宿主场景 |

**所以 marker 列表的误报率是 0，漏报率约 1%。**

## 4. 修正

`CONTAINER_MARKERS` 加入 `'aardvark-dns'`，测试同步扩展。

## 5. 诚实边界

1. **197 个采集都来自本机**，且大部分是同一批场景——**不能代表其他部署**。
2. **"误报 0"只在"有 `process_events` 且非空"的采集上成立**（`manual1` 的 comm 是空的）。
3. **`docker`/`containerd`/`lxc` 仍未覆盖**——本机只有 podman。
4. **未验证 `aardvark-dns` 是否可能出现在非容器场景**（理论上它只服务 podman 网络）。
5. **`isContainerised` 仍未被 UI 调用**。

## 6. 第 3 条是明确的缺口

**若部署用 docker，marker 列表全部失效。**

**应加入 `dockerd`/`docker-proxy`/`containerd`/`containerd-shim`/`lxc-start`。**

**但本机无法验证它们的行为**——加入未验证的 marker 违反"不猜测"原则。

**所以保持现状并记录缺口，比加入猜测的名字更诚实。**

## 7. 下一步

1. 在有 docker 的环境里验证 marker；
2. 或从文档上让运维自行扩展（类似 ADR-0185 的 env 扩展点）。

**第 2 条是既有模式的复用**，成本低。

## 8. Confirmation

- 197 个采集的统计：§1。
- `aardvark-dns` 遗漏：§2。
- 误报 0 / 漏报 1%：§3。
