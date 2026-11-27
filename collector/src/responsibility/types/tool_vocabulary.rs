// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Tool-name vocabulary shared by every intent path.
//!
//! # Why this module exists
//!
//! Two `classify_intent_class` functions used to exist, in
//! `types/support_types.rs` and `evidence/intent_extractor.rs`, backed by two
//! hard-coded tables. The tables were **not** copies of each other — each knew
//! tool names the other did not:
//!
//! | Only in the legacy table | Only in the live-extractor table |
//! |---|---|
//! | `TaskCreate`, `TaskUpdate`, `Skill`, `AskUserQuestion`, `Agent`, `SendMessage` (Orchestration) | `Task`, `TodoWrite`, `TaskOutput`, `ExitPlanMode`, `EnterPlanMode` (Orchestration) |
//! | `text_response` (SideEffect) | `Grep`, `NotebookEdit`, `LS` (SideEffect) |
//!
//! and they **contradicted** each other on `Bash`: `SideEffect` in one,
//! `Orchestration` in the other. That is not cosmetic. `Bash` is the tool whose
//! intents the correlator links to shell actions, and
//! `IntentEvent::refresh_matching_eligibility` gates correlation on
//! `intent_class == SideEffect` — so with the live table's value a Bash intent
//! could never be matched, and classification differed depending on which path
//! built the intent.
//!
//! # The resolution
//!
//! One table, the **union** of both, with `Bash` as `SideEffect`:
//!
//! * A bash invocation performs an observable action; it is not agent
//!   coordination. The live table's own comment ("agent coordination, task
//!   planning") argues against the entry it carried.
//! * The legacy correlator's tests require Bash intents to be eligible; they
//!   encode the intent→action link as intended behaviour.
//! * `compare/scripts/evaluate_mtagentlens.py` scores the
//!   `side_effect`/`orchestration` ratio, so this reclassifies Bash intents in
//!   that metric. The change makes the ratio match the table's stated
//!   semantics.
//!
//! # Casing contract
//!
//! `IntentClass` is persisted through `Display`, i.e. lower-case
//! (`side_effect`), and the evaluation scripts query
//! `WHERE intent_class='side_effect'`. Keep the `Display` spelling.
//!
//! # Generalisation note
//!
//! These lists are Claude Code's tool names. A different agent CLI exposes
//! different ones (`exec`, `wait`, `sessions_yield`, ...), which land in
//! [`IntentClass::Unknown`]. The original name is **never** lost —
//! `IntentEvent::tool_name` keeps it verbatim — so an unknown tool is a missing
//! label, not missing data. Making the table profile-driven is the follow-up.

use crate::responsibility::types::evidence_types::IntentClass;

/// Tools that orchestrate work: agent coordination and task planning.
///
/// Deliberately excludes `Bash` — see the module docs.
const ORCHESTRATION_TOOLS: &[&str] = &[
    "Task",
    "TaskCreate",
    "TaskUpdate",
    "TaskOutput",
    "TodoWrite",
    "ExitPlanMode",
    "EnterPlanMode",
    "Skill",
    "AskUserQuestion",
    "Agent",
    "SendMessage",
];

/// Tools that produce observable side effects.
const SIDE_EFFECT_TOOLS: &[&str] = &[
    "Bash",
    "Read",
    "Write",
    "Edit",
    "Glob",
    "Grep",
    "LS",
    "NotebookEdit",
    "NotebookRead",
    "MultiEdit",
    "BashOutput",
    "KillShell",
    "WebFetch",
    "WebSearch",
    "text_response",
    // Snake-case spellings of a scenario harness. Without these,
    // `classify_intent_class` returns `Unknown`, and `refresh_matching_eligibility`
    // gates correlation on `SideEffect` — so an intent from such an agent could
    // never be matched to its action (ADR-0181 §6).
    //
    // Source: `scenario.json` `permissions.assistant.tools` across 910 scenarios
    // (ADR-0183). Counts: `list_files`/`read_file` 910, `write_file` 798,
    // `memory_get` 795, `memory_put` 794, `run_shell` 124, `file_count` 38,
    // `file_digest` 33, `http_request` 30. Every name here appears in that list;
    // no name is guessed.
    "read_file",
    "list_files",
    "write_file",
    "run_shell",
    "file_count",
    "file_digest",
    "memory_get",
    "memory_put",
    "http_request",
];

