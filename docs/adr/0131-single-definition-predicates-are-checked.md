# ADR-0131：关键谓词的单一定义由 CI 强制

- **状态**：Accepted（2026-11-23），已实现并接入门禁
- **相关**：ADR-0052/0053、0087、0090、0121、0127/0128、0129、0130（六次同模式）
- **决策类型**：把教训变成检查

## 1. 六次同模式的代价

| ADR | 语义 | 出问题的地方 |
|---|---|---|
| 0052/0053 | 凭证判定 | 两处实现 |
| 0087 | 根因候选 | 与边界过滤不一致 |
| 0090 | 伪文件系统 | intent 级漏过滤 |
| 0121 | 伪文件系统 | 重放不过滤冻结边 |
| 0127/0128 | 字节语义 | WAM 层按类型判断 |
| 0129 | 字节语义 | 归因层还留着原始代码 |

**每一次都是靠读代码发现的，从来不是靠检查。**

ADR-0130 收敛了字节语义，但**没有阻止下一次**。

## 2. 检查：谓词只许一处定义

新增 `scripts/tests/test_single_definition_predicates.py`：

```python
SINGLE_DEFINITION = (
    "is_sensitive_path", "is_credential_file_path", "is_pseudo_filesystem_path",
    "is_workspace_path", "byte_count", "is_byte_witness", "action_bytes",
    "complete_action_path", "inside_measured_workspace",
)
```

对每个名字扫描 `collector/src/**/*.rs`，统计真实 `fn name(` 定义数，**必须恰好为 1**。

**当前结果：9 个谓词各 1 处定义**，位置：

| 谓词 | 位置 |
|---|---|
| `is_sensitive_path` | `judgment/policy.rs:488` |
| `is_credential_file_path` | `classification/candidates.rs:651` |
| `is_pseudo_filesystem_path` | `classification/candidates.rs:616` |
| `is_workspace_path` | `graph/graph_builder.rs:2119` |
| `byte_count` | `types/evidence_types.rs:118` |
| `is_byte_witness` | `claims/attribution.rs:1024` |
| `action_bytes` | `wam/collector_adapter.rs:556` |
| `complete_action_path` | `claims/attribution.rs:1028` |
| `inside_measured_workspace` | `classification/candidates.rs:753` |

## 3. 检查自身的正确性也要被检查

第一次实现用**行首锚定**的正则：

```python
rf"^\s*(?:pub...)?fn\s+{name}\s*\("
```

自检立刻发现盲点：`mod other { pub(crate) fn ... }` 里 `fn` 在**行中间**，
被漏检。

**如果只写主检查不写自检，这个盲点会让检查静默失效**——正是它要防止的失败模式。

修正为不锚定行首、用词边界：

```python
rf"\bfn\s+{re.escape(name)}\s*\("
```

自检断言：一个含两处定义的样本必须被检出为 2，且 `#[cfg(test)] mod tests` 被剥离。

## 4. 测试模块的剥离

测试里的辅助函数也会叫 `fn is_byte_witness`。若不剥离，检查会因为测试代码而误报。

`_strip_test_modules()` 用花括号配平跳过 `#[cfg(test)]` 之后的整个 `mod` 块。

## 5. 诚实边界

1. **只覆盖 9 个谓词**：这是当前已知的核心语义，**不是穷举**。新增关键谓词需要
   手工加入列表。
2. **文本级检测，不是 AST**：`\bfn\s+name\s*\(` 可能误匹配注释里的 `fn name(`
   （如 `// see fn is_sensitive_path(`）。当前代码没有这种情况，但**未加注释剥离**。
3. **剥离逻辑假设 `#[cfg(test)]` 后紧跟 `mod`**：若是 `#[cfg(test)] use ...`，
   花括号配平会跳过过多内容。**未测试该情况**。
4. **不检查"同一语义的不同名字"**：`action_bytes` 与 `byte_count` 是两个名字、
   两个函数，但语义重叠（前者委托后者）。检查无法发现这类"改名重复"。
5. **宏生成的函数不会被检出**：若将来用宏定义谓词，检查会认为 0 处定义而失败
   （这是 fail-closed，可接受）。

## 6. 为什么值得做

前六次的代价：每次都是**发现→诊断→修复→再发现**，ADR-0127→0130 花了四轮。

**这个检查让第七次不可能发生**——新增第二处定义会直接让 CI 红。

它不提升检测能力，但**保护已有能力不再退化**。

## 7. 下一步

第 1 条是明确的扩展方向：**把更多语义加入列表**。

候选：
- `is_system_resolution_file`
- `is_build_artifact_path`
- `normalize_path_for_policy`
- 任何"判断某类事实"的谓词

方法：对每个，先确认当前只有一处，再加入；若有多处，先收敛（如 ADR-0130）。

## 8. Confirmation

- 检查实现与自检：§2、§3。
- 当前 9 个谓词的位置：§2。
- 门禁：`scripts/verify.sh`、研究 pytest。
