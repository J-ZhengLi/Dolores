//! C ABI for the selected Flutter shell. External processes require explicit review.
mod adaptation;
#[cfg(test)]
mod adaptation_tests;
mod approval;
mod attachments;
mod attention;
mod automatic_memory;
#[cfg(test)]
mod automatic_task_tests;
mod browser;
mod changes;
mod channel;
#[cfg(test)]
mod checkpoint_tests;
mod checkpoints;
mod codex_compat;
mod command_catalog;
mod command_sessions;
#[cfg(test)]
mod compaction_tests;
mod companionship;
mod comparison;
mod computer;
mod connection;
mod continuation;
mod conversation;
mod conversation_ports;
#[cfg(test)]
mod conversation_tests;
#[cfg(test)]
use conversation::execute;
mod desktop;
mod desktop_access;
mod desktop_control;
mod desktop_recovery;
#[cfg(windows)]
mod dsh_agent;
#[cfg(windows)]
mod dsh_host;
#[cfg(windows)]
mod dsh_maintenance;
#[cfg(windows)]
mod dsh_model;
#[cfg(windows)]
mod dsh_primary;
#[cfg(windows)]
mod dsh_prompt;
#[cfg(windows)]
pub mod dsh_transport;
mod editor;
mod experience;
#[cfg(test)]
mod experience_tests;
mod experimental;
mod export;
mod git_process;
mod goals;
mod harness_repair;
mod history_import;
mod history_search;
mod instructions;
mod introspection;
mod knowledge;
mod language;
mod language_tools;
mod lifecycle_hooks;
mod mcp;
mod memory;
mod memory_maintenance;
#[cfg(test)]
mod memory_recall_tests;
mod memory_suggestions;
mod mod_generation;
mod mods;
mod native_build;
mod native_update;
mod permissions;
mod planning;
#[cfg(test)]
mod planning_tests;
mod prompt_branches;
mod recovery;
mod registry;
mod repair_evaluation;
mod repository_scope;
mod run_admission;
mod run_journal;
mod scheduled_edits;
mod scheduling;
mod scoped_guidance;
#[cfg(windows)]
mod web_panel;
#[cfg(test)]
use dolores_core::preview_context;
pub mod plugin_bundles;
mod settings;
mod side_conversations;
mod skill_drafts;
pub mod skill_packages;
mod skills;
mod source_control;
mod subagents;
mod summaries;
mod task_execution;
mod task_history;
mod task_inputs;
mod terminal;
#[cfg(test)]
mod timeout_tests;
mod web;
mod workspace;
mod worktree_archive;
mod worktree_git;
mod worktree_identity;
mod worktree_restore;
mod worktree_snapshot;
mod worktree_transfer;
mod worktrees;
use approval::{ApprovalSlot, RunApproval};
mod questions;
use connection::ConnectionManager;
use dolores_core::{
    prepare_context, stream_chat_reply, ConnectionPreferences, ContextSummary, CredentialStore,
    ModelProvider, RequestSettings, SessionStore, TurnMetadata,
};
use dolores_store_sqlite::SqliteStore;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    ffi::{c_char, CString},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::{runtime::Runtime, sync::mpsc};
use tokio_util::sync::CancellationToken;

struct Run {
    thread: Option<String>,
    id: u64,
    cancel: CancellationToken,
    events: mpsc::Receiver<Value>,
    approvals: ApprovalSlot,
}
struct TurnRequest {
    compatibility: Option<Arc<codex_compat::Snapshot>>,
    available_skills: Option<Vec<dolores_core::ProjectSkill>>,
    hooks: Option<Arc<lifecycle_hooks::Runtime>>,
    skill_resources: Option<Arc<skill_packages::resources::Reader>>,
    command_sessions: Option<Arc<command_sessions::Live>>,
    plan_execution: bool,
    planning: dolores_core::planning::PlanningState,
    goal: Option<goals::Binding>,
    selected_skills: Vec<dolores_core::SkillSelection>,
    delegation: Option<Arc<subagents::DelegateTasks>>,
    log: Option<Arc<run_journal::RunLog>>,
    compaction_provider: Option<Arc<dyn ModelProvider>>,
    compacted: bool,
    resume_run: Option<String>,
    permissions: dolores_core::PermissionPolicy,
    task: dolores_core::TaskBudget,
    interaction: dolores_core::InteractionPolicy,
    continuation: Option<i64>,
    id: u64,
    session: Option<String>,
    input: String,
    model: String,
    settings: Option<RequestSettings>,
    tools: Vec<Arc<dyn dolores_core::ToolPlugin>>,
    approval: Option<Arc<dyn dolores_core::ToolApproval>>,
}
struct Engine {
    conversation_epoch: u64,
    next_conversation_id: std::sync::atomic::AtomicU64,
    codex_compatibility: codex_compat::Settings,
    child_runs:
        Arc<Mutex<std::collections::BTreeMap<u64, std::sync::Weak<subagents::DelegateTasks>>>>,
    hook_review: Mutex<Option<lifecycle_hooks::Review>>,
    browser_setup: Arc<Mutex<browser::Setup>>,
    #[cfg(windows)]
    isolation_host: Option<Arc<dolores_tools_command::isolation::Host>>,
    isolation_error: Mutex<Option<String>>,
    command_sessions: Arc<command_sessions::Registry>,
    companion: Arc<companionship::Generation>,
    memory_maintenance: Arc<memory_maintenance::Maintenance>,
    languages: Mutex<language::Registry>,
    terminals: Mutex<terminal::Registry>,
    git: Arc<Mutex<source_control::Registry>>,
    worktrees: Arc<Mutex<worktrees::Registry>>,
    editor: Arc<Mutex<editor::Registry>>,
    keep_awake: Mutex<Option<experimental::PowerRequest>>,
    runtime: Runtime,
    store: Arc<dyn SessionStore>,
    connection: Mutex<ConnectionManager>,
    active: Arc<Mutex<run_journal::RunCoordinator>>,
    data_lock: Option<std::fs::File>,
    workspace_directory: Option<PathBuf>,
    revert: Mutex<Option<changes::PendingRevert>>,
    instruction_review: Mutex<Option<instructions::PendingInstructions>>,
    skill_review: Mutex<Option<skills::SkillReview>>,
    package_review: Mutex<Option<skill_packages::Review>>,
    history_capture: Mutex<Option<history_import::CaptureJob>>,
    plugin_management: Arc<Mutex<plugin_bundles::host::State>>,
    #[cfg(windows)]
    dsh_runtime: Option<PathBuf>,
    #[cfg(windows)]
    dsh_hosts: Mutex<dsh_host::Registry>,
    #[cfg(windows)]
    web_panel: Mutex<Option<web_panel::Mount>>,
    skill_draft_review: Arc<Mutex<Option<skill_drafts::DraftReview>>>,
    global_skills_directory: Option<PathBuf>,
    memory_review: Arc<Mutex<Option<memory_suggestions::MemoryReview>>>,
    summary_review: Arc<Mutex<Option<summaries::SummaryReview>>>,
    mcp_review: Arc<Mutex<Option<mcp::McpReview>>>,
    mcp_remote_review: Arc<Mutex<Option<mcp::RemoteReview>>>,
    mcp_browser: mcp::BrowserOpener,
    mcp_credentials: Arc<dyn CredentialStore>,
    desktop_access: desktop_control::Grants,
    computer_ownership: computer::Ownership,
    desktop_boot_ms: u64,
    native_review: Mutex<Option<native_update::Review>>,
    native_startup: Option<PathBuf>,
    native_leaving: std::sync::atomic::AtomicBool,
}
static ENGINE: OnceLock<Result<Arc<Engine>, String>> = OnceLock::new();

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
enum Command {
    CodexSettings {
        session: Option<String>,
    },
    SaveCodexSettings {
        session: Option<String>,
        profile: codex_compat::Profile,
    },
    ChildSupervision {
        session: String,
        id: u64,
        request: subagents::Supervision,
    },
    #[serde(rename = "commandSession")]
    SessionControl {
        session: String,
        request: command_sessions::Request,
    },
    ReferenceChoices {
        session: String,
        kind: String,
        owner: Option<String>,
        path: String,
        cursor: usize,
    },
    Planning {
        session: String,
    },
    EditPlanning {
        session: String,
        revision: u32,
        edit: planning::Edit,
    },
    ReferencePreview {
        session: String,
        source: planning::Source,
    },
    StartPlan {
        session: String,
        revision: u32,
        id: u64,
    },

