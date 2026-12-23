/**
 * The one door to the server's API. The code lives in `src/api/`, one module
 * per subject, and every name is re-exported here by name: the server-needs
 * collector follows only named re-exports, and the tests mock this file.
 */
export {
  invoke,
  WORKSPACE_KEY,
  savedRemote,
  saveRemote,
  forgetRemoteServer,
  connect,
  normalizeServer,
  probe,
  GqlError,
  gql,
} from "./api/core";
export type { Connection } from "./api/core";
export { loadRunnerCapacity, fmtGb, loadTranscript, loadRecentRuns, loadAgentActivity } from "./api/runs";
export type {
  RunDecision,
  Run,
  TranscriptEntry,
  TranscriptPage,
  Review,
  RunnerCapacity,
  RecentRun,
  ActivityLine,
  AgentActivity,
} from "./api/runs";
export {
  ISSUE_SUMMARY_FIELDS,
  LUMI_ACTION_FIELDS,
  ISSUE_DETAIL_FIELDS,
  loadBoard,
  loadDoneIssueCount,
  IssueGoneError,
  loadIssueDetail,
  createIssue,
  updateIssue,
  moveIssue,
  setIssueReady,
  addComment,
  loadWorkspaceIssues,
} from "./api/tasks";
export type {
  IssueStatus,
  Comment,
  Mention,
  Assignee,
  IssueStats,
  StuckReason,
  Issue,
  IssueSummary,
  SubTaskSummary,
  CreateIssueInput,
} from "./api/tasks";
export {
  loadWorkspace,
  createWorkspace,
  updateWorkspace,
  createProject,
  updateProject,
  setProjectPrefix,
  unlinkRepo,
  loadGithubRepos,
  loadGithubInstallations,
  addRepo,
  setBaseBookmark,
  fetchRepo,
  loadModels,
} from "./api/workspace";
export type {
  Repo,
  Agent,
  ModelOption,
  Project,
  Workspace,
  WorkspaceSnapshot,
  NewRepo,
  GithubRepo,
  GithubPermission,
  GithubInstallation,
} from "./api/workspace";
export {
  SKILL_FIELDS,
  loadSkills,
  createSkill,
  updateSkill,
  deleteSkill,
  loadSkillUsage,
  loadAgentSkills,
  setAgentSkills,
  setAgentInstructions,
} from "./api/skills";
export type { Skill } from "./api/skills";
export { loadWorkflow, saveWorkflow } from "./api/workflow";
export type { WorkflowSection, WorkflowDoc } from "./api/workflow";
export { loadLumiMessages, askLumi, setWorkspaceLumi } from "./api/lumi";
export type { LumiSource, LumiArtifactSource, LumiMessage } from "./api/lumi";
export {
  deleteArtifact,
  MILESTONE_FIELDS,
  loadMilestones,
  ARTIFACT_FIELDS,
  loadArtifacts,
  uploadArtifact,
  addArtifactFiles,
  PartialArtifactError,
  createArtifact,
  updateArtifact,
  moveArtifact,
  removeArtifactFile,
  fetchArtifactBlob,
  downloadArtifact,
} from "./api/artifacts";
export type { Milestone, Artifact, ArtifactFile } from "./api/artifacts";
export { loadCostReport, saveCostSettings, saveCostPlan } from "./api/cost";
export type { CostTotals, CostCohort, CostReport } from "./api/cost";
export { CONNECTION_FIELDS, loadConnections, setConnectorPlan, loadDecisionSetup, setDecisionSource,
  SIGN_IN_FIELDS, startSignIn, loadSignIn, submitSignInCode, cancelSignIn } from "./api/connectors";
export type { ConnectorRow, ConnectorPlan, DecisionSource, DecisionSetup, SignInState, SignIn } from "./api/connectors";
export { GITHUB_ACCOUNT_FIELDS, PULL_REQUEST_FIELDS, PULL_REQUEST_COMMENT_FIELDS, PULL_REQUEST_DETAIL_FIELDS,
  loadGithubAccount, setGithubToken, clearGithubToken, loadPullRequests, loadOpenPullRequestCount,
  loadPullRequestSyncStatus, loadPullRequest, syncPullRequests, addPullRequestComment,
  deletePullRequestComment, reviewPullRequest, mergePullRequest, deletePullRequestBranch } from "./api/pullRequests";
export type { GithubAccount, PullRequestFilter, ReviewState, CiState, MergeableState, MergeMethod, ReviewEvent,
  DiffSide, PullRequest, IssuePullRequest, PullRequestFile, PullRequestComment, PullRequestReview, CheckRun,
  PullRequestDetail, RunDiff, PullRequestSyncStatus, PullRequestCommentInput } from "./api/pullRequests";
export { signIn, signUp, signOut, loadMe, loadRegistration, setRegistration, loadMembers, setMemberRole,
  removeMember, createInvite, loadApiTokens, createApiToken, revokeApiToken } from "./api/people";
export type { Role, RegistrationMode, Me, Member, ApiToken } from "./api/people";
