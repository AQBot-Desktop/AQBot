export type AgentPermissionMode = 'default' | 'accept_edits' | 'full_access';
export type AgentRuntimeStatus = 'idle' | 'running' | 'waiting_approval' | 'completed' | 'error';
export type ApprovalStatus = 'pending' | 'approved' | 'denied';

export interface AgentSession {
  id: string;
  conversation_id: string;
  cwd?: string;
  permission_mode: AgentPermissionMode;
  runtime_status: AgentRuntimeStatus;
  total_tokens: number;
  total_cost_usd: number;
}

// --- Event payload types (all tool-related events carry assistantMessageId anchor) ---

export interface ToolUseEvent {
  conversationId: string;
  assistantMessageId: string;
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
  executionId?: string;
}

export interface ToolStartEvent {
  conversationId: string;
  assistantMessageId: string;
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
}

export interface ToolResultEvent {
  conversationId: string;
  assistantMessageId: string;
  toolUseId: string;
  toolName: string;
  content: string;
  isError: boolean;
}

export type AgentRiskLevel = 'read_only' | 'write' | 'execute';

export interface PermissionRequestEvent {
  conversationId: string;
  assistantMessageId: string;
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
  riskLevel: AgentRiskLevel;
  workingDirectory?: string;
}

export interface AskUserEvent {
  conversationId: string;
  assistantMessageId: string;
  askId: string;
  question: string;
  options?: string[];
}

/** `input_tokens` is the total input, including any cached tokens. */
export interface AgentUsage {
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens?: number;
  cache_write_tokens?: number;
}

export interface AgentDoneEvent {
  conversationId: string;
  runId?: string;
  assistantMessageId: string;
  text: string;
  usage?: AgentUsage;
  numTurns?: number;
  costUsd?: number;
}

export interface AgentErrorEvent {
  conversationId: string;
  runId?: string;
  assistantMessageId?: string;
  message: string;
}

export interface AgentCancelledEvent {
  conversationId: string;
  assistantMessageId?: string;
  reason: string;
}

export type AgentWaitStage =
  | 'preparing_resources'
  | 'preparing_skills'
  | 'preparing_context'
  | 'waiting_model'
  | 'streaming';

export interface AgentStatusEvent {
  conversationId: string;
  runId?: string;
  stage?: AgentWaitStage;
  stageStartedAt?: number;
  message?: string;
  retryAttempt?: number;
  retryWaitMs?: number;
}

export interface AgentRateLimitEvent {
  conversationId: string;
  retryAfterMs: number;
  message: string;
}

export interface AgentStreamTextEvent {
  conversationId: string;
  runId?: string;
  assistantMessageId: string;
  text: string;
}

export interface AgentStreamThinkingEvent {
  conversationId: string;
  runId?: string;
  assistantMessageId: string;
  thinking: string;
}

export interface ToolOutputEvent {
  conversationId: string;
  assistantMessageId: string;
  toolUseId: string;
  toolName: string;
  content: string;
}

// --- Frontend runtime state ---

export interface ToolCallState {
  conversationId: string;
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
  assistantMessageId: string;
  executionStatus: 'queued' | 'running' | 'success' | 'failed' | 'cancelled';
  approvalStatus?: ApprovalStatus;
  output?: string;
  isError?: boolean;
}