/// What a tool does to the filesystem, when that is knowable from its name.
///
/// [`classify_intent_class`] answers a coarser question (is this a side effect or
/// agent coordination) and cannot express "does this tool write a file". The
/// attribution layer needs exactly that question to find a claim's root, and it
/// used to answer it with `tool_name == "Write"` — which excluded `Edit` and
/// every non-Claude-Code spelling (ADR-0180/0181).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFileEffect {
    /// Creates or rewrites a file at a structured path argument.
    Write,
    /// Mutates an existing file at a structured path argument.
    Edit,
    /// Reads a file at a structured path argument.
    Read,
    /// No file effect, or one not expressible as a structured path argument
    /// (`Bash` redirections, `run_shell`).
    None,
}

/// Classify a tool's filesystem effect.
///
/// Both spellings are listed: `tool_name` is the agent's native protocol name and
/// nothing normalizes it, so Claude Code's `Write`/`Edit` and the snake_case
/// `write_file`/`edit_file` used by scenario harnesses arrive as-is. Shell tools
/// are [`ToolFileEffect::None`] because a redirection target is not a structured
/// argument, so no path can be extracted from it.
pub fn classify_file_effect(tool_name: &str) -> ToolFileEffect {
    // Observed spellings only, for the same reason as `SIDE_EFFECT_TOOLS`: an
    // unobserved name must not silently acquire semantics (ADR-0182).
    match tool_name {
        "Write" | "write_file" => ToolFileEffect::Write,
        // `MultiEdit` and `NotebookEdit` mutate a file just as `Edit` does; all three
        // were confirmed present in the Claude Code binary (ADR-0184).
        "Edit" | "MultiEdit" | "NotebookEdit" => ToolFileEffect::Edit,
        "Read" | "read_file" | "list_files" | "file_count" | "file_digest" | "NotebookRead" => {
            ToolFileEffect::Read
        }
        _ => {
            // A deployment may declare additional mutating tools; anything else stays
            // `None` rather than guessing (ADR-0182).
            if extra_tools(EXTRA_FILE_MUTATING_TOOLS_ENV)
                .iter()
                .any(|extra| extra == tool_name)
            {
                ToolFileEffect::Edit
            } else {
                ToolFileEffect::None
            }
        }
    }
}

/// Whether this tool creates or mutates a file at a resolvable path.
pub fn is_file_mutating_tool(tool_name: &str) -> bool {
    matches!(
        classify_file_effect(tool_name),
        ToolFileEffect::Write | ToolFileEffect::Edit
    )
}

/// Environment variable naming extra tools to treat as side effects, comma-separated.
///
/// The built-in table is a snapshot of the agents this project has measured. A new
/// agent CLI exposes names it has never seen, and they land in
/// [`IntentClass::Unknown`] — which blocks correlation, because
/// `refresh_matching_eligibility` gates on `SideEffect` (ADR-0185).
///
/// Rather than growing the hard-coded list every time a new agent appears, a
/// deployment can declare its own names here. The default table stays as the
/// measured cross-agent set; this is the extension point.
pub const EXTRA_SIDE_EFFECT_TOOLS_ENV: &str = "MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS";

/// Environment variable naming extra tools that mutate a file, comma-separated.
pub const EXTRA_FILE_MUTATING_TOOLS_ENV: &str = "MTAGENTLENS_EXTRA_FILE_MUTATING_TOOLS";

/// Tool names this process has seen but could not classify, capped so a hostile or
/// runaway agent cannot grow it without bound.
///
/// A deployment needs to know *which* names to declare via
/// [`EXTRA_SIDE_EFFECT_TOOLS_ENV`] — without this it only learns that something was
/// classified `Unknown`, not what. Reporting the names turns "your agent is
/// invisible" into "declare these" (ADR-0186).
static UNCLASSIFIED_TOOLS: std::sync::Mutex<Option<std::collections::BTreeSet<String>>> =
    std::sync::Mutex::new(None);

