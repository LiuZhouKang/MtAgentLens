# ADR-0256：采集范围提示改为条件化——消除上一轮引入的低估

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0255（引入静态文案，对宿主场景低估）
- **决策类型**：修正自己引入的不准确

## 1. ADR-0255 §6 的问题

上一轮我把"容器内工具执行覆盖率约 11%"写进了**所有** run 的"证据强度"说明。

**但宿主侧 Agent 的覆盖率接近 100%。**

**所以那段文案在宿主场景下低估了系统**——方向保守，但仍是错误。

## 2. 数据源：`process_events` 里有容器迹象

实测三次采集：

| 采集 | 容器迹象 |
|---|---|
| `args` | **无** |
| `s1` | `slirp4netns`, `pasta` |
| `tee1` | `netavark`, `crun` |

**所以"是否容器化"可从 run 自己的进程列表判断，不需要从场景名猜。**

## 3. 实现

**新增 `isContainerised(comms)`**（`capture-scope.ts`）：

```ts
const CONTAINER_MARKERS = ['podman','crun','conmon','runc','netavark','pasta','slirp4netns'];
```

**TDD 四项**：识别运行时与 helper、宿主列表返回 false、空列表 false、
**大小写与空白不敏感**。

## 4. 文案改为条件化

**`captureScopeNote`**：只有 `containerised` 为真才提容器（原本就是这样，现已注明原因）。

**`incident-rail` 的 `detail`** 改为：

> 该值是判决所依据证据的强度，不是概率。**若该 Agent 使用容器**，容器内工具执行的覆盖率约 11%。

**"若"字让宿主场景的读者不会误以为自己的覆盖率只有 11%。**

## 5. 诚实边界

1. **`isContainerised` 未被 UI 调用**——rail 的 `detail` 仍是静态文案，只是加了"若"。
2. **marker 列表是枚举的**，未覆盖所有运行时（如 `docker`、`containerd`、`lxc`）。
3. **`pasta`/`slirp4netns` 也可能出现在非容器场景**（rootless 网络），**未验证误报率**。
4. **未做浏览器验证**。
5. **未验证 `docker`/`containerd` 是否该加入**（本环境只有 podman）。

## 6. 第 3 条是一个真实的误报风险

**`pasta` 是 rootless 网络 helper，理论上可能被非容器进程使用。**

**若误报，会把宿主 run 标为"容器化"，从而显示 11% 的提示——那是错的（低估）。**

**未测。**

## 7. 下一步

1. **接入 UI**：让 rail 用 `isContainerised` 动态选择文案；
2. 测 `pasta` 的误报率；
3. 考虑加入 `docker`/`containerd`。

**第 1 条是把本轮工作真正用起来。**

## 8. Confirmation

- 上一轮的低估：§1。
- 数据源：§2。
- 条件化：§4。