    Goal {
        session: String,
    },
    EditGoal {
        session: String,
        edit: dolores_core::goal::GoalEdit,
    },
    StartGoal {
        session: String,
        revision: u32,
        id: u64,
    },
    ComposerCommands {
        session: Option<String>,
    },
    SaveComposerSkills {
        session: String,
        selections: Vec<dolores_core::SkillSelection>,
    },
    TaskInputs {
        session: String,
    },
    SideConversation {
        session: String,
        request: side_conversations::Request,
    },
    Attention {
        request: dolores_core::attention::Request,
    },
    SkillPackages {
        #[serde(default)]
        session: String,
        #[serde(default)]
        scope: dolores_core::SkillScope,
        request: skill_packages::Request,
    },
    PluginBundles {
        #[serde(default)]
        session: String,
        #[serde(default)]
        scope: dolores_core::SkillScope,
        request: plugin_bundles::host::Request,
    },
    #[cfg(windows)]
    ChannelSettings {
        request: channel::settings::Request,
    },
    #[cfg(windows)]
    WebPanel {
        session: String,
        request: web_panel::Request,
    },
    History {
        request: history_search::Request,
    },
    HistoryImport {
        request: history_import::Request,
    },
    PromptBranch {
        session: String,
        request: prompt_branches::Request,
    },
    ReviewFindings {
        session: String,
        request: source_control::findings::Request,
    },
    EditTaskInputs {
        session: String,
        edit: dolores_core::harness_task::InputEdit,
    },
    StartTaskInput {
        session: String,
        id: u64,
    },
    ClosePreferences,
    SaveClosePreferences {
        preferences: dolores_core::desktop_preferences::ClosePreferences,
    },
    BackgroundPolicy,
    SetBackgroundPolicy {
        enabled: bool,
        revision: u32,
    },
    CompanionState,
    CompanionPolicy {
        policy: dolores_core::companionship::CompanionPolicy,
        revision: u64,
    },
    CompanionTick {
        session: Option<String>,
        #[serde(default)]
        busy: bool,
    },
    CompanionFeedback {
        id: String,
        action: String,
    },
    ScheduledTasks,
    ScheduledTick,
    ScheduledStart {
        occurrence: String,
        id: u64,
    },
    ScheduledAbandon {
        occurrence: String,
        error: String,
    },
    ScheduledManage {
        task: String,
        revision: u32,
        action: String,
    },
    MemoryEvidence {
        session: Option<String>,
        id: String,
        revision: u32,
    },
    LanguageEdits {
        session: String,
        request: editor::language_edits::Request,
    },
    Language {
        request: language::Request,
    },
    Terminal {
        request: terminal::Request,
    },
    Git {
        session: String,
        request: source_control::Request,
    },
    Worktrees {
        session: String,
        request: worktrees::Request,
    },
    Editor {
        session: String,
        request: editor::Request,
    },
    ExperimentalPreferences,
    SaveExperimentalPreferences {
        preferences: dolores_core::ExperimentalPreferences,
    },
    NativeRepairs {
        session: Option<String>,
    },
    ReviewNativeUpdate {
        session: String,
        #[serde(rename = "buildId")]
        build_id: String,
        restore: bool,
    },
    ApplyNativeUpdate {
        token: String,
    },
    DiscardNativeUpdate {
        token: String,
    },
    NativeStartupReady,
    NativeUpdateReady,
    ModelDetails {
        preferences: ConnectionPreferences,
    },
    SetModelDetails {
        preferences: ConnectionPreferences,
        expected: dolores_core::ModelDetails,
        details: dolores_core::ModelDetails,
    },
    CheckImageSupport {
        id: u64,
        model: String,
        session: Option<String>,
        #[serde(rename = "runId")]
        run_id: Option<String>,
    },
    DesktopGrant {
        session: String,
        capture: String,
        automatic: bool,
        consent: bool,
    },
    DesktopRevoke {
        session: String,
    },
    DesktopState {
        session: Option<String>,
    },
    DesktopObserve {
        id: u64,
        session: String,
        target: Option<Value>,
    },
    DesktopPreview {
        session: String,
        capture: String,
    },
    DesktopRemove {
        session: String,
        capture: String,
    },
    GenerateMod {
        id: u64,
        session: String,
        revision: u32,
        model: Option<String>,
    },
    SetModPolicy {
        session: String,
        revision: u32,
        automatic: bool,
    },
    ModState {
        session: String,
        #[serde(default)]
        category: i32,
    },
    TestMod {
        session: String,
        revision: u32,
        manifest: dolores_core::ModManifest,
        source: String,
    },
    ActivateMod {
        session: String,
        revision: u32,
        identity: String,
    },
    RestoreMod {
        session: String,
        revision: u32,
    },
    LearningState {
        session: String,
    },
    SetLearningPolicy {
        session: String,
        revision: u32,
        enabled: bool,
        automatic: bool,
        paused: bool,
    },
    CreateCheckWorkflow {
        session: String,
        command_text: String,
    },
    ReflectLatest {
        id: u64,
        session: String,
    },
    ApproveLearning {
        session: String,
        revision: u32,
        event: String,
    },
    RestoreLearning {
        session: String,
        revision: u32,
        event: String,
    },
    TrialSources {
        session: String,
    },
    StartToolTrial {
        id: u64,
        session: String,
        name: String,
        revision: u32,
        text: String,
    },
    SaveAppearance {
        theme: dolores_core::Appearance,
    },
    WebSettings,
    ProjectKnowledge {
        session: String,
    },
    SetKnowledgePolicy {
        session: String,
        revision: u32,
        learning: bool,
        share_feedback: bool,
    },
    SaveKnowledgeFact {
        session: String,
        revision: u32,
        id: Option<String>,
        title: String,
        text: String,
        kind: String,
        enabled: bool,
        #[serde(default)]
        inferred: bool,
    },
    BrowserSettings,
    BrowserSetup {
        action: browser::SetupAction,
    },
    BrowserPrerequisite {
        kind: browser::Prerequisite,
    },
    BrowserCapture {
        capture: String,
    },
    SaveWebSettings {
        revision: u32,
        enabled: bool,
        provider: dolores_core::SearchProvider,
        endpoint: Option<String>,
        #[serde(rename = "apiKey")]
        api_key: Option<String>,
        #[serde(default, rename = "clearKey")]
        clear_key: bool,
    },
    DraftAttachments {
        session: String,
    },
    AttachFile {
        session: String,
        path: PathBuf,
    },
    RemoveAttachment {
        session: String,
        digest: String,
    },
    AttachmentPreview {
        session: String,
        digest: String,
    },
    ExportAttachments {
        session: String,
        directory: PathBuf,
    },
    CleanupAttachments,
    SetImageModels {
        models: Vec<String>,
    },
    ForkSession {
        session: String,
        through: i64,
    },
    SetAutoCompact {
        session: String,
        enabled: bool,
    },
    TaskPermissions {
        session: String,
    },
    SetTaskPermissions {
        session: String,
        revision: u32,
        policy: dolores_core::PermissionPolicy,
    },
    ScopedSettings {
        session: Option<String>,
    },
    SaveScopedSettings {
        session: Option<String>,
        scope: dolores_core::SettingsScope,
        revision: u32,
        patch: dolores_core::SettingsPatch,
    },
    Runs {
        session: String,
    },
    RunEvents {
        session: String,
        #[serde(rename = "runId")]
        run_id: String,
    },
    RunEventsPage {
        session: String,
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(default)]
        after: u32,
    },
    RunProgress {
        session: String,
        #[serde(rename = "runId")]
        run_id: String,
        ordinal: u32,
    },
    ReadTaskHistory {
        session: String,
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "callId")]
        call_id: String,
        #[serde(default)]
        offset: usize,
    },
    HarnessInventory {
        session: Option<String>,
    },
    HarnessNavigation {
        query: Value,
    },
    HarnessRepairs {
        session: String,
        #[serde(rename = "repairId")]
        repair_id: Option<String>,
        source: Option<String>,
    },
    HarnessSource {
        source: String,
        #[serde(rename = "startLine", default)]
        start_line: Option<usize>,
        #[serde(rename = "lineCount", default)]
        line_count: Option<usize>,
        checkout: Option<PathBuf>,
    },
    ComparisonSources {
        session: String,
    },
    ComparisonsPage {
        session: String,
        cursor: Option<i64>,
    },
    Comparison {
        session: String,
        #[serde(rename = "comparisonId")]
        comparison_id: i64,
    },
    DeleteComparison {
        session: String,
        #[serde(rename = "comparisonId")]
        comparison_id: i64,
        revision: u32,
    },
    StartComparison {
        id: u64,
        session: String,
        draft: dolores_core::ComparisonDraft,
        settings: RequestSettings,
    },
    SaveTaskFeedback {
        session: String,
        draft: Box<dolores_core::FeedbackDraft>,
    },
    McpSettings {
        session: String,
    },
    InspectMcp {
        id: u64,
        session: String,
        launch: dolores_core::McpLaunch,
        #[serde(default = "dolores_core::legacy_mcp_id", rename = "connectionId")]
        connection_id: String,
        #[serde(default)]
        credentials: Vec<dolores_tools_mcp::credentials::CredentialInput>,
    },
    EnableMcp {
        session: String,
        token: String,
        names: Vec<String>,
    },
    InspectRemoteMcp {
        id: u64,
        session: String,
        remote: dolores_core::McpRemoteTarget,
        #[serde(default, rename = "connectionId")]
        connection_id: String,
        #[serde(flatten)]
        authentication: mcp::RemoteInput,
    },
    LifecycleHooks {
        session: String,
        request: lifecycle_hooks::Request,
    },
    DisableMcp {
        session: String,
        #[serde(default = "dolores_core::legacy_mcp_id", rename = "connectionId")]
        connection_id: String,
        revision: u32,
    },
    ForgetMcp {
        session: String,
        #[serde(default = "dolores_core::legacy_mcp_id", rename = "connectionId")]
        connection_id: String,
        revision: u32,
    },
    DiscardMcpReview {
        token: String,
    },
    ReviewSkillExamples {
        session: String,
        scope: dolores_core::SkillScope,
    },
    GenerateSkillDraft {
        id: u64,
        session: String,
        token: String,
        #[serde(rename = "messageIds")]
        message_ids: Vec<i64>,
        settings: Option<RequestSettings>,
    },
    EvaluateSkillDraft {
        id: u64,
        session: String,
        token: String,
        draft: dolores_core::SkillDraft,
        trials: Vec<dolores_core::SkillTrial>,
    },
    PromoteSkillDraft {
        session: String,
        token: String,
    },
    DiscardSkillDraft {
        token: String,
    },
    ProjectSkills {
        session: String,
        #[serde(default)]
        scope: dolores_core::SkillScope,
    },
    ReviewSkill {
        session: String,
        name: String,
        version: Option<u32>,
        #[serde(default)]
        scope: dolores_core::SkillScope,
    },
    ReviewSkillText {
        #[serde(default)]
        session: String,
        #[serde(default)]
        scope: dolores_core::SkillScope,
        name: String,
        text: String,
    },
    ActivateSkill {
        session: String,
        token: String,
    },
    SetSkillEnabled {
        #[serde(default)]
        session: String,
        #[serde(default)]
        scope: dolores_core::SkillScope,
        name: String,
        enabled: bool,
    },
    SaveSkillText {
        #[serde(default)]
        session: String,
        #[serde(default)]
        scope: dolores_core::SkillScope,
        name: String,
        text: String,
    },
    ExportSkill {
        session: String,
        token: String,
        path: PathBuf,
    },
    DisableSkill {
        session: String,
        name: String,
        revision: u32,
        #[serde(default)]
        scope: dolores_core::SkillScope,
    },
    ForgetSkill {
        session: String,
        name: String,
        revision: u32,
        #[serde(default)]
        scope: dolores_core::SkillScope,
    },
    CancelSkillReview {
        token: String,
    },
    ReviewSummary {
        session: String,
    },
    GenerateSummary {
        id: u64,
        session: String,
        token: String,
    },
    SaveSummary {
        session: String,
        token: String,
        text: String,
    },
    CorrectSummary {
        session: String,
        revision: u32,
        text: String,
    },
    DeleteSummary {
        session: String,
        revision: u32,
    },
    DiscardSummaryReview {
        token: String,
    },
    ReviewMemorySources {
        session: String,
    },
    SuggestMemories {
        id: u64,
        session: String,
        token: String,
        #[serde(rename = "messageIds")]
        message_ids: Vec<i64>,
    },
    SaveMemorySuggestion {
        session: String,
        token: String,
        index: usize,
        scope: dolores_core::MemoryScope,
        #[serde(flatten)]
        input: memory::MemoryInput,
    },
    DiscardMemoryReview {
        token: String,
    },
    Memories {
        session: Option<String>,
    },
    SetAutomaticMemory {
        enabled: bool,
        revision: u32,
    },
    SaveMemory {
        session: Option<String>,
        scope: dolores_core::MemoryScope,
        #[serde(flatten)]
        input: memory::MemoryInput,
    },
    DeleteMemory {
        session: Option<String>,
        scope: dolores_core::MemoryScope,
        id: String,
        revision: u32,
    },
    ReviewInstructions {
        session: String,
    },
    EnableInstructions {
        session: String,
        token: String,
    },
    DisableInstructions {
        session: String,
    },
    CancelInstructionReview {
        token: String,
    },
    ChangesPage {
        session: String,
        cursor: Option<i64>,
    },
    ChangeDetails {
        session: String,
        #[serde(rename = "changeId")]
        change_id: i64,
    },
    PreviewRevert {
        session: String,
        #[serde(rename = "changeId")]
        change_id: i64,
    },
    ApplyRevert {
        session: String,
        token: String,
    },
    CancelRevert {
        token: String,
    },
    Bootstrap,
    OpenSession {
        kind: dolores_core::WorkspaceKind,
        path: Option<PathBuf>,
        #[serde(default)]
        excluded: Vec<String>,
    },
    CreateSession {
        kind: dolores_core::WorkspaceKind,
        path: Option<PathBuf>,
    },
    Workspace {
        session: String,
    },
    SessionsPage {
        cursor: Option<dolores_core::SessionCursor>,
        #[serde(default)]
        newer: bool,
    },
    MessagesPage {
        session: String,
        cursor: Option<i64>,
        #[serde(default)]
        newer: bool,
    },
    Export {
        session: String,
        path: PathBuf,
        format: dolores_core::ExportFormat,
    },
    Messages {
        session: String,
    },
    Context {
        session: Option<String>,
        input: String,
        #[serde(default)]
        tools: bool,
    },
    SetRequestSettings {
        settings: RequestSettings,
    },
    SetModelRequestSettings {
        preferences: ConnectionPreferences,
        settings: Option<RequestSettings>,
    },
    Delete {
        session: String,
    },
    Configure {
        preferences: ConnectionPreferences,
        #[serde(rename = "apiKey")]
        api_key: Option<String>,
        #[serde(default, rename = "rememberConnection")]
        remember: bool,
        #[serde(rename = "enabledModels")]
        enabled_models: Option<Vec<String>>,
        #[serde(rename = "modelContexts")]
        model_contexts: Option<dolores_core::ModelContexts>,
    },
    ListModels {
        #[serde(rename = "baseUrl")]
        base_url: String,
        #[serde(rename = "apiKey")]
        api_key: Option<String>,
    },
    CheckModelTools {
        id: u64,
        preferences: ConnectionPreferences,
    },
    SelectModel {
        model: String,
    },
    RemoveModel {
        preferences: ConnectionPreferences,
    },
    RecoverConnection,
    ForgetConnection,
    SavedDraft {
        session: String,
    },
    SaveDraft {
        session: String,
        text: String,
    },
    RunCheckpoint {
        session: String,
        #[serde(rename = "runId")]
        run_id: String,
    },
    CheckpointDraft {
        session: String,
        #[serde(rename = "runId")]
        run_id: String,
    },
    Start {
        #[serde(default, rename = "desktopHandoff")]
        desktop_handoff: bool,
        #[serde(rename = "desktopCapture")]
        desktop_capture: Option<String>,
        #[serde(default, rename = "desktopGrant")]
        desktop_grant: Option<String>,
        #[serde(default, rename = "desktopReconciled")]
        desktop_reconciled: bool,
        #[serde(rename = "observationModel")]
        observation_model: Option<String>,
        #[serde(rename = "resumeRun")]
        resume_run: Option<String>,
        #[serde(default)]
        continuation: Option<i64>,
        id: u64,
        session: Option<String>,
        input: String,
        workspace: Option<PathBuf>,
    },
    ApproveTool {
        id: u64,
        #[serde(rename = "callId")]
        call_id: String,
        allow: bool,
    },
    AnswerQuestion {
        id: u64,
        #[serde(rename = "callId")]
        call_id: String,
        answers: Vec<String>,
    },
    Poll {
        id: u64,
    },
    Cancel {
        id: u64,
    },
    Shutdown,
}
impl Engine {
    fn session_page(
        &self,
        cursor: Option<dolores_core::SessionCursor>,
        newer: bool,
    ) -> Result<Value, String> {
        let page = self.store.sessions_page(cursor, newer, 50)?;
        let mut value = json!(page);
        for item in value["items"].as_array_mut().unwrap() {
            let id = item["id"].as_str().unwrap();
            item["workspace"] = json!(self.store.workspace(id)?);
        }
        Ok(value)
    }
    fn new(
        store: Arc<dyn SessionStore>,
        credentials: Arc<dyn CredentialStore>,
    ) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(2)
            .enable_all()
            .build()
            .map_err(|_| "Could not start the chat runtime.")?;
        let mut connection = ConnectionManager::new(store.clone(), credentials.clone());
        // Learning recovery never makes ordinary history/chat unavailable.
        let _ = store.interrupt_adaptations();
        let _ = store.recover_automatic_memory();
        store.recover_scheduled_occurrences()?;
        store.recover_companion()?;
        store.recover_task_inputs()?;
        store.recover_plugin_bundle_pins()?;
        store.recover_goals()?;
        store.recover_command_sessions()?;
        store.recover_worktrees()?;
        let conversation_epoch = store.recover_conversations()?;
        // Attention delivery is not an execution prerequisite. Claimed records
        // remain non-replayable even if recovery cannot update their label.
        let _ = store.recover_attention();
        let _ = store.recover_mod_activations();
        {
            let _entered = runtime.enter();
            let _ = connection.recover(); // Recovery warnings keep history available.
        }
        Ok(Self {
            conversation_epoch,
            next_conversation_id: std::sync::atomic::AtomicU64::new(1 << 52),
            codex_compatibility: codex_compat::Settings::default(),
            browser_setup: Arc::new(Mutex::new(browser::Setup::default())),
            child_runs: Arc::new(Mutex::new(Default::default())),
            hook_review: Mutex::new(None),
            #[cfg(windows)]
            isolation_host: None,
            isolation_error: Mutex::new(None),
            command_sessions: Arc::new(Default::default()),
            companion: Arc::new(Default::default()),
            memory_maintenance: Arc::new(Default::default()),
            languages: Mutex::new(Default::default()),
            terminals: Mutex::new(Default::default()),
            git: Arc::new(Mutex::new(Default::default())),
            worktrees: Arc::new(Mutex::new(Default::default())),
            editor: Arc::new(Mutex::new(Default::default())),
            keep_awake: Mutex::new(None),
            runtime,
            store,
            connection: Mutex::new(connection),
            active: Arc::new(Mutex::new(Default::default())),
            data_lock: None,
            workspace_directory: None,
            revert: Mutex::new(None),
            instruction_review: Mutex::new(None),
            skill_review: Mutex::new(None),
            package_review: Mutex::new(None),
            history_capture: Mutex::new(None),
            plugin_management: Arc::new(Mutex::new(Default::default())),
            #[cfg(windows)]
            web_panel: Mutex::new(None),
            #[cfg(windows)]
            dsh_runtime: None,
            #[cfg(windows)]
            dsh_hosts: Default::default(),
            skill_draft_review: Arc::new(Mutex::new(None)),
            global_skills_directory: None,
            memory_review: Arc::new(Mutex::new(None)),
            summary_review: Arc::new(Mutex::new(None)),
            mcp_review: Arc::new(Mutex::new(None)),
            mcp_remote_review: Arc::new(Mutex::new(None)),
            mcp_browser: Arc::new(mcp::open_browser),
            mcp_credentials: credentials,
            desktop_access: Mutex::new(Default::default()),
            desktop_boot_ms: desktop_control::now_millis(),
            computer_ownership: Arc::new(Mutex::new(None)),
            native_review: Mutex::new(None),
            native_startup: None,
            native_leaving: std::sync::atomic::AtomicBool::new(false),
        })
    }
    fn call(&self, command: Command) -> Result<Value, String> {
        self.call_from(command, None)
    }
    fn call_from(
        &self,
        command: Command,
        channel: Option<conversation_ports::Context>,
    ) -> Result<Value, String> {
        if matches!(command, Command::ScheduledTasks) {
            return self.scheduled_list();
        }
        if matches!(command, Command::ScheduledTick) {
            return self.scheduled_tick();
        }
        if let Command::ScheduledStart { occurrence, id } = &command {
            return self.scheduled_start(occurrence, *id);
        }
        if let Command::ScheduledAbandon { occurrence, error } = &command {
            return self.scheduled_abandon(occurrence, error);
        }
        if let Command::ScheduledManage {
            task,
            revision,
            action,
        } = &command
        {
            return self.scheduled_manage(task, *revision, action);
        }
        // Reserve/prepare/cancel are synchronized. Persistence runs on Dart's worker
        // isolate; network and generation run on the bounded Rust runtime.
        let mut active = self.active.lock().map_err(|_| "Chat state unavailable.")?;
        let submission = if let Some(channel) = channel {
            let (submission, receipt) =
                self.resolve_conversation_context(&channel, &command, &active)?;
            if matches!(
                &command,
                Command::Start { .. } | Command::StartTaskInput { .. }
            ) {
                if let Some(receipt) = receipt {
                    return Ok(json!({"version":1,"receipt":receipt}));
                }
            }
            Some(submission)
        } else {
            None
        };
        if self
            .native_leaving
            .load(std::sync::atomic::Ordering::SeqCst)
            && !matches!(&command, Command::Shutdown)
        {
            return Err(
                "Native restart is in progress. Saved drafts remain; no new task can start.".into(),
            );
        }
        if self.native_startup.is_some()
            && !self.native_ready()?
            && !matches!(
                &command,
                Command::Bootstrap
                    | Command::Workspace { .. }
                    | Command::MessagesPage { .. }
                    | Command::SessionsPage { .. }
                    | Command::SavedDraft { .. }
                    | Command::TaskInputs { .. }
                    | Command::ComposerCommands { .. }
                    | Command::Goal { .. }
                    | Command::Planning { .. }
                    | Command::ReferencePreview { .. }
                    | Command::History {
                        request: history_search::Request::Search { .. }
                            | history_search::Request::Organization { .. },
                    }
                    | Command::PromptBranch {
                        request: prompt_branches::Request::Info
                            | prompt_branches::Request::Preview { .. }
                            | prompt_branches::Request::Archive { .. },
                        ..
                    }
                    | Command::SideConversation {
                        request: side_conversations::Request::Info
                            | side_conversations::Request::Preview { .. }
                            | side_conversations::Request::InspectReturn { .. },
                        ..
                    }
                    | Command::DraftAttachments { .. }
                    | Command::NativeStartupReady
                    | Command::NativeUpdateReady
                    | Command::NativeRepairs { .. }
                    | Command::Shutdown
            )
        {
            return Err("Native startup is still being verified. History is available; wait for the handoff result before editing or starting work.".into());
        }
        if active.closed() {
            return Err("The app has shut down. Restart Dolores.".into());
        }
        match command {
            Command::ChildSupervision{session,id,request}=>{
                if active.client_id(&session)!=Some(id) {return Err("This parent run has ended or changed. Inspect saved child context and evidence in Run history.".into());}
                let child=self.child_runs.lock().map_err(|_|"Child supervision unavailable.")?.get(&id).and_then(std::sync::Weak::upgrade).ok_or("Child supervision unavailable for this run.")?;
                return match request.action.as_str() {
                    "inspect" if request.message.is_none()=>child.inspect(&request.child_id,request.offset.unwrap_or(0)),
                    "interrupt" if request.message.is_none() && request.offset.is_none()=>child.interrupt(&request.child_id),
                    _=>Err("Send child follow-ups through the parent so file ownership and shared task limits stay coordinated.".into()),
                };
            },
            Command::LifecycleHooks {session,request}=>return self.hooks_call(&session,request,&active),
            Command::SkillPackages{session,scope,request}=>return self.package_call(&session,scope,request,&active),
            Command::PluginBundles{session,scope,request}=>{drop(active);return self.plugin_bundle_call(&session,scope,request);},
            Command::Attention{request}=>return self.attention_call(request,&active),
            Command::History{request}=>{
                if matches!(request,history_search::Request::Rebuild) {
                    if active.is_some() {return Err("Finish or stop running tasks before rebuilding search. The current index, history and task owners remain available.".into());}
                    // Keep admission closed through idle-only index maintenance;
                    // no response can start behind its database lock.
                    return self.history_call(request);
                }
                drop(active);return self.history_call(request);
            },
            Command::HistoryImport{request}=>{drop(active);return self.history_import_call(request);},
            Command::Worktrees {session,request}=>return self.worktree_call(&session,request,&active),
            Command::PromptBranch {session,request}=>return self.prompt_branch_call(&session,request,&active),
            Command::SessionControl {session,request}=>{drop(active);return self.command_session_call(&session,request);},
            Command::ReferenceChoices{session,kind,owner,path,cursor}=>return self.reference_choices(&session,&kind,owner.as_deref(),&path,cursor),
            Command::Planning{session}=>return Ok(json!(self.store.planning(&session)?)),
            Command::ReferencePreview{session,source}=>return Ok(json!(self.reference_preview(&session,&source)?)),
            Command::EditPlanning{session,revision,edit}=>{
                if active.has_session(&session) {return Err("Finish or stop this response before changing its plan/context.".into());}
                return self.edit_planning(&session,revision,edit);
            },
            Command::Goal{session} => return Ok(json!(self.store.goal(&session)?)),
            Command::EditGoal{session,edit} => {
                if active.has_session(&session) { return Err("Stop this chat's response before changing the goal.".into()); }
                if self.store.workspace(&session)?.root.is_none(){return Err("Choose a project or temporary working chat for a goal.".into());}
                let limits=self.effective_settings(Some(&session))?.task;
                if matches!(edit,dolores_core::goal::GoalEdit::Resume{..}){
                    let inputs=self.store.task_inputs(&session)?;
                    if inputs.entries.iter().any(|v|matches!(v.state,dolores_core::harness_task::InputState::Pending|dolores_core::harness_task::InputState::Delivering)||(v.state==dolores_core::harness_task::InputState::Uncertain&&!v.inspected)){return Err("Inspect retained instructions and Resume queue first. User input takes priority.".into());}
                    if inputs.suspended||inputs.recovery_required {self.store.edit_task_inputs(&session,&dolores_core::harness_task::InputEdit::Resume{revision:inputs.revision})?;}
                }
                return Ok(json!(self.store.edit_goal(&session,&edit,limits)?));
            },
            Command::ComposerCommands { session } => return self.composer_commands(session.as_deref(), session.as_ref().is_some_and(|s| active.has_session(s))),
            Command::SaveComposerSkills { session, selections } => {
                let old = self.store.composer_skills(&session)?;
                if !selections.iter().all(|s|old.contains(s)) {
                    dolores_core::resolve_skill_selections(&self.available_skills(Some(&session))?,&selections)?;
                }
                self.store.save_composer_skills(&session, &selections)?;
                return Ok(json!(selections));
            },
            Command::TaskInputs { session } => return task_inputs::view(self.store.as_ref(), &session, &active),
            Command::SideConversation{session,request}=>return self.side_conversation_call(&session,request,&active),
            Command::ReviewFindings {session,request}=>return source_control::findings::local(self.store.as_ref(),&session,request),
            Command::EditTaskInputs { session, edit } => {
                if let dolores_core::harness_task::InputEdit::Enqueue{id,..} = &edit {
                    if !self.store.task_inputs(&session)?.entries.iter().any(|v|v.id==*id) {
                        dolores_core::resolve_skill_selections(&self.available_skills(Some(&session))?,&self.store.composer_skills(&session)?)?;
                    }
                }
                if matches!(edit,dolores_core::harness_task::InputEdit::Enqueue{..}|dolores_core::harness_task::InputEdit::Steer{..}) {
                    if let Some(id)=active.client_id(&session) {
                        if self.store.scheduled_for_run(&session,id)?.is_some() || self.store.runs(&session)?.first().is_some_and(|run|run.tools.iter().any(|name|matches!(name.as_str(),"desktop_control"|"inspect_desktop_capture"))) {
                            return Err("Queue and steering are available for ordinary chat tasks. Finish this scheduled or computer-use run first; your draft remains.".into());
                        }
                    }
                }
                if matches!(edit,dolores_core::harness_task::InputEdit::Resume{..}) && active.has_session(&session) {return Err("Wait for the stopped run to finish before resuming.".into());}
                if let (Some(conversation::Submission::Channel { binding, message }),dolores_core::harness_task::InputEdit::Enqueue{text,..})=(&submission,&edit) {
                    return Ok(json!(self.store.queue_channel_input(binding,message,text)?));
                }
                return task_inputs::edit(self.store.as_ref(), &session, edit, &active);
            },
            Command::ClosePreferences=>return Ok(json!(self.store.close_preferences()?)),
            Command::SaveClosePreferences {preferences}=>return Ok(json!(self.store.save_close_preferences(&preferences)?)),
            Command::BackgroundPolicy=>return Ok(json!(self.store.background_policy()?)),
            Command::SetBackgroundPolicy{enabled,revision}=>{if enabled && !cfg!(windows){return Err("Background scheduling is unavailable on this platform.".into());}return Ok(json!(self.store.set_background_policy(enabled,revision)?));},
            Command::CompanionState=>{drop(active);return self.companion_view();},
            Command::CompanionPolicy{policy,revision}=>{drop(active);return self.companion_policy(policy,revision);},
            Command::CompanionTick{session,busy}=>{drop(active);return self.companion_tick(session.as_deref(),busy);},
            Command::CompanionFeedback{id,action}=>{drop(active);return self.companion_feedback(&id,&action);},
            Command::Terminal {request} => {return self.terminal_call(request);},
            Command::Language {request} => {return self.language_call(request);},
            Command::LanguageEdits {session,request} => {
                let _worktree_pins=self.pin_worktree(&session)?;
                if !matches!(&request,editor::language_edits::Request::Preview{..}) && self.store.workspace(&session)?.root.is_some_and(|root|active.has_repo(std::path::Path::new(&root))) {return Err("Finish or stop the task in this project before applying language edits. Preview and buffers remain.".into());}
                drop(active);return self.language_edits_call(&session,request);
            },
            Command::Git {session,request} => {
                if matches!(&request,source_control::Request::Finding {operation} if matches!(operation.as_ref(),source_control::findings::Operation::Submit{..})) {
                    if let Some(id)=active.client_id(&session) {
                        if self.store.scheduled_for_run(&session,id)?.is_some() || self.store.runs(&session)?.first().is_some_and(|run|run.tools.iter().any(|name|matches!(name.as_str(),"desktop_control"|"inspect_desktop_capture"))) {
                            return Err("Queue and steering are available for ordinary chat tasks. Finish this scheduled or computer-use run first; saved findings remain.".into());
                        }
                    }
                }
                if let source_control::Request::Apply{repo,..}=&request {
                    if self.git.lock().map_err(|_|"Source Control is unavailable.")?.review_root(repo).is_some_and(|root|active.has_repo(&root)) {return Err("Finish or stop the task in this repository before its Git mutation. Review and drafts remain.".into());}
                }
                return self.git_call(&session,request);
            },
            Command::Editor {session,request} => return self.editor_call(&session,request),
            Command::ExperimentalPreferences => return self.experimental_view(),
            Command::SaveExperimentalPreferences { preferences } => return self.save_experimental(preferences),
            Command::NativeRepairs { session } => return self.native_repairs(session.as_deref()),
            Command::NativeStartupReady => return self.native_startup_ready(),
            Command::NativeUpdateReady => return Ok(json!({"ready":self.native_ready()?})),
            Command::DiscardNativeUpdate { token } => return self.discard_native(&token),
            Command::ModelDetails { preferences } => return Ok(json!(self.store.model_details(&preferences)?)),
            Command::SaveAppearance { theme } => {
                self.store.save_appearance(theme)?;
                return Ok(json!(theme));
            },
            Command::SavedDraft {session} => return Ok(json!(self.store.saved_draft(&session)?)),
            Command::SaveDraft {session,text} => {self.store.save_draft(&session,&text)?;return Ok(Value::Null);},
            Command::RunCheckpoint {session,run_id} => return checkpoints::view(self.store.as_ref(),&session,&run_id),
            Command::CheckpointDraft {session,run_id} => { if active.is_some() {return Err("Stop the current run before preparing recovery.".into());} return Ok(json!(checkpoints::resume_prompt(self.store.as_ref(),&session,&run_id,true)?)); },
            Command::TaskPermissions {session} => return self.permission_view(&session),
            Command::SetTaskPermissions {session,revision,policy} => {
                if active.is_some() && policy.mode != dolores_core::PermissionMode::Review { return Err("Stop the run before expanding or changing task access. Revoke remains available.".into()); }
                let view=self.set_permissions(&session,revision,policy)?;
                active.cancel_session(&session);
                return Ok(view);
            },
            Command::CodexSettings {session} => return self.codex_settings(session.as_deref()),
            Command::SaveCodexSettings {session,profile} => return self.save_codex_settings(session.as_deref(),profile),
            Command::WebSettings => return self.web_settings(),
            Command::ProjectKnowledge {session} => return self.project_knowledge(&session),
            Command::TrialSources {session} => return self.trial_sources(&session),
            Command::LearningState {session} => return self.learning_view(&session),
            Command::BrowserSetup {action} => return self.browser_setup_action(action),
            Command::BrowserPrerequisite {kind} => return browser::open_prerequisite(kind),
            Command::BrowserSettings => return self.browser_settings(),
            Command::DesktopRevoke { session } => {
                let result=self.desktop_revoke(&session)?;
                active.cancel_session(&session);
                return Ok(result);
            },
            Command::DesktopState { session } => return self.desktop_state(session.as_deref()),
            Command::DesktopPreview { session, capture } => return self.desktop_preview(&session,&capture),
            Command::BrowserCapture { capture } => return self.browser_capture(&capture),
            Command::ScopedSettings {session} => return self.settings_view(session.as_deref()),
            Command::Runs { session } => return Ok(json!(self.store.runs(&session)?)),
            Command::RunEvents { session, run_id } => return Ok(json!(self.store.run_events(&session,&run_id)?)),
            Command::RunEventsPage { session, run_id, after } => return Ok(json!(self.store.run_events_page(&session,&run_id,after)?)),
            Command::RunProgress {session,run_id,ordinal} => return self.store.run_progress(&session,&run_id,ordinal),
            Command::ReadTaskHistory {session,run_id,call_id,offset} => return self.store.read_task_history(&session,&run_id,Some(&call_id),0,offset),
            Command::Workspace {session} => return Ok(json!(self.store.workspace(&session)?)),
            Command::SessionsPage {cursor,newer} => return self.session_page(cursor,newer),
            Command::MessagesPage {session,cursor,newer} => return Ok(json!(self.store.messages_page(&session,cursor,newer,80)?)),
            Command::ChangesPage {session,cursor} => return self.changes_page(&session,cursor),
            Command::ChangeDetails {session,change_id} => return self.change_details(&session,change_id),
            Command::HarnessInventory { session } => return self.harness_inventory(session.as_deref()),
            Command::HarnessNavigation { query } => return introspection::source(&query.to_string(), None),
            Command::HarnessRepairs { session, repair_id, source } => return self.repair_view(&session, repair_id.as_deref(), source),
            Command::HarnessSource { source, start_line, line_count, checkout } => return introspection::source(&json!({"source":source,"startLine":start_line.unwrap_or(1),"lineCount":line_count.unwrap_or(60)}).to_string(), checkout.as_deref()),
            Command::DraftAttachments{session}=>return Ok(json!(self.store.draft_attachments(&session)?)),
            Command::AttachmentPreview{session,digest}=>return self.attachment_preview(&session,&digest),
            Command::Poll { id } => return Ok(json!(active.poll(id))),
            Command::ApproveTool { id, call_id, allow } => {
                let run = active
                    .get(id)
                    .ok_or("Tool request is no longer waiting.")?;
                let mut slot = run
                    .approvals
                    .lock()
                    .map_err(|_| "Tool approval is unavailable.")?;
                if slot
                    .as_ref()
                    .is_none_or(|pending| pending.call_id != call_id || !matches!(pending.reply, approval::PendingReply::Tool(_)))
                {
                    return Err("Tool request is no longer waiting.".into());
                }
                if run.cancel.is_cancelled() {
                    return Err(stopped());
                }
                slot.take()
                    .unwrap()
                    .reply
                    .approve(allow)?;
                return Ok(Value::Null);
            }
            Command::AnswerQuestion { id, call_id, answers } => {
                let run = active.get(id).ok_or("Question is no longer waiting.")?;
                if run.cancel.is_cancelled() { return Err(stopped()); }
                let mut slot = run.approvals.lock().map_err(|_| "Questions are unavailable.")?;
                let pending = slot.as_ref().filter(|p| p.call_id == call_id).ok_or("Question is no longer waiting.")?;
                if let approval::PendingReply::Question { questions, .. } = &pending.reply {
                    questions.validate_answers(&answers)?;
                } else { return Err("Question is no longer waiting.".into()); }
                if let approval::PendingReply::Question { reply, .. } = slot.take().unwrap().reply {
                    reply.send(answers).map_err(|_| "Question is no longer waiting.")?;
                }
                return Ok(Value::Null);
            }
            Command::Cancel { id } => {
                if let Some(run) = active.get(id) {
                    run.cancel.cancel();
                    if let Some(run_id)=active.input_run(id) {self.store.stop_conversation(run_id,self.conversation_epoch)?;}
                    if let Some(session)=&run.thread { self.store.suspend_task_inputs(session)?; }
                    self.clear_memory_review()?;
                    self.clear_summary_review()?;
                    self.clear_mcp_review()?;
                }
                return Ok(Value::Null);
            }
            Command::Shutdown => {
                self.plugin_management.lock().unwrap_or_else(|e|e.into_inner()).cancel();
                self.pause_history_capture();
                if let Ok(setup)=self.browser_setup.lock() {setup.cancel.cancel();}
                self.companion.stop();
                self.memory_maintenance.stop(true);
                self.languages.lock().map_err(|_| "Language state is unavailable.")?.stop_all()?;
                self.terminals.lock().map_err(|_| "Terminal state is unavailable.")?.stop_all()?;
                self.stop_git()?;
                self.stop_worktrees()?;
                self.keep_awake.lock().map_err(|_| "Keep-awake state is unavailable.")?.take();
                active.close();
                self.clear_revert()?;
                while let Some(run) = active.take() {
                    run.cancel.cancel();
                }
                self.clear_memory_review()?;
                self.clear_summary_review()?;
                self.clear_mcp_review()?;
                return Ok(Value::Null);
            }
            _ => {}
        }
        if active.is_some()
            && !matches!(
                &command,
                Command::Start { .. }
                    | Command::StartTaskInput { .. }
                    | Command::StartGoal { .. }
                    | Command::StartPlan { .. }
                    | Command::Bootstrap
                    | Command::CreateSession { .. }
                    | Command::OpenSession { .. }
                    | Command::Context { .. }
            )
        {
            return Err("Stop the current response first.".into());
        }
        let plan_execution = matches!(&command, Command::StartPlan { .. });
        let command = if let Command::StartPlan {
            session,
            revision,
            id,
        } = command
        {
            active.check_primary(id, Some(&session))?;
            let mut state = self.store.planning(&session)?;
            if state.revision != revision {
                return Err("Plan changed. Review the current revision before execution.".into());
            }
            let accepted = state
                .accepted
                .clone()
                .ok_or("Accept a concrete plan before execution.")?;
            planning::check_goal(self.store.as_ref(), &session, &state)?;
            // Validate before changing mode; Start remains subject to normal policy/admission.
            if !self.store.draft_attachments(&session)?.is_empty() {
                return Err("Send or remove draft attachments first. Your draft remains.".into());
            }
            state.planning = false;
            self.store.save_planning(&session, revision, &state)?;
            if accepted.goal.is_some() {
                let g = self
                    .store
                    .goal(&session)?
                    .ok_or("Accepted goal unavailable.")?;
                Command::StartGoal {
                    session,
                    revision: g.revision,
                    id,
                }
            } else {
                Command::Start{session:Some(session),id,input:format!("Execute the human-accepted plan revision {}. Preserve direct user instructions and existing access rules.\n{}",accepted.revision,accepted.text),workspace:None,desktop_handoff:false,desktop_capture:None,desktop_grant:None,desktop_reconciled:false,observation_model:None,resume_run:None,continuation:None}
            }
        } else {
            command
        };
        let (command, goal_start) = if let Command::StartGoal {
            session,
            revision,
            id,
        } = command
        {
            active.check_primary(id, Some(&session))?;
            let g = self
                .store
                .goal(&session)?
                .ok_or("Save an explicit goal before starting.")?;
            if g.revision != revision
                || g.state != dolores_core::goal::GoalState::Active
                || g.current_run.is_some()
            {
                return Err("Goal changed or paused. Inspect progress before Start/Resume.".into());
            }
            if !self.store.draft_attachments(&session)?.is_empty() {
                return Err(
                    "Send or remove draft attachments before starting a goal; your draft remains."
                        .into(),
                );
            }
            (
                Command::Start {
                    desktop_handoff: false,
                    desktop_capture: None,
                    desktop_grant: None,
                    desktop_reconciled: false,
                    observation_model: None,
                    resume_run: None,
                    continuation: None,
                    id,
                    session: Some(session),
                    input: g.prompt()?,
                    workspace: None,
                },
                Some(g),
            )
        } else {
            (command, None)
        };
        let (command, queued_input) = if let Command::StartTaskInput { session, id } = command {
            active.check_primary(id, Some(&session))?;
            let input = task_inputs::next(self.store.as_ref(), &session)?;
            (
                Command::Start {
                    desktop_handoff: false,
                    desktop_capture: None,
                    desktop_grant: None,
                    desktop_reconciled: false,
                    observation_model: None,
                    resume_run: None,
                    continuation: None,
                    id,
                    session: Some(session),
                    input: input.text.clone(),
                    workspace: None,
                },
                Some(input),
            )
        } else {
            (command, None)
        };
        let submission = if let Some(origin) = queued_input
            .as_ref()
            .and_then(|input| input.origin.as_ref())
        {
            let binding = self.resolve_conversation_binding(&origin.binding, origin.revision)?;
            if binding.source(origin.message.clone()) != origin.source {
                return Err("Queued message no longer matches its verified source.".into());
            }
            Some(conversation::Submission::Channel {
                binding,
                message: origin.message.clone(),
            })
        } else {
            submission
        };
        match command {
            Command::ReviewNativeUpdate {
                session,
                build_id,
                restore,
            } => self.review_native(&session, &build_id, restore),
            Command::ApplyNativeUpdate { token } => self.apply_native(&token),
            Command::SetModelDetails {
                preferences,
                expected,
                details,
            } => {
                let _runtime = self.runtime.enter();
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .update_model_details(preferences, expected, details.clone())?;
                Ok(json!(details))
            }
            Command::CheckImageSupport {
                id,
                model,
                session,
                run_id,
            } => self.check_image_support(&mut active, id, model, session, run_id),
            Command::DesktopGrant {
                session,
                capture,
                automatic,
                consent,
            } => self.desktop_grant(&session, &capture, automatic, consent),
            Command::GenerateMod {
                id,
                session,
                revision,
                model,
            } => self.generate_mod(&mut active, id, session, revision, model),
            Command::SetModPolicy {
                session,
                revision,
                automatic,
            } => self.mod_policy(&session, revision, automatic),
            Command::ModState { session, category } => self.mod_view(&session, category),
            Command::TestMod {
                session,
                revision,
                manifest,
                source,
            } => self.test_mod(&session, revision, manifest, source),
            Command::ActivateMod {
                session,
                revision,
                identity,
            } => self.activate_mod(&session, revision, &identity),
            Command::RestoreMod { session, revision } => self.restore_mod(&session, revision),
            Command::SaveScopedSettings {
                session,
                scope,
                revision,
                patch,
            } => self.save_settings(session.as_deref(), scope, revision, patch),
            Command::SaveTaskFeedback { session, draft } => {
                Ok(json!(self.store.save_task_feedback(&session, &draft)?))
            }
            Command::ComparisonSources { session } => self.comparison_sources(&session),
            Command::ComparisonsPage { session, cursor } => {
                Ok(json!(self.store.comparisons_page(&session, cursor)?))
            }
            Command::Comparison {
                session,
                comparison_id,
            } => self.comparison_report(&session, comparison_id),
            Command::DeleteComparison {
                session,
                comparison_id,
                revision,
            } => {
                self.store
                    .delete_comparison(&session, comparison_id, revision)?;
                Ok(Value::Null)
            }
            Command::StartComparison {
                id,
                session,
                draft,
                settings,
            } => self.start_comparison(&mut active, id, session, draft, settings),
            Command::CodexSettings { session } => self.codex_settings(session.as_deref()),
            Command::SaveCodexSettings { session, profile } => {
                self.save_codex_settings(session.as_deref(), profile)
            }
            Command::WebSettings => self.web_settings(),
            Command::LearningState { session } => self.learning_view(&session),
            Command::SetLearningPolicy {
                session,
                revision,
                enabled,
                automatic,
                paused,
            } => self.learning_policy(&session, revision, enabled, automatic, paused),
            Command::CreateCheckWorkflow {
                session,
                command_text,
            } => self.create_check_workflow(&session, &command_text),
            Command::ReflectLatest { id, session } => {
                self.start_reflection(&mut active, id, session)
            }
            Command::ApproveLearning {
                session,
                revision,
                event,
            } => self.approve_learning(&session, revision, &event),
            Command::RestoreLearning {
                session,
                revision,
                event,
            } => self.restore_learning(&session, revision, &event),
            Command::TrialSources { session } => self.trial_sources(&session),
            Command::StartToolTrial {
                id,
                session,
                name,
                revision,
                text,
            } => self.start_trial(&mut active, id, session, name, revision, text),
            Command::ProjectKnowledge { session } => self.project_knowledge(&session),
            Command::SetKnowledgePolicy {
                session,
                revision,
                learning,
                share_feedback,
            } => self.knowledge_policy(&session, revision, learning, share_feedback),
            Command::SaveKnowledgeFact {
                session,
                revision,
                id,
                title,
                text,
                kind,
                enabled,
                inferred,
            } => self.write_fact(
                &session,
                revision,
                knowledge::FactInput {
                    id,
                    title,
                    text,
                    kind,
                    enabled,
                    inferred,
                },
            ),
            Command::BrowserSettings => self.browser_settings(),
            Command::DesktopState { session } => self.desktop_state(session.as_deref()),
            Command::DesktopPreview { session, capture } => {
                self.desktop_preview(&session, &capture)
            }
            Command::DesktopObserve {
                id,
                session,
                target,
            } => self.start_observation(&mut active, id, session, target),
            Command::DesktopRemove { session, capture } => self.desktop_remove(&session, &capture),
            Command::BrowserCapture { capture } => self.browser_capture(&capture),
            Command::SaveWebSettings {
                revision,
                enabled,
                provider,
                endpoint,
                api_key,
                clear_key,
            } => self.save_web_settings(revision, enabled, provider, endpoint, api_key, clear_key),
            Command::McpSettings { session } => self.mcp_settings(&session),
            Command::InspectMcp {
                id,
                session,
                launch,
                credentials,
                connection_id,
            } => self.inspect_mcp(&mut active, id, session, connection_id, launch, credentials),
            Command::EnableMcp {
                session,
                token,
                names,
            } => self.enable_mcp(&session, &token, names),
            Command::InspectRemoteMcp {
                id,
                session,
                remote,
                connection_id,
                authentication,
            } => self.inspect_remote_mcp(
                &mut active,
                id,
                session,
                connection_id,
                remote,
                authentication,
            ),
            Command::DisableMcp {
                session,
                connection_id,
                revision,
            } => self.mutate_mcp(&session, &connection_id, revision, false),
            Command::ForgetMcp {
                session,
                connection_id,
                revision,
            } => self.mutate_mcp(&session, &connection_id, revision, true),
            Command::DiscardMcpReview { token } => self.discard_mcp_review(&token),
            Command::ReviewSkillExamples { session, scope } => {
                self.review_skill_examples(&session, scope)
            }
            Command::GenerateSkillDraft {
                id,
                session,
                token,
                message_ids,
                settings,
            } => self.generate_skill_draft(&mut active, id, session, token, message_ids, settings),
            Command::EvaluateSkillDraft {
                id,
                session,
                token,
                draft,
                trials,
            } => self.evaluate_skill_draft(&mut active, id, session, token, draft, trials),
            Command::PromoteSkillDraft { session, token } => {
                self.promote_skill_draft(&session, &token)
            }
            Command::DiscardSkillDraft { token } => self.discard_skill_draft(&token),
            Command::ReviewSummary { session } => self.review_summary(&session),
            Command::ProjectSkills { session, scope } => self.scoped_skills(&session, scope),
            Command::ReviewSkillText {
                session,
                scope,
                name,
                text,
            } => self.review_skill_text(&session, scope, &name, text),
            Command::ReviewSkill {
                session,
                name,
                version,
                scope,
            } => self.review_scoped_skill(&session, &name, version, scope),
            Command::ActivateSkill { session, token } => self.activate_skill(&session, &token),
            Command::SetSkillEnabled {
                session,
                scope,
                name,
                enabled,
            } => self.set_skill_enabled(&session, &name, scope, enabled),
            Command::SaveSkillText {
                session,
                scope,
                name,
                text,
            } => {
                let inspected = self.review_skill_text(&session, scope, &name, text)?;
                self.activate_skill(
                    &session,
                    inspected["token"]
                        .as_str()
                        .ok_or("Skill could not be saved.")?,
                )
            }
            Command::ExportSkill {
                session,
                token,
                path,
            } => self.export_skill(&session, &token, &path),
            Command::DisableSkill {
                session,
                name,
                revision,
                scope,
            } => self.mutate_scoped_skill(&session, &name, revision, false, scope),
            Command::ForgetSkill {
                session,
                name,
                revision,
                scope,
            } => self.mutate_scoped_skill(&session, &name, revision, true, scope),
            Command::CancelSkillReview { token } => self.cancel_skill_review(&token),
            Command::GenerateSummary { id, session, token } => {
                self.generate_summary(&mut active, id, session, token)
            }
            Command::SaveSummary {
                session,
                token,
                text,
            } => self.save_summary(&session, &token, &text),
            Command::CorrectSummary {
                session,
                revision,
                text,
            } => self.correct_summary(&session, revision, &text),
            Command::DeleteSummary { session, revision } => self.delete_summary(&session, revision),
            Command::DiscardSummaryReview { token } => self.discard_summary_review(&token),
            Command::ReviewMemorySources { session } => self.review_memory_sources(&session),
            Command::SuggestMemories {
                id,
                session,
                token,
                message_ids,
            } => self.suggest_memories(&mut active, id, session, token, message_ids),
            Command::SaveMemorySuggestion {
                session,
                token,
                index,
                scope,
                input,
            } => self.save_memory_suggestion(&session, &token, index, scope, input),
            Command::DiscardMemoryReview { token } => self.discard_memory_review(&token),
            Command::Memories { session } => self.memories(session.as_deref()),
            Command::MemoryEvidence {
                session,
                id,
                revision,
            } => self.memory_evidence(session.as_deref(), &id, revision),
            Command::SetAutomaticMemory { enabled, revision } => {
                let policy = self.store.set_automatic_memory_policy(enabled, revision)?;
                self.memory_maintenance.stop(false);
                Ok(json!(policy))
            }
            Command::SaveMemory {
                session,
                scope,
                input,
            } => self.save_memory(session.as_deref(), scope, input),
            Command::DeleteMemory {
                session,
                scope,
                id,
                revision,
            } => self.delete_memory(session.as_deref(), scope, &id, revision),
            Command::ReviewInstructions { session } => self.review_instructions(&session),
            Command::EnableInstructions { session, token } => {
                self.enable_instructions(&session, &token)
            }
            Command::DisableInstructions { session } => self.disable_instructions(&session),
            Command::CancelInstructionReview { token } => self.cancel_instruction_review(&token),
            Command::ChangesPage { session, cursor } => self.changes_page(&session, cursor),
            Command::ChangeDetails { session, change_id } => {
                self.change_details(&session, change_id)
            }
            Command::PreviewRevert { session, change_id } => {
                self.preview_revert(&session, change_id)
            }
            Command::ApplyRevert { session, token } => self.apply_revert(&session, &token),
            Command::CancelRevert { token } => self.cancel_revert(&token),
            Command::Bootstrap => {
                let connection = self
                    .connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?;
                let page = self.session_page(None, false)?;
                Ok(
                    json!({"nativeStartup":self.native_startup.is_some(),"appearance":self.store.appearance()?,"reduceMotion":self.store.experimental_preferences().map(|p|p.reduce_motion).unwrap_or(true),"durableDrafts":true,"taskSegments":true,"sideConversations":true,"promptBranches":true,"historySearch":true,"historyImport":true,"attention":true,"instructionQueue":true,"commandPicker":true,"commandSessions":cfg!(windows),"worktrees":cfg!(windows),"goals":true,"planning":true,"attachments":true,"imageModels":self.store.image_models(&self.store.preferences()?.base_url)?,"sessions":page["items"],"sessionPage":page,"projects":self.store.projects()?,"preferences":self.store.preferences()?,"requestSettings":self.store.effective_request_settings(&self.store.preferences()?)?,"defaultRequestSettings":self.store.request_settings()?,"modelRequestSettings":self.store.model_request_settings(&self.store.preferences()?.base_url)?,"enabledModels":connection.model_choices()?,"modelContexts":connection.model_contexts()?,"configured":connection.provider.is_some(),"rememberConnection":connection.remembered,"hasSavedKey":connection.has_key,"connectionWarning":connection.warning,"plugins":[self.store.descriptor(), connection.descriptor()]}),
                )
            }
            Command::OpenSession {
                kind,
                path,
                excluded,
            } => self.open_working_session(kind, path, &excluded),
            Command::CreateSession { kind, path } => self.create_working_session(kind, path),
            Command::Workspace { session } => Ok(json!(self.store.workspace(&session)?)),
            Command::SessionsPage { cursor, newer } => self.session_page(cursor, newer),
            Command::MessagesPage {
                session,
                cursor,
                newer,
            } => Ok(json!(self
                .store
                .messages_page(&session, cursor, newer, 80)?)),
            Command::Export {
                session,
                path,
                format,
            } => Ok(
                json!({"messageCount": export::save(self.store.as_ref(), &session, &path, format)?}),
            ),
            Command::Messages { session } => Ok(json!(self.store.messages(&session)?)),
            Command::Context {
                session,
                input,
                tools,
            } => {
                let effective = self.effective_settings(session.as_deref())?;
                let compatibility = self.codex_snapshot(session.as_deref())?;
                let guidance = if compatibility.owns_project_guidance() {
                    None
                } else {
                    instructions::effective_instructions(self.store.as_ref(), session.as_deref())?
                };
                let memories = memory::recall_for_session(self.store.as_ref(), session.as_deref())?;
                let skills = self.available_skills(session.as_deref())?;
                let tools = match session.as_ref() {
                    Some(id) => self.store.workspace(id)?.root.is_some(),
                    None => tools,
                };
                let mcp = if tools {
                    session
                        .as_ref()
                        .map(|id| self.store.workspace(id))
                        .transpose()?
                        .and_then(|w| w.root)
                        .map(|root| self.store.mcp_connections(&root))
                        .transpose()?
                        .unwrap_or_default()
                } else {
                    vec![]
                };
                let (history, count, session_summary) = match session {
                    Some(ref session) => self.store.summary_context_history_bytes(
                        session,
                        dolores_core::model_context_bytes(
                            Some(effective.context_window_tokens),
                            effective.request,
                        )?,
                    )?,
                    None => (vec![], Some(0), None),
                };
                let human_tools = session.is_some();
                let mut messages = dolores_core::prepare_behavior_context(
                    dolores_core::preview_context_with_allowance(
                        history,
                        &input,
                        dolores_core::model_context_bytes(
                            Some(effective.context_window_tokens),
                            effective.request,
                        )?,
                    )?,
                    effective.interaction,
                )?;
                if human_tools {
                    scheduling::prepare_human_context(&mut messages);
                }
                let messages = if tools || human_tools {
                    dolores_core::prepare_permission_context(
                        dolores_core::prepare_agent_context_with_budget(messages, effective.task)?,
                        &effective.permissions,
                    )?
                } else {
                    messages
                };
                let mut messages =
                    dolores_core::prepare_instruction_context(messages, guidance.as_ref())?;
                compatibility.context(&mut messages);
                let (messages, skill_sources) = dolores_core::prepare_selected_skill_context(
                    messages,
                    &skills,
                    &session
                        .as_deref()
                        .map(|s| self.store.composer_skills(s))
                        .transpose()?
                        .unwrap_or_default(),
                )?;
                let knowledge_facts = session
                    .as_deref()
                    .map(|s| knowledge::facts(self.store.as_ref(), s))
                    .transpose()?
                    .unwrap_or_default();
                let messages = dolores_core::knowledge_context(messages, &knowledge_facts)?;
                let mut messages =
                    dolores_core::prepare_summary_context(messages, session_summary.as_ref())?;
                if human_tools {
                    scheduling::prepare_default_context(&mut messages);
                }
                let mut specs = if tools {
                    dolores_tools_fs::folder_tool_specs()
                } else {
                    vec![]
                };
                if self
                    .workspace_directory
                    .as_ref()
                    .and_then(|p| p.parent())
                    .is_some()
                    && dolores_core::effective_skills(&skills)
                        .iter()
                        .any(|s| s.current().package.is_some())
                {
                    specs.push(skill_packages::resources::spec());
                }
                if tools {
                    specs.push(task_history::spec());
                    if guidance.is_some() {
                        specs.push(scoped_guidance::spec());
                    }
                    let root = session
                        .as_deref()
                        .map(|id| self.store.workspace(id))
                        .transpose()?
                        .and_then(|w| w.root);
                    specs.push(
                        root.as_deref()
                            .map(|p| {
                                dolores_tools_command::command_spec_for(std::path::Path::new(p))
                            })
                            .unwrap_or_else(dolores_tools_command::command_spec),
                    );
                    if cfg!(windows) {
                        specs.push(dolores_tools_command::sessions::session_spec());
                    }
                    specs.extend(dolores_tools_web::specs(&self.store.web_configuration()?));
                    if self.browser_runtime().is_ok() {
                        specs.push(dolores_tools_browser::spec());
                    }
                    for connection in &mcp {
                        specs.extend(connection.specs());
                    }
                    specs.push(subagents::spec());
                    specs.push(introspection::spec());
                    if self
                        .workspace_directory
                        .as_ref()
                        .and_then(|p| p.parent())
                        .is_some()
                    {
                        specs.push(harness_repair::spec());
                        specs.push(repair_evaluation::spec());
                        if cfg!(windows) {
                            specs.push(native_build::spec());
                        }
                    }
                    if desktop::helper().is_ok() {
                        specs.push(dolores_core::ToolPlugin::spec(
                            &desktop_access::RequestAccess,
                        ));
                        specs.push(computer::spec());
                    }
                }
                if let Some(id) = session.as_ref() {
                    specs.push(questions::spec());
                    specs.push(dolores_core::ToolPlugin::spec(
                        &scheduling::ScheduleTool::new(
                            self.store.clone(),
                            id.clone(),
                            input.clone(),
                            effective.clone(),
                        )?
                        .with_skills_directory(self.global_skills_directory.clone()),
                    ));
                    specs.push(dolores_core::ToolPlugin::spec(
                        &scheduled_edits::ManageTool::new(
                            self.store.clone(),
                            id.clone(),
                            input.clone(),
                        )
                        .with_skills_directory(self.global_skills_directory.clone()),
                    ));
                }
                let planning_state = session
                    .as_deref()
                    .map(|s| self.store.planning(s))
                    .transpose()?
                    .unwrap_or_default();
                if let Some(s) = session.as_deref() {
                    planning::check_goal(self.store.as_ref(), s, &planning_state)?;
                }
                dolores_core::planning::filter_specs(&mut specs, &planning_state);
                let messages = dolores_core::planning::prepare(messages, &planning_state)?;
                let branch = session
                    .as_deref()
                    .map(|s| self.store.prompt_branch(s))
                    .transpose()?
                    .flatten();
                let messages = dolores_core::prompt_branches::prepare(
                    messages,
                    branch.as_ref().map(|b| &b.origin),
                )?;
                let preferences = self.store.preferences()?;
                let specs = dolores_core::initial_tool_specs(&specs);
                let messages = dolores_core::prepare_external_tool_context(messages, &specs)?;
                let messages = if !specs.is_empty() {
                    dolores_core::prepare_response_context(messages, effective.request)?
                } else {
                    messages
                };
                let window = self
                    .store
                    .model_contexts(&preferences.base_url)?
                    .get(&preferences.model)
                    .copied()
                    .flatten();
                let messages = if let Some(session) = session.as_deref() {
                    attachments::prepare_text(self.store.as_ref(), session, messages)?
                } else {
                    messages
                };
                let (mut messages, mut memory_context) = memory::prepare_recall(
                    messages,
                    memories.clone(),
                    &specs,
                    Some(window.unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS)),
                    effective.request,
                )?;
                if let Some(session) = session.as_deref() {
                    memory::recall_image(
                        self.store.as_ref(),
                        session,
                        &mut messages,
                        &mut memory_context,
                        &specs,
                        Some(window.unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS)),
                        effective.request,
                        &preferences.model,
                    )?;
                }
                let (messages, tokens) = dolores_core::prepare_token_context(
                    messages,
                    &specs,
                    Some(window.unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS)),
                    effective.request,
                )?;
                let mut summary = ContextSummary::from_messages(&messages, count);
                summary.tokens = Some(tokens);
                summary.instructions = guidance.map(|g| g.provenance);
                summary.skills = skill_sources;
                summary.memory = memory_context;
                summary.knowledge = knowledge_facts;
                dolores_core::account_summary(&mut summary, session_summary.as_ref());
                let mut report = json!(summary);
                report["messages"] = json!(messages);
                report["tools"] = json!(specs);
                report["model"] = json!(preferences.model);
                report["effectiveSettings"] = json!(effective);
                let used: Vec<_> = summary
                    .memory
                    .iter()
                    .flat_map(|c| &c.used)
                    .filter_map(|s| {
                        memories
                            .iter()
                            .find(|m| m.id == s.id && m.revision == s.revision)
                    })
                    .collect();
                report["memoryEntries"] = json!(used);
                report["sessionSummary"] = json!(session_summary);
                report["skillEntries"] = json!(dolores_core::effective_skills(&skills)
                    .into_iter()
                    .filter(|s| summary
                        .skills
                        .iter()
                        .any(|source| source.name == s.name && source.scope == s.scope))
                    .map(|s| {
                        let mut value = json!(s.current());
                        if s.scope == dolores_core::SkillScope::Global {
                            value["scope"] = json!(s.scope);
                        }
                        value
                    })
                    .collect::<Vec<_>>());
                Ok(report)
            }
            Command::ForkSession { session, through } => {
                let fork = self.store.fork_session(
                    &session,
                    through,
                    &uuid::Uuid::new_v4().to_string(),
                )?;
                Ok(
                    json!({"session":fork,"workspace":self.store.workspace(&fork.id)?,"sharedFolder":true}),
                )
            }
            Command::SetAutoCompact { session, enabled } => {
                self.store.set_auto_compact(&session, enabled)?;
                Ok(Value::Null)
            }
            Command::AttachFile { session, path } => self.attach_file(&session, &path),
            Command::RemoveAttachment { session, digest } => {
                self.store.remove_attachment(&session, &digest)?;
                Ok(json!(self.store.draft_attachments(&session)?))
            }
            Command::ExportAttachments { session, directory } => {
                self.export_attachments(&session, &directory)
            }
            Command::CleanupAttachments => Ok(json!({"removed":self.store.cleanup_attachments()?})),
            Command::SetImageModels { models } => {
                let p = self.store.preferences()?;
                let enabled = self
                    .connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .model_choices()?;
                if models.iter().any(|m| !enabled.contains(m)) {
                    return Err(
                        "Image input must refer to enabled models. Refresh model configuration."
                            .into(),
                    );
                }
                self.store.save_image_models(&p.base_url, &models)?;
                Ok(Value::Null)
            }
            Command::Delete { session } => {
                self.clear_revert()?;
                self.clear_memory_review()?;
                self.clear_summary_review()?;
                self.store.delete(&session)?;
                self.command_sessions.remove_task(&session);
                Ok(Value::Null)
            }
            Command::SetRequestSettings { settings } => {
                let _runtime = self.runtime.enter();
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .update_request_settings(settings)?;
                Ok(Value::Null)
            }
            Command::SetModelRequestSettings {
                preferences,
                settings,
            } => {
                let _runtime = self.runtime.enter();
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .update_model_request_settings(preferences, settings)?;
                let preferences = self.store.preferences()?;
                Ok(
                    json!({"requestSettings":self.store.effective_request_settings(&preferences)?,"modelRequestSettings":self.store.model_request_settings(&preferences.base_url)?}),
                )
            }
            Command::Configure {
                preferences,
                api_key,
                remember,
                enabled_models,
                model_contexts,
            } => {
                let _runtime = self.runtime.enter();
                let mut connection = self
                    .connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?;
                if model_contexts.is_some() {
                    connection.configure_model_contexts(
                        preferences,
                        api_key,
                        remember,
                        enabled_models,
                        model_contexts,
                    )?;
                } else if enabled_models.is_some() {
                    connection.configure_models(preferences, api_key, remember, enabled_models)?;
                } else {
                    connection.configure(preferences, api_key, remember)?;
                }
                Ok(Value::Null)
            }
            Command::ListModels { base_url, api_key } => {
                let connection = self
                    .connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?;
                Ok(json!(self
                    .runtime
                    .block_on(connection.list_models(base_url, api_key))?))
            }
            Command::CheckModelTools { id, preferences } => {
                let _entered = self.runtime.enter();
                let provider = self
                    .connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .enabled_provider(&preferences, Default::default())
                    .map_err(|_| "Reconnect and select an enabled model. No check was sent.")?;
                let cancel = CancellationToken::new();
                let (output, events) = mpsc::channel(1);
                active.reserve(Run {
                    id,
                    thread: None,
                    cancel: cancel.clone(),
                    events,
                    approvals: Arc::new(Mutex::new(None)),
                })?;
                self.runtime.spawn(async move {
                    let result = provider.check_coding_tools(cancel.clone()).await;
                    let event = if cancel.is_cancelled() {
                        json!({"type":"done","id":id,"error":"Check stopped. Tool support remains unconfirmed."})
                    } else {
                        json!({"type":"done","id":id,"compatible":result.is_ok(),"error":result.err()})
                    };
                    let _ = output.try_send(event);
                });
                Ok(Value::Null)
            }
            Command::SelectModel { model } => {
                let _entered = self.runtime.enter();
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .select_model(model)?;
                Ok(Value::Null)
            }
            Command::RemoveModel { preferences } => {
                let _entered = self.runtime.enter();
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .remove_model(preferences)?;
                Ok(Value::Null)
            }
            Command::RecoverConnection => {
                let _runtime = self.runtime.enter();
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .recover()?;
                Ok(Value::Null)
            }
            Command::ForgetConnection => {
                self.connection
                    .lock()
                    .map_err(|_| "Connection unavailable.")?
                    .forget()?;
                Ok(Value::Null)
            }
            Command::Start {
                desktop_handoff,
                desktop_capture,
                desktop_grant,
                desktop_reconciled,
                observation_model,
                resume_run,
                continuation,
                id,
                session,
                input,
                workspace,
            } => self.start_conversation(
                &mut active,
                conversation::Start {
                    desktop_handoff,
                    desktop_capture,
                    desktop_grant,
                    desktop_reconciled,
                    observation_model,
                    resume_run,
                    continuation,
                    id,
                    session,
                    input,
                    workspace,
                },
                queued_input,
                goal_start,
                plan_execution,
                submission,
            ),
            _ => unreachable!(),
        }
    }
}
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| "Local storage task failed.".to_string())?
}