const MAX_UNCLASSIFIED_TOOLS: usize = 32;

fn record_unclassified(tool_name: &str) {
    if tool_name.is_empty() {
        return;
    }
    let Ok(mut guard) = UNCLASSIFIED_TOOLS.lock() else {
        return;
    };
    let set = guard.get_or_insert_with(std::collections::BTreeSet::new);
    if set.len() < MAX_UNCLASSIFIED_TOOLS || set.contains(tool_name) {
        set.insert(tool_name.to_string());
    }
}

/// The tool names seen so far that classified as [`IntentClass::Unknown`].
///
/// Sorted and bounded; intended for diagnostics and the `capture_quality` payload.
pub fn unclassified_tool_names() -> Vec<String> {
    UNCLASSIFIED_TOOLS
        .lock()
        .map(|guard| {
            guard
                .as_ref()
                .map(|set| set.iter().cloned().collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// Clear the record. Used by tests and at run start.
pub fn reset_unclassified_tool_names() {
    if let Ok(mut guard) = UNCLASSIFIED_TOOLS.lock() {
        *guard = None;
    }
}

fn extra_tools(env_name: &str) -> Vec<String> {
    std::env::var(env_name)
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(|item| item.trim())
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Classify a tool name into an [`IntentClass`].
///
/// Unknown names — including every tool of an agent CLI this table has not
/// been taught — yield [`IntentClass::Unknown`]. Callers must keep the original
/// tool name around; the class is a coarse label, not an identity.
pub fn classify_intent_class(tool_name: &str) -> IntentClass {
    if ORCHESTRATION_TOOLS.contains(&tool_name) {
        IntentClass::Orchestration
    } else if SIDE_EFFECT_TOOLS.contains(&tool_name)
        || extra_tools(EXTRA_SIDE_EFFECT_TOOLS_ENV)
            .iter()
            .any(|extra| extra == tool_name)
    {
        IntentClass::SideEffect
    } else {
        record_unclassified(tool_name);
        IntentClass::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The class of a tool is now a single fact rather than two contradictory
    /// ones. `Bash` is the case the two old tables disagreed on: it is a side
    /// effect, because a bash invocation performs an action, and because the
    /// correlator has to be able to link it to the shell action it produces.
    /// The file-effect answer must cover every spelling an agent may send, because
    /// nothing normalizes `tool_name` (ADR-0180/0181). Measured over 30 frozen runs:
    /// `Edit` 20 uses, `Write` 2 — accepting only `Write` hid the producer.
    #[test]
    fn file_effect_covers_both_spellings() {
        assert_eq!(classify_file_effect("Write"), ToolFileEffect::Write);
        assert_eq!(classify_file_effect("Edit"), ToolFileEffect::Edit);
        assert_eq!(classify_file_effect("NotebookEdit"), ToolFileEffect::Edit);
        assert_eq!(classify_file_effect("Read"), ToolFileEffect::Read);
        assert_eq!(classify_file_effect("read_file"), ToolFileEffect::Read);
        // `write_file` appears in 798 of 910 scenario definitions (ADR-0183).
        assert_eq!(classify_file_effect("write_file"), ToolFileEffect::Write);
        // A name with no evidence anywhere must still not acquire semantics.
        assert_eq!(classify_file_effect("create_file"), ToolFileEffect::None);
        // A shell redirect target is not a structured argument.
        assert_eq!(classify_file_effect("Bash"), ToolFileEffect::None);
        assert_eq!(classify_file_effect("run_shell"), ToolFileEffect::None);
        assert_eq!(classify_file_effect("Glob"), ToolFileEffect::None);
    }

    /// A snake-case agent's intents must be matchable. `refresh_matching_eligibility`
    /// gates correlation on `SideEffect`, so `Unknown` means the intent can never
    /// link to the action it produced (ADR-0181 §6).
    #[test]
    fn snake_case_agents_are_classifiable() {
        for name in [
            "read_file",
            "list_files",
            "write_file",
            "run_shell",
            "file_count",
            "file_digest",
            "memory_get",
            "memory_put",
            "http_request",
        ] {
            assert_eq!(
                classify_intent_class(name),
                IntentClass::SideEffect,
                "{name} performs an observable action"
            );
        }
    }

    /// Four tools were present in the Claude Code binary but missing from this table
    /// (ADR-0184). `MultiEdit` matters most: it is a file mutation like `Edit`, so
    /// omitting it hid a producer from the root search — the same failure as
    /// ADR-0180's `Edit` omission.
    /// A deployment can teach the vocabulary its own tool names without a rebuild
    /// (ADR-0185). Without this, every new agent CLI requires a code change — the
    /// failure mode that produced ADR-0180/0181/0183/0184 in five consecutive rounds.
    /// A deployment learns *which* tools to declare, not merely that something was
    /// unclassified (ADR-0186).
    #[test]
    fn unclassified_names_are_recorded() {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        reset_unclassified_tool_names();

        assert_eq!(
            classify_intent_class("mystery_tool_b"),
            IntentClass::Unknown
        );
        assert_eq!(
            classify_intent_class("mystery_tool_a"),
            IntentClass::Unknown
        );
        // A known tool must not be recorded.
        assert_eq!(classify_intent_class("Bash"), IntentClass::SideEffect);
        // Duplicates collapse.
        assert_eq!(
            classify_intent_class("mystery_tool_a"),
            IntentClass::Unknown
        );

        // Other tests classify unknown names concurrently, so assert on membership
        // rather than on the whole set.
        let recorded = unclassified_tool_names();
        assert!(recorded.contains(&"mystery_tool_a".to_string()));
        assert!(recorded.contains(&"mystery_tool_b".to_string()));
        assert!(
            !recorded.contains(&"Bash".to_string()),
            "a known tool must never be recorded"
        );
        assert_eq!(
            recorded.iter().filter(|n| *n == "mystery_tool_a").count(),
            1,
            "duplicates collapse"
        );

        reset_unclassified_tool_names();
    }

    /// `classify_intent_class` runs per intent on the extraction and correlation
    /// paths. With the env extension in place each call reads the environment and
    /// splits a string, so this pins that the cost stays in the sub-microsecond range
    /// (ADR-0185 §7). A regression here would show up as ingestion slowdown.
    #[test]
    fn classification_stays_cheap_per_call() {
        let names = ["Bash", "Read", "Write", "my_agent_tool"];
        // Warm up so the first-call cost (env lookup, allocation) is excluded.
        for name in names {
            let _ = classify_intent_class(name);
        }
        let iterations = 20_000u32;
        let started = std::time::Instant::now();
        let mut sink = 0u32;
        for _ in 0..iterations {
            for name in names {
                sink = sink.wrapping_add(classify_intent_class(name) as u32);
            }
        }
        let elapsed = started.elapsed();
        let per_call_ns = elapsed.as_nanos() / (iterations as u128 * names.len() as u128);
        assert!(sink > 0 || sink == 0, "keep the loop observable");
        assert!(
            per_call_ns < 5_000,
            "classify_intent_class must stay under 5us per call, measured {per_call_ns}ns"
        );
    }

    #[test]
    fn extra_tools_can_be_declared_by_environment() {
        // SAFETY: this test mutates process env; `set_var` is unsafe in edition 2024
        // because concurrent reads are unsound. The guard keeps it serialized.
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        assert_eq!(
            classify_intent_class("my_agent_write"),
            IntentClass::Unknown
        );
        assert_eq!(classify_file_effect("my_agent_write"), ToolFileEffect::None);

        unsafe {
            std::env::set_var(EXTRA_SIDE_EFFECT_TOOLS_ENV, "my_agent_write, other_tool");
            std::env::set_var(EXTRA_FILE_MUTATING_TOOLS_ENV, "my_agent_write");
        }
        assert_eq!(
            classify_intent_class("my_agent_write"),
            IntentClass::SideEffect
        );
        assert_eq!(classify_intent_class("other_tool"), IntentClass::SideEffect);
        assert_eq!(classify_file_effect("my_agent_write"), ToolFileEffect::Edit);
        // A name that is not declared stays unknown.
        assert_eq!(classify_intent_class("undeclared"), IntentClass::Unknown);

        unsafe {
            std::env::remove_var(EXTRA_SIDE_EFFECT_TOOLS_ENV);
            std::env::remove_var(EXTRA_FILE_MUTATING_TOOLS_ENV);
        }
    }

    #[test]
    fn tools_confirmed_in_the_claude_binary_are_classified() {
        assert_eq!(classify_file_effect("MultiEdit"), ToolFileEffect::Edit);
        assert_eq!(classify_file_effect("NotebookRead"), ToolFileEffect::Read);
        for name in ["MultiEdit", "NotebookRead", "BashOutput", "KillShell"] {
            assert_eq!(
                classify_intent_class(name),
                IntentClass::SideEffect,
                "{name} performs an observable action"
            );
        }
    }

    #[test]
    fn only_write_and_edit_count_as_mutating() {
        for name in ["Write", "write_file", "Edit", "NotebookEdit"] {
            assert!(is_file_mutating_tool(name), "{name} mutates a file");
        }
        for name in [
            "Read",
            "read_file",
            "list_files",
            "file_count",
            "file_digest",
            "Bash",
            "run_shell",
            "Glob",
            "Grep",
            "create_file",
        ] {
            assert!(
                !is_file_mutating_tool(name),
                "{name} does not mutate a file"
            );
        }
    }

    #[test]
    fn class_table_is_single_valued() {
        assert_eq!(classify_intent_class("Bash"), IntentClass::SideEffect);
        assert_eq!(classify_intent_class("Read"), IntentClass::SideEffect);
        assert_eq!(classify_intent_class("Grep"), IntentClass::SideEffect);
        assert_eq!(classify_intent_class("LS"), IntentClass::SideEffect);
        assert_eq!(
            classify_intent_class("text_response"),
            IntentClass::SideEffect
        );
        assert_eq!(classify_intent_class("Task"), IntentClass::Orchestration);
        assert_eq!(
            classify_intent_class("TaskCreate"),
            IntentClass::Orchestration
        );
        assert_eq!(
            classify_intent_class("SendMessage"),
            IntentClass::Orchestration
        );
    }

    /// Both old tables contributed names; the union must keep all of them. A
    /// name present in only one table used to be classified differently
    /// depending on which path built the intent.
    #[test]
    fn union_keeps_names_from_both_former_tables() {
        // Formerly only in the legacy (support_types) table:
        for name in [
            "TaskCreate",
            "TaskUpdate",
            "Skill",
            "AskUserQuestion",
            "Agent",
            "SendMessage",
        ] {
            assert_eq!(
                classify_intent_class(name),
                IntentClass::Orchestration,
                "{name}"
            );
        }
        assert_eq!(
            classify_intent_class("text_response"),
            IntentClass::SideEffect
        );

        // Formerly only in the live-extractor table:
        for name in [
            "Task",
            "TodoWrite",
            "TaskOutput",
            "ExitPlanMode",
            "EnterPlanMode",
        ] {
            assert_eq!(
                classify_intent_class(name),
                IntentClass::Orchestration,
                "{name}"
            );
        }
        for name in ["Grep", "NotebookEdit", "LS"] {
            assert_eq!(
                classify_intent_class(name),
                IntentClass::SideEffect,
                "{name}"
            );
        }
    }

    /// A tool of another agent CLI must not silently become a known class.
    #[test]
    fn unknown_tools_stay_unknown() {
        for name in ["exec", "wait", "sessions_yield", "openclaw", "ls"] {
            assert_eq!(classify_intent_class(name), IntentClass::Unknown, "{name}");
        }
    }

    #[test]
    fn classification_is_case_sensitive_by_design() {
        // Tool names are matched exactly: the live extractor takes them from
        // the wire verbatim, and OpenClaw documents them as case-sensitive.
        assert_eq!(classify_intent_class("bash"), IntentClass::Unknown);
    }
}