fn stopped() -> String {
    "Response stopped. Your message was not saved.".into()
}
async fn forward(
    output: &mpsc::Sender<Value>,
    event: Value,
    cancel: &CancellationToken,
) -> Result<(), String> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(stopped()),
        result = output.send(event) => result.map_err(|_| "Conversation window closed.".into()),
    }
}
fn initialize() -> Result<Arc<Engine>, String> {
    let directory = match std::env::var_os("DOLORES_DATA_DIR") {
        Some(value) => {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err("DOLORES_DATA_DIR must be absolute.".into());
            }
            path
        }
        None => directories::BaseDirs::new()
            .ok_or("No application data directory.")?
            .data_dir()
            .join("dev.dolores.desktop"),
    };
    std::fs::create_dir_all(&directory).map_err(|_| "Could not create the data directory.")?;
    let data_lock = run_journal::lock_directory(&directory)?;
    let native_startup = native_update::preflight(&directory)?;
    let credentials = Arc::new(dolores_credentials::OsCredentialStore::new(&directory)?);
    let mut engine = Engine::new(
        Arc::new(SqliteStore::open(&directory.join("dolores.db"))?),
        credentials,
    )?;
    if native_startup.is_none() {
        engine.store.interrupt_runs()?;
    }
    engine.native_startup = native_startup;
    engine.data_lock = Some(data_lock);
    engine.restore_keep_awake();
    engine.workspace_directory = Some(directory.join("workspaces"));
    engine.codex_compatibility = codex_compat::Settings::open(&directory)?;
    #[cfg(windows)]
    {
        engine.dsh_runtime = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|directory| directory.join("dsh-runtime")));
    }
    #[cfg(windows)]
    match dolores_tools_command::isolation::Host::open(&directory.join("isolation")) {
        Ok(host) => {
            *engine
                .isolation_error
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = host.recover().err();
            engine.isolation_host = Some(host);
        }
        Err(error) => {
            *engine
                .isolation_error
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(error)
        }
    }
    engine.global_skills_directory = Some(match std::env::var_os("DOLORES_GLOBAL_SKILLS_DIR") {
        Some(value) => {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err("DOLORES_GLOBAL_SKILLS_DIR must be absolute.".into());
            }
            path
        }
        None => directories::BaseDirs::new()
            .ok_or("No user home directory.")?
            .home_dir()
            .join(".agents")
            .join("skills"),
    });
    Ok(Arc::new(engine))
}
fn reply(input: &[u8]) -> Value {
    let result = serde_json::from_slice::<Command>(input)
        .map_err(|_| "Invalid bridge request.".to_string())
        .and_then(|command| {
            if input.len() > 128 * 1024
                && !matches!(&command, Command::Editor { .. })
                && !(input.len() <= 6 * dolores_core::MAX_SKILL_BYTES + 4096
                    && matches!(
                        &command,
                        Command::SaveSkillText { .. } | Command::ReviewSkillText { .. }
                    ))
                && !(input.len() <= 5 * 1024 * 1024
                    && matches!(&command, Command::LanguageEdits { .. }))
            {
                return Err("Invalid bridge request size.".into());
            }
            match ENGINE.get_or_init(initialize) {
                #[cfg(windows)]
                Ok(engine) => engine.call_with_dsh(command),
                #[cfg(not(windows))]
                Ok(engine) => engine.call(command),
                Err(error) => Err(error.clone()),
            }
        });
    match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    }
}

/// Returns an owned, NUL-terminated UTF-8 JSON envelope; free exactly once.
/// # Safety
/// `input` must point to `length` readable bytes for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn dolores_call(input: *const u8, length: usize) -> *mut c_char {
    let value = std::panic::catch_unwind(|| {
        if input.is_null() || length > 8 * 1024 * 1024 {
            return json!({"ok":false,"error":"Invalid bridge request size."});
        }
        // SAFETY: caller provides a live input allocation, validated size above.
        reply(unsafe { std::slice::from_raw_parts(input, length) })
    })
    .unwrap_or_else(|_| json!({"ok":false,"error":"Native bridge failed."}));
    CString::new(value.to_string())
        .expect("JSON has no literal NUL")
        .into_raw()
}
/// # Safety
/// `value` must be a live pointer returned by `dolores_call`, freed only once.
#[no_mangle]
pub unsafe extern "C" fn dolores_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_sharing_commands_keep_camel_case_handoff_fields() {
        let command: Command = serde_json::from_value(json!({
            "command":"checkImageSupport", "id":1, "model":"fixture", "runId":"parent"
        }))
        .unwrap();
        assert!(
            matches!(command, Command::CheckImageSupport { run_id: Some(id), .. } if id == "parent")
        );
        let command: Command = serde_json::from_value(json!({
            "command":"start", "id":2, "input":"original goal", "desktopHandoff":true
        }))
        .unwrap();
        assert!(matches!(
            command,
            Command::Start {
                desktop_handoff: true,
                ..
            }
        ));
    }
    use async_trait::async_trait;
    use dolores_core::{Message, PluginDescriptor};
    struct Fixture {
        hang: bool,
        fail: bool,
    }
    // Separates provider startup from delivery; the old test raced two equal
    // real-time deadlines because Fixture uses the legacy host fallback.
    struct DeadlineFixture {
        fixture: Fixture,
        manages_inactivity: bool,
    }
    #[async_trait]
    impl ModelProvider for DeadlineFixture {
        fn descriptor(&self) -> PluginDescriptor {
            self.fixture.descriptor()
        }
        fn manages_stream_inactivity(&self) -> bool {
            self.manages_inactivity
        }
        async fn stream(
            &self,
            messages: Vec<Message>,
            output: mpsc::Sender<String>,
            cancel: CancellationToken,
        ) -> Result<(), String> {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            self.fixture.stream(messages, output, cancel).await
        }
    }
    struct CapturingBudgetFixture(Mutex<Vec<Message>>);
    #[async_trait]
    impl ModelProvider for CapturingBudgetFixture {
        async fn stream_tool_turn(
            &self,
            messages: &[dolores_core::AgentMessage],
            _: &[dolores_core::ToolSpec],
            output: mpsc::Sender<String>,
            cancel: CancellationToken,
        ) -> Result<dolores_core::AgentTurn, String> {
            let messages = messages
                .iter()
                .map(|m| Message {
                    parts: m.parts.clone(),
                    content: m.content.clone(),
                    role: serde_json::from_value(json!(m.role)).unwrap(),
                })
                .collect();
            self.stream(messages, output, cancel).await?;
            Ok(dolores_core::AgentTurn {
                content: "Complete reply".into(),
                calls: vec![],
                usage: None,
                output_limit: false,
            })
        }
        fn descriptor(&self) -> PluginDescriptor {
            PluginDescriptor {
                id: "budget",
                kind: "provider",
                api_version: 1,
            }
        }
        fn context_window_tokens(&self) -> Option<u32> {
            Some(32768)
        }
        fn request_settings(&self) -> Option<RequestSettings> {
            Some(RequestSettings {
                max_output_tokens: Some(128),
                ..Default::default()
            })
        }
        async fn stream(
            &self,
            messages: Vec<Message>,
            output: mpsc::Sender<String>,
            _: CancellationToken,
        ) -> Result<(), String> {
            *self.0.lock().unwrap() = messages;
            output
                .send("Complete reply".into())
                .await
                .map_err(|_| "closed".into())
        }
    }
    #[test]
    fn fitting_token_preview_matches_sent_history_and_saved_snapshot_without_mutating_old_turns() {
        let store = Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap());
        let engine = Engine::new(
            store.clone(),
            Arc::new(connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        let preferences = ConnectionPreferences {
            base_url: "http://localhost/v1".into(),
            model: "budget".into(),
        };
        store
            .save_connection_model_contexts(
                &preferences,
                None,
                &["budget".into()],
                &dolores_core::ModelContexts::from([("budget".into(), Some(32768))]),
            )
            .unwrap();
        store
            .save_request_settings(&RequestSettings {
                max_output_tokens: Some(128),
                ..Default::default()
            })
            .unwrap();
        store.create("side").unwrap();
        for n in 0..10 {
            if n == 9 {
                let metadata = TurnMetadata {
                    model: "budget".into(),
                    usage: None,
                    context: ContextSummary::from_messages(&[], None),
                    request_settings: None,
                    paused: None,
                    agent: Some(serde_json::from_value(json!({
                        "modelCalls":2,"usageByCall":[],"steps":[],"thinking":[],
                        "tools":[{"callId":"public-check","name":"run_command",
                            "target":"public-notebook","status":"completed",
                            "command":{"program":"python","args":["check.py"]},
                            "content":"{\"reason\":\"completed\",\"exitCode\":0,\"stdout\":\"CHECK OK\"}"}]
                    })).unwrap()),
                };
                store
                    .commit_turn_metadata(
                        "side",
                        &format!("{n}{}", "x".repeat(4000)),
                        &"a".repeat(4000),
                        &metadata,
                    )
                    .unwrap();
            } else {
                store
                    .commit_turn(
                        "side",
                        &format!("{n}{}", "x".repeat(4000)),
                        &"a".repeat(4000),
                    )
                    .unwrap();
            }
        }
        let preview = engine
            .call(Command::Context {
                session: Some("side".into()),
                input: "draft".into(),
                tools: false,
            })
            .unwrap();
        // A fitting preview matches the request verbatim. When older turns
        // would be omitted, automatic compaction prepares a new context first;
        // that separate lifecycle is exercised in compaction_tests.
        assert_eq!(preview["includedTurns"].as_u64().unwrap(), 10);
        assert!(preview["messages"].to_string().contains("CHECK OK"));
        assert!(preview["messages"].to_string().contains("Historical"));
        let provider = Arc::new(CapturingBudgetFixture(Mutex::new(vec![])));
        let (output, _receiver) = mpsc::channel(32);
        engine
            .runtime
            .block_on(execute(
                store.clone(),
                provider.clone(),
                TurnRequest {
                    compatibility: None,
                    available_skills: None,
                    hooks: None,
                    skill_resources: None,
                    command_sessions: None,
                    plan_execution: false,
                    planning: Default::default(),
                    goal: None,
                    selected_skills: vec![],
                    delegation: None,
                    log: None,
                    compaction_provider: None,
                    compacted: false,
                    permissions: Default::default(),
                    task: Default::default(),
                    interaction: Default::default(),
                    resume_run: None,
                    continuation: None,
                    id: 1,
                    session: Some("side".into()),
                    input: "draft".into(),
                    model: "budget".into(),
                    settings: provider.request_settings(),
                    tools: vec![
                        Arc::new(questions::QuestionTool {
                            id: 1,
                            pending: Arc::new(Mutex::new(None)),
                            output: output.clone(),
                            log: None,
                        }),
                        Arc::new(
                            scheduling::ScheduleTool::new(
                                store.clone(),
                                "side".into(),
                                "draft".into(),
                                engine.effective_settings(Some("side")).unwrap(),
                            )
                            .unwrap(),
                        ),
                        Arc::new(scheduled_edits::ManageTool::new(
                            store.clone(),
                            "side".into(),
                            "draft".into(),
                        )),
                    ],
                    approval: Some(Arc::new(RunApproval {
                        policy: None,
                        id: 1,
                        pending: Arc::new(Mutex::new(None)),
                        output: output.clone(),
                        log: None,
                    })),
                },
                CancellationToken::new(),
                &output,
            ))
            .unwrap();
        assert_eq!(preview["messages"], json!(*provider.0.lock().unwrap()));
        let history = store.messages_page("side", None, false, 80).unwrap();
        let metadata = history.items.last().unwrap().metadata.as_ref().unwrap();
        assert_eq!(preview["tokens"], json!(metadata.context.tokens));
        assert_eq!(store.context_history("side").unwrap().1, Some(11));
        assert!(history.items[1].metadata.is_none());
        store
            .save_connection_model_contexts(
                &preferences,
                None,
                &["budget".into()],
                &dolores_core::ModelContexts::from([("budget".into(), Some(1024))]),
            )
            .unwrap();
        let tool_preview = engine.call(Command::Context {
            session: None,
            input: "".into(),
            tools: true,
        });
        assert!(
            tool_preview.is_err(),
            "Fixed tool definitions must not fit this intentionally small allowance"
        );
    }
    #[async_trait]
    impl ModelProvider for Fixture {
        async fn stream_tool_turn(
            &self,
            _: &[dolores_core::AgentMessage],
            tools: &[dolores_core::ToolSpec],
            output: mpsc::Sender<String>,
            cancel: CancellationToken,
        ) -> Result<dolores_core::AgentTurn, String> {
            assert!(tools.iter().any(|t| t.name == "schedule_task"));
            let usage = self.stream_with_usage(vec![], output, cancel).await?;
            Ok(dolores_core::AgentTurn {
                output_limit: false,
                content: "你好!".repeat(96),
                calls: vec![],
                usage,
            })
        }
        fn request_settings(&self) -> Option<RequestSettings> {
            Some(RequestSettings::default())
        }
        fn descriptor(&self) -> PluginDescriptor {
            PluginDescriptor {
                id: "fixture",
                kind: "provider",
                api_version: 1,
            }
        }
        async fn stream(
            &self,
            _: Vec<Message>,
            output: mpsc::Sender<String>,
            _: CancellationToken,
        ) -> Result<(), String> {
            for _ in 0..96 {
                output.send("你好!".into()).await.map_err(|_| "closed")?;
            }
            if self.fail {
                return Err("Fixture failed".into());
            }
            if self.hang {
                std::future::pending::<()>().await;
            }
            Ok(())
        }
        async fn stream_with_usage(
            &self,
            messages: Vec<Message>,
            output: mpsc::Sender<String>,
            cancel: CancellationToken,
        ) -> Result<Option<dolores_core::TokenUsage>, String> {
            self.stream(messages, output, cancel).await?;
            Ok(Some(dolores_core::TokenUsage {
                input_tokens: Some(0),
                output_tokens: Some(96),
                ..Default::default()
            }))
        }
    }
    #[test]
    fn human_side_chat_preview_includes_scheduling_without_starting_work() {
        let store = Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap());
        let engine = Engine::new(
            store.clone(),
            Arc::new(connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        store.create("side").unwrap();
        let preview = engine
            .call(Command::Context {
                session: Some("side".into()),
                input: "hello".into(),
                tools: false,
            })
            .unwrap();
        let names: Vec<_> = preview["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "request_user_input",
                "schedule_task",
                "manage_scheduled_task"
            ]
        );
        let system = preview["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("Only call tools advertised"));
        for unavailable in [
            "list_folder",
            "search_text",
            "read_text_file",
            "edit_text_file",
            "create_text_file",
            "run_command",
        ] {
            assert!(
                !system.contains(unavailable),
                "Side-chat preview advertises {unavailable}"
            );
        }
        assert!(preview["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Each response:"));
        assert!(store.messages("side").unwrap().is_empty());
        assert!(store.scheduled_tasks().unwrap().is_empty());
        assert!(store.runs("side").unwrap().is_empty());
    }
    #[test]
    fn context_preview_uses_latest_saved_history_and_does_not_create_or_mutate_sessions() {
        let store = Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap());
        let engine = Engine::new(
            store.clone(),
            Arc::new(connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        let empty = engine
            .call(Command::Context {
                session: None,
                input: "".into(),
                tools: false,
            })
            .unwrap();
        assert_eq!(empty["savedTurns"], 0);
        assert!(store.list().unwrap().is_empty());
        store.create("long").unwrap();
        for n in 0..61 {
            store
                .commit_turn("long", &format!("u{n}"), "reply")
                .unwrap();
        }
        let context = engine
            .call(Command::Context {
                session: Some("long".into()),
                input: "你好".into(),
                tools: false,
            })
            .unwrap();
        assert_eq!(context["includedTurns"], 61);
        assert_eq!(context["savedTurns"], 61);
        assert_eq!(context["omittedTurns"], 0);
        let prepared = context["messages"].as_array().unwrap();
        assert_eq!(prepared.len(), 124);
        assert_eq!(prepared[1]["content"], "u0");
        assert_eq!(prepared.last().unwrap()["content"], "你好");
        assert_eq!(prepared[0]["role"], "system");
        assert_eq!(
            prepared
                .iter()
                .map(|m| m["content"].as_str().unwrap().len())
                .sum::<usize>(),
            context["textBytes"].as_u64().unwrap() as usize
        );
        assert!(engine
            .call(Command::Context {
                session: Some("missing".into()),
                input: "".into(),
                tools: false,
            })
            .is_err());
        assert!(engine
            .call(Command::Context {
                session: None,
                input: "x".repeat(dolores_core::MAX_INPUT_BYTES + 1),
                tools: false,
            })
            .is_err());
    }
    #[test]
    fn request_settings_command_is_validated_and_visible_before_connecting() {
        let store = Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap());
        let engine = Engine::new(
            store,
            Arc::new(connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        assert_eq!(
            engine.call(Command::Bootstrap).unwrap()["requestSettings"]["maxOutputTokens"],
            Value::Null
        );
        let settings = RequestSettings {
            max_output_tokens: Some(4096),
            timeout_seconds: 300,
            reasoning: Default::default(),
        };
        engine
            .call(Command::SetRequestSettings { settings })
            .unwrap();
        let state = engine.call(Command::Bootstrap).unwrap();
        assert_eq!(state["requestSettings"]["timeoutSeconds"], 300);
        assert_eq!(state["configured"], false);
        assert!(engine
            .call(Command::SetRequestSettings {
                settings: RequestSettings {
                    max_output_tokens: Some(0),
                    ..settings
                }
            })
            .is_err());
        assert_eq!(
            engine.call(Command::Bootstrap).unwrap()["requestSettings"]["maxOutputTokens"],
            4096
        );
    }
    #[test]
    fn appearance_is_local_validated_and_restored_in_bootstrap() {
        let store = Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap());
        let engine = Engine::new(
            store,
            Arc::new(connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        assert_eq!(
            engine.call(Command::Bootstrap).unwrap()["appearance"],
            "system"
        );
        assert_eq!(
            engine.call(Command::Bootstrap).unwrap()["reduceMotion"],
            false
        );
        let mut motion = engine.store.experimental_preferences().unwrap();
        motion.reduce_motion = true;
        engine
            .call(Command::SaveExperimentalPreferences {
                preferences: motion,
            })
            .unwrap();
        assert_eq!(
            engine.call(Command::Bootstrap).unwrap()["reduceMotion"],
            true
        );
        let command: Command =
            serde_json::from_value(json!({"command":"saveAppearance","theme":"dark"})).unwrap();
        assert_eq!(engine.call(command).unwrap(), "dark");
        assert!(serde_json::from_value::<Command>(
            json!({"command":"saveAppearance","theme":"unknown"})
        )
        .is_err());
        assert_eq!(
            engine.call(Command::Bootstrap).unwrap()["appearance"],
            "dark"
        );
        assert!(!engine.call(Command::Bootstrap).unwrap()["configured"]
            .as_bool()
            .unwrap());
    }
    #[test]
    fn approval_commands_reject_stale_wrong_call_and_repeated_decisions() {
        let engine = Engine::new(
            Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap()),
            Arc::new(connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        let (reply, mut decision) = tokio::sync::oneshot::channel();
        let pending = Arc::new(Mutex::new(Some(approval::PendingApproval {
            call_id: "one".into(),
            reply: approval::PendingReply::Tool(reply),
        })));
        let (_output, events) = mpsc::channel(4);
        engine
            .active
            .lock()
            .unwrap()
            .reserve(Run {
                thread: None,
                id: 7,
                cancel: CancellationToken::new(),
                events,
                approvals: pending.clone(),
            })
            .unwrap();
        for (id, call_id) in [(6, "one"), (7, "wrong")] {
            assert!(engine
                .call(Command::ApproveTool {
                    id,
                    call_id: call_id.into(),
                    allow: true
                })
                .is_err());
            assert!(pending.lock().unwrap().is_some());
        }
        engine
            .call(Command::ApproveTool {
                id: 7,
                call_id: "one".into(),
                allow: false,
            })
            .unwrap();
        assert!(!decision.try_recv().unwrap());
        assert!(engine
            .call(Command::ApproveTool {
                id: 7,
                call_id: "one".into(),
                allow: true
            })
            .is_err());
    }
    #[test]
    fn bridge_null_and_invalid_json_return_owned_error_envelopes() {
        for (pointer, length) in [(std::ptr::null(), 0), (b"bad".as_ptr(), 3)] {
            let result = unsafe { dolores_call(pointer, length) };
            let text = unsafe { std::ffi::CStr::from_ptr(result) }
                .to_str()
                .unwrap();
            assert_eq!(serde_json::from_str::<Value>(text).unwrap()["ok"], false);
            unsafe {
                dolores_free(result);
            }
        }
    }
    fn deadline_request(input: &str) -> TurnRequest {
        TurnRequest {
            compatibility: None,
            available_skills: None,
            hooks: None,
            skill_resources: None,
            command_sessions: None,
            plan_execution: false,
            planning: Default::default(),
            goal: None,
            selected_skills: vec![],
            delegation: None,
            log: None,
            compaction_provider: None,
            compacted: false,
            permissions: Default::default(),
            task: Default::default(),
            interaction: Default::default(),
            resume_run: None,
            continuation: None,
            id: 1,
            session: Some("paused-window".into()),
            input: input.into(),
            model: "fixture".into(),
            settings: Some(RequestSettings {
                max_output_tokens: Some(2048),
                timeout_seconds: 1,
                reasoning: Default::default(),
            }),
            tools: vec![],
            approval: None,
        }
    }

    async fn fill_deadline_queue(
        manages_inactivity: bool,
    ) -> (
        Arc<SqliteStore>,
        mpsc::Receiver<Value>,
        CancellationToken,
        tokio::task::JoinHandle<Result<String, String>>,
    ) {
        let store = Arc::new(SqliteStore::open(std::path::Path::new(":memory:")).unwrap());
        store.create("paused-window").unwrap();
        let saved = store.clone();
        let (output, mut events) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let work_cancel = cancel.clone();
        let task = tokio::spawn(async move {
            execute(
                store,
                Arc::new(DeadlineFixture {
                    fixture: Fixture {
                        hang: false,
                        fail: false,
                    },
                    manages_inactivity,
                }),
                deadline_request("unsent"),
                work_cancel,
                &output,
            )
            .await
        });
        assert_eq!(events.recv().await.unwrap()["type"], "started");
        assert_eq!(events.recv().await.unwrap()["text"], "你好!");
        // Drive the producer until it awaits delivery to the now-full queue.
        tokio::task::yield_now().await;
        assert_eq!(events.len(), 1);
        assert!(!task.is_finished());
        (saved, events, cancel, task)
    }

    #[tokio::test(start_paused = true)]
    async fn stream_deadline_still_expires_when_flutter_stops_draining_events() {
        let (saved, mut events, _, mut task) = fill_deadline_queue(true).await;
        tokio::time::advance(std::time::Duration::from_millis(999)).await;
        assert!(
            !task.is_finished(),
            "Delivery must retain its full allowance"
        );
        tokio::time::advance(std::time::Duration::from_millis(1)).await;
        let result = tokio::time::timeout(std::time::Duration::from_secs(1), &mut task)
            .await
            .expect("A full Flutter event queue must not suspend delivery expiry");
        assert_eq!(
            result.unwrap().unwrap_err(),
            "Conversation delivery stalled. Reopen the chat; completed changes remain. Nothing was retried."
        );
        assert_eq!(events.recv().await.unwrap()["text"], "你好!");
        assert!(saved.messages("paused-window").unwrap().is_empty());

        // Explicit recovery completes one new turn, never replays the failed one.
        let (output, _events) = mpsc::channel(128);
        let answer = execute(
            saved.clone(),
            Arc::new(Fixture {
                hang: false,
                fail: false,
            }),
            deadline_request("explicit recovery"),
            CancellationToken::new(),
            &output,
        )
        .await
        .unwrap();
        assert_eq!(answer, "你好!".repeat(96));
        let messages = saved.messages("paused-window").unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].content, "explicit recovery");
    }

    #[tokio::test(start_paused = true)]
    async fn legacy_stream_deadline_is_distinct_from_later_delivery_expiry() {
        let (saved, _events, _, mut task) = fill_deadline_queue(false).await;
        tokio::time::advance(std::time::Duration::from_millis(949)).await;
        assert!(!task.is_finished());
        tokio::time::advance(std::time::Duration::from_millis(1)).await;
        let result = tokio::time::timeout(std::time::Duration::from_millis(10), &mut task)
            .await
            .expect("Legacy fallback must expire before the later delivery deadline");
        assert_eq!(
            result.unwrap().unwrap_err(),
            "Model request timed out. Adjust the request timeout or try again."
        );
        assert!(saved.messages("paused-window").unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn stream_deadline_stop_is_prompt_while_delivery_is_blocked() {
        let (saved, mut events, cancel, mut task) = fill_deadline_queue(true).await;
        let stopped_at = tokio::time::Instant::now();
        cancel.cancel();
        let result = tokio::time::timeout(std::time::Duration::from_millis(1), &mut task)
            .await
            .expect("Stop must interrupt a full UI queue without waiting for expiry");
        assert_eq!(result.unwrap().unwrap_err(), stopped());
        assert_eq!(tokio::time::Instant::now(), stopped_at);
        assert_eq!(events.recv().await.unwrap()["text"], "你好!");
        assert!(saved.messages("paused-window").unwrap().is_empty());
    }
    #[test]
    fn backpressure_cancel_failure_and_success_preserve_atomic_turns() {
        for (hang, fail) in [(false, false), (true, false), (false, true)] {
            let directory = tempfile::tempdir().unwrap();
            let store = Arc::new(SqliteStore::open(&directory.path().join("fixture.db")).unwrap());
            let mut engine = Engine::new(
                store.clone(),
                Arc::new(connection::testing::MemoryCredentials::default()),
            )
            .unwrap();
            // Match the normal host's private data location, independently of
            // whether this conversation has a working folder.
            engine.workspace_directory = Some(directory.path().join("workspaces"));
            engine
                .call(Command::Configure {
                    preferences: ConnectionPreferences {
                        base_url: "http://localhost/v1".into(),
                        model: "fixture".into(),
                    },
                    api_key: Some(String::new()),
                    remember: false,
                    enabled_models: None,
                    model_contexts: None,
                })
                .unwrap();
            engine.connection.lock().unwrap().provider = Some(Arc::new(Fixture { hang, fail }));
            store
                .create_workspace_session("side", &dolores_core::SessionWorkspace::default())
                .unwrap();
            engine
                .call(Command::Start {
                    desktop_handoff: false,
                    desktop_capture: None,
                    desktop_grant: None,
                    desktop_reconciled: false,
                    observation_model: None,
                    resume_run: None,
                    continuation: None,
                    id: 7,
                    session: Some("side".into()),
                    input: "user".into(),
                    workspace: None,
                })
                .unwrap();
            let registered = &store.runs("side").unwrap()[0].tools;
            assert_eq!(
                registered.iter().any(|name| name == "computer"),
                cfg!(windows)
            );
            assert!(!registered.iter().any(|name| matches!(
                name.as_str(),
                "read_text_file"
                    | "write_text_file"
                    | "run_command"
                    | "command_session"
                    | "delegate_tasks"
            )));
            assert!(engine
                .call(Command::Delete {
                    session: "anything".into()
                })
                .is_err());
            assert!(engine
                .call(Command::Context {
                    session: None,
                    input: "".into(),
                    tools: false,
                })
                .is_ok());
            assert_eq!(engine.call(Command::Poll { id: 6 }).unwrap(), json!([]));
            assert!(engine
                .call(Command::SetRequestSettings {
                    settings: RequestSettings::default()
                })
                .is_err());
            assert!(engine
                .call(Command::SelectModel {
                    model: "other".into()
                })
                .is_err());
            assert!(engine
                .call(Command::ListModels {
                    base_url: "http://localhost:19421/v1".into(),
                    api_key: None
                })
                .is_err());
            assert!(engine
                .call(Command::MessagesPage {
                    session: "anything".into(),
                    cursor: None,
                    newer: false
                })
                .is_err());
            assert!(engine
                .call(Command::Export {
                    session: "anything".into(),
                    path: directory.path().join("busy.json"),
                    format: dolores_core::ExportFormat::Json
                })
                .is_err());
            // Give the producer time to fill its bounded queue, then cancel it.
            std::thread::sleep(std::time::Duration::from_millis(60));
            if hang {
                engine.call(Command::Cancel { id: 7 }).unwrap();
            }
            let mut answer = String::new();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let done = loop {
                assert!(
                    std::time::Instant::now() < deadline,
                    "missing terminal event"
                );
                let events = engine.call(Command::Poll { id: 7 }).unwrap();
                let mut done = None;
                for event in events.as_array().unwrap() {
                    if event["type"] == "delta" || event["type"] == "modelText" {
                        answer.push_str(event["text"].as_str().unwrap());
                    }
                    if event["type"] == "done" {
                        done = Some(event.clone());
                    }
                }
                if let Some(done) = done {
                    break done;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            let sessions = store.list().unwrap();
            let messages = store.messages(&sessions[0].id).unwrap();
            if hang || fail {
                assert!(done["error"].is_string());
                assert!(messages.is_empty());
            } else {
                assert!(done["error"].is_null(), "{done}");
                assert_eq!(answer, "你好!".repeat(96), "{done}");
                assert_eq!(done["answer"], answer);
                assert_eq!(messages.len(), 2);
                assert_eq!(messages[1].content, answer);
                let page = store
                    .messages_page(&sessions[0].id, None, false, 80)
                    .unwrap();
                let metadata = page.items[1].metadata.as_ref().unwrap();
                assert_eq!(metadata.model, "fixture");
                assert_eq!(
                    metadata.agent.as_ref().unwrap().usage_by_call[0]
                        .as_ref()
                        .unwrap()
                        .input_tokens,
                    Some(0)
                );
                assert_eq!(metadata.context.included_turns, 0);
            }
            assert!(engine.call(Command::Bootstrap).is_ok());
        }
    }
}
